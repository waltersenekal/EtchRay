//! FluidNC web-interface discovery: asks the HTTP interface for `[ESP800]` so a FluidNC
//! controller can be recognised even when only its web port is being scanned.
//!
//! A small HTTP/1.1 reader without extra crates. The request and `[ESP800]` parsing follow
//! KizamuBeam's FluidNC probe (`src-tauri/src/fluid.rs`, GPL-3.0-or-later; see NOTICE).

use std::io::{ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::time::{Duration, Instant};

/// The `[ESP800]` fields worth showing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Esp800 {
    /// e.g. "FluidNC v3.7.8"
    pub version: String,
    pub hostname: Option<String>,
}

impl Esp800 {
    pub fn label(&self) -> String {
        match &self.hostname {
            Some(h) if !h.is_empty() => format!("{} ({h})", self.version),
            _ => self.version.clone(),
        }
    }
}

fn find(h: &[u8], n: &[u8]) -> Option<usize> {
    h.windows(n.len()).position(|w| w == n)
}

fn unchunk(mut b: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    while let Some(eol) = find(b, b"\r\n") {
        let size = String::from_utf8_lossy(&b[..eol]);
        let Ok(n) = usize::from_str_radix(size.split(';').next().unwrap_or("").trim(), 16) else {
            break;
        };
        if n == 0 || b.len() < eol + 2 + n {
            break;
        }
        out.extend_from_slice(&b[eol + 2..eol + 2 + n]);
        b = &b[(eol + 4 + n).min(b.len())..];
    }
    out
}

/// Parses the FluidNC `[ESP800]` reply. Returns `None` if it isn't a FluidNC banner.
pub fn parse_esp800(body: &str) -> Option<Esp800> {
    let lower = body.to_ascii_lowercase();
    let start = lower.find("fw version:")? + "fw version:".len();
    let rest = body[start..].trim_start();
    let mut words = rest.split_whitespace();
    let first = words.next()?.trim_matches(|c| c == '[' || c == ']');
    if !first.eq_ignore_ascii_case("fluidnc") {
        return None;
    }
    let mut version = first.to_string();
    if let Some(next) = words.next() {
        let token = next.trim_matches(|c| c == '#' || c == '[' || c == ']');
        if !token.is_empty() {
            version.push(' ');
            version.push_str(token);
        }
    }
    let hostname = extract_field(body, "hostname:");
    Some(Esp800 { version, hostname })
}

fn extract_field(body: &str, key: &str) -> Option<String> {
    let lower = body.to_ascii_lowercase();
    let start = lower.find(key)? + key.len();
    let rest = body[start..].trim_start();
    let token = rest.split_whitespace().next()?.trim_matches(|c| c == '#' || c == '[' || c == ']');
    (!token.is_empty()).then(|| token.to_string())
}

/// Asks the FluidNC web interface at `host:port` for `[ESP800]`.
pub fn probe(host: &str, port: u16, connect_timeout: Duration, timeout: Duration) -> Option<Esp800> {
    let addr: SocketAddr = (host, port).to_socket_addrs().ok()?.next()?;
    let mut stream = TcpStream::connect_timeout(&addr, connect_timeout.min(Duration::from_secs(2))).ok()?;
    let _ = stream.set_nodelay(true);
    let _ = stream.set_read_timeout(Some(Duration::from_millis(80)));
    let _ = stream.set_write_timeout(Some(timeout));
    let req = format!(
        "GET /command?plain=%5BESP800%5D HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\nUser-Agent: EtchRay\r\n\r\n"
    );
    stream.write_all(req.as_bytes()).ok()?;
    stream.flush().ok()?;
    let deadline = Instant::now() + timeout;
    let mut raw = Vec::new();
    let mut buf = [0u8; 4096];
    // Read directly so a FluidNC server that keeps the connection open still returns promptly.
    while Instant::now() < deadline && raw.len() < 65536 {
        match stream.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                raw.extend_from_slice(&buf[..n]);
                if let Some(end) = find(&raw, b"\r\n\r\n") {
                    let head = String::from_utf8_lossy(&raw[..end]).to_ascii_lowercase();
                    if let Some(len) = head
                        .lines()
                        .find_map(|l| l.strip_prefix("content-length:"))
                        .and_then(|v| v.trim().parse::<usize>().ok())
                        && raw.len() >= end + 4 + len
                    {
                        break;
                    }
                    if head.contains("transfer-encoding: chunked") && raw.ends_with(b"0\r\n\r\n") {
                        break;
                    }
                }
            }
            Err(e) if matches!(e.kind(), ErrorKind::TimedOut | ErrorKind::WouldBlock) => {}
            Err(_) => break,
        }
    }
    let (status, body) = parse_response_bytes(&raw)?;
    if status != 200 {
        return None;
    }
    parse_esp800(&body)
}

