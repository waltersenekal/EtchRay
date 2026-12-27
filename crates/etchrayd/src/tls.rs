//! Self-signed certificate and the Caddyfile for the reverse proxy.
//!
//! Caddy runs beside the daemon with the same data volume mounted at `/data`, watches
//! `/data/Caddyfile` and reloads when it changes. The certificate is a plain self-signed one for
//! the configured hostname plus this machine's addresses; browsers warn until it is trusted, which
//! is the trade-off for not depending on a public name.

use crate::config::TlsConfig;
use serde::Serialize;
use std::io::Write;
use std::net::IpAddr;
use std::path::{Path, PathBuf};

pub struct Tls {
    dir: PathBuf,
    caddyfile: PathBuf,
}

#[derive(Debug, Clone, Serialize)]
pub struct CertInfo {
    pub subject: String,
    pub sans: Vec<String>,
    pub not_after: String,
}

impl Tls {
    pub fn new(data: &Path) -> Self {
        Self { dir: data.join("tls"), caddyfile: data.join("Caddyfile") }
    }

    /// Creates the certificate when it is missing or its names changed, and returns its details.
    pub fn ensure_cert(&self, hostname: &str) -> Result<CertInfo, String> {
        let sans = self.sans(hostname);
        let marker = self.dir.join("sans.txt");
        let cert = self.dir.join("cert.pem");
        let key = self.dir.join("key.pem");
        let wanted = sans.join("\n");
        let unchanged = cert.exists() && key.exists() && std::fs::read_to_string(&marker).map(|text| text.trim() == wanted.trim()).unwrap_or(false);
        if !unchanged {
            std::fs::create_dir_all(&self.dir).map_err(|e| format!("cannot create {}: {e}", self.dir.display()))?;
            let certified = rcgen::generate_simple_self_signed(sans.clone()).map_err(|e| format!("cannot create the certificate: {e}"))?;
            std::fs::write(&cert, certified.cert.pem()).map_err(|e| format!("cannot write {}: {e}", cert.display()))?;
            crate::config::write_private(&key, &certified.signing_key.serialize_pem()).map_err(|e| format!("cannot write {}: {e}", key.display()))?;
            std::fs::write(&marker, &wanted).map_err(|e| format!("cannot write {}: {e}", marker.display()))?;
        }
        Ok(CertInfo { subject: "EtchRay Farm (self-signed)".into(), sans, not_after: "365 days".into() })
    }

    /// The certificate that exists now, if any.
    pub fn cert_info(&self) -> Option<CertInfo> {
        let sans = std::fs::read_to_string(self.dir.join("sans.txt")).ok()?;
        if !self.dir.join("cert.pem").exists() || !self.dir.join("key.pem").exists() {
            return None;
        }
        Some(CertInfo {
            subject: "EtchRay Farm (self-signed)".into(),
            sans: sans.lines().map(str::to_string).collect(),
            not_after: "365 days".into(),
        })
    }

    /// Writes the Caddyfile for the enabled schemes. Caddy sees the data volume at `/data`.
    pub fn write_caddyfile(&self, tls: &TlsConfig, upstream: &str) -> Result<(), String> {
        let mut text = String::from("{\n\tauto_https off\n\tadmin off\n}\n\n");
        if tls.http {
            text.push_str(&format!(
                "# Plain HTTP front door\nhttp://:{port} {{\n\treverse_proxy {upstream}\n}}\n\n",
                port = tls.http_port
            ));
        }
        if tls.https {
            text.push_str(&format!(
                "# HTTPS with the self-signed certificate in this volume\nhttps://:{port} {{\n\ttls /data/tls/cert.pem /data/tls/key.pem\n\treverse_proxy {upstream}\n}}\n\n",
                port = tls.https_port
            ));
        }
        let tmp = self.caddyfile.with_extension("Caddyfile.saving");
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        let mut file = options.open(&tmp).map_err(|e| format!("cannot write {}: {e}", tmp.display()))?;
        file.write_all(text.as_bytes()).map_err(|e| format!("cannot write {}: {e}", tmp.display()))?;
        std::fs::rename(&tmp, &self.caddyfile).map_err(|e| {
            let _ = std::fs::remove_file(&tmp);
            format!("cannot replace {}: {e}", self.caddyfile.display())
        })
    }

    fn sans(&self, hostname: &str) -> Vec<String> {
        let mut list = vec!["localhost".to_string(), "127.0.0.1".to_string()];
        let hostname = hostname.trim();
        if !hostname.is_empty() && hostname != "localhost" && hostname != "127.0.0.1" {
            list.push(hostname.to_string());
        }
        if let Some(ip) = primary_ip() {
            let text = ip.to_string();
            if !list.contains(&text) {
                list.push(text);
            }
        }
        list
    }
}

/// The address this machine would use to reach the network, without sending anything. It is only
/// there so a browser opened at `https://<lan-ip>/` does not fail the name check.
fn primary_ip() -> Option<IpAddr> {
    let socket = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("192.0.2.1:9").ok()?; // TEST-NET-1: a route lookup, not a packet
    Some(socket.local_addr().ok()?.ip())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::TlsConfig;

    #[test]
    fn the_certificate_is_reused_until_the_names_change() {
        let dir = std::env::temp_dir().join(format!("etchray-tls-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();
        let tls = Tls::new(&dir);
        let first = tls.ensure_cert("etchray.lan").unwrap();
        let cert = std::fs::read_to_string(dir.join("tls/cert.pem")).unwrap();
        assert!(first.sans.contains(&"etchray.lan".to_string()));

        tls.ensure_cert("etchray.lan").unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("tls/cert.pem")).unwrap(), cert, "same names, same certificate");
        tls.ensure_cert("other.lan").unwrap();
        assert_ne!(std::fs::read_to_string(dir.join("tls/cert.pem")).unwrap(), cert, "a new name is a new certificate");
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn the_caddyfile_follows_the_toggles() {
        let dir = std::env::temp_dir().join(format!("etchray-tls-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();
        let tls = Tls::new(&dir);
        let both = TlsConfig { http: true, https: true, http_port: 80, https_port: 443, hostname: String::new() };
        tls.write_caddyfile(&both, "127.0.0.1:8788").unwrap();
        let text = std::fs::read_to_string(dir.join("Caddyfile")).unwrap();
        assert!(text.contains("http://:80"));
        assert!(text.contains("https://:443"));
        assert!(text.contains("/data/tls/cert.pem"));

        let custom = TlsConfig { http: true, https: true, http_port: 8080, https_port: 8443, hostname: String::new() };
        tls.write_caddyfile(&custom, "127.0.0.1:8788").unwrap();
        let text = std::fs::read_to_string(dir.join("Caddyfile")).unwrap();
        assert!(text.contains("http://:8080"));
        assert!(text.contains("https://:8443"));

        let only_https = TlsConfig { http: false, https: true, http_port: 80, https_port: 443, hostname: String::new() };
        tls.write_caddyfile(&only_https, "127.0.0.1:8788").unwrap();
        let text = std::fs::read_to_string(dir.join("Caddyfile")).unwrap();
        assert!(!text.contains("http://:80"));
        assert!(text.contains("https://:443"));
        std::fs::remove_dir_all(dir).ok();
    }
}