fn parse_response_bytes(raw: &[u8]) -> Option<(u16, String)> {
    let end = find(raw, b"\r\n\r\n")?;
    let head = String::from_utf8_lossy(&raw[..end]);
    let status = head.split_whitespace().nth(1)?.parse::<u16>().ok()?;
    let mut body = raw[end + 4..].to_vec();
    if let Some(len) = head
        .to_ascii_lowercase()
        .lines()
        .find_map(|l| l.strip_prefix("content-length:"))
        .and_then(|v| v.trim().parse::<usize>().ok())
    {
        body.truncate(len);
    } else if head.to_ascii_lowercase().contains("transfer-encoding: chunked") {
        body = unchunk(&body);
    }
    Some((status, String::from_utf8_lossy(&body).into_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    fn fake_http(reply: &'static str) -> (u16, std::thread::JoinHandle<String>) {
        let srv = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = srv.local_addr().unwrap().port();
        let h = std::thread::spawn(move || {
            let (mut c, _) = srv.accept().unwrap();
            c.set_read_timeout(Some(Duration::from_millis(300))).unwrap();
            let mut got = Vec::new();
            let mut buf = [0u8; 1024];
            let _ = c.read(&mut buf).map(|n| got.extend_from_slice(&buf[..n]));
            let _ = c.write_all(reply.as_bytes());
            String::from_utf8_lossy(&got).into_owned()
        });
        (port, h)
    }

    #[test]
    fn probe_reads_esp800_and_identifies_fluidnc() {
        let body = "FW version: FluidNC v3.7.8 # hostname:laser";
        let reply = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{}", body.len(), body);
        let (port, srv) = fake_http(Box::leak(reply.into_boxed_str()));
        let info = probe("127.0.0.1", port, Duration::from_millis(500), Duration::from_secs(2)).expect("FluidNC");
        assert_eq!(info.version, "FluidNC v3.7.8");
        assert_eq!(info.hostname.as_deref(), Some("laser"));
        assert_eq!(info.label(), "FluidNC v3.7.8 (laser)");
        let req = srv.join().unwrap();
        assert!(req.starts_with("GET /command?plain=%5BESP800%5D HTTP/1.1\r\n"), "{req:?}");
    }

    #[test]
    fn probe_parses_chunked_reply() {
        let body = "FW version: FluidNC v3.7.8 # hostname:laser";
        let chunk = format!("{:X}\r\n{}\r\n0\r\n\r\n", body.len(), body);
        let reply = format!("HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n{chunk}");
        let (port, srv) = fake_http(Box::leak(reply.into_boxed_str()));
        let info = probe("127.0.0.1", port, Duration::from_millis(500), Duration::from_secs(2)).expect("FluidNC");
        let _ = srv.join().unwrap();
        assert_eq!(info.version, "FluidNC v3.7.8");
    }

    #[test]
    fn parse_rejects_other_http_services() {
        assert!(parse_esp800("SSH-2.0-OpenSSH_9.6").is_none());
        assert!(parse_esp800("FW version: OtherFirmware 1.0").is_none());
    }
}
