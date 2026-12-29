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

/// FluidNC storage: SD card or internal flash (LocalFS).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum Storage {
    #[default]
    Sd,
    Flash,
}

impl Storage {
    pub const ALL: [Storage; 2] = [Storage::Sd, Storage::Flash];

    pub fn label(self) -> &'static str {
        match self {
            Storage::Sd => "SD card",
            Storage::Flash => "Flash (LocalFS)",
        }
    }

    fn http_path(self) -> &'static str {
        match self {
            Storage::Sd => "/upload",
            Storage::Flash => "/files",
        }
    }

    fn command_prefix(self) -> &'static str {
        match self {
            Storage::Sd => "$SD",
            Storage::Flash => "$LocalFS",
        }
    }
}

/// File name for the controller: only letters, digits, `-` and `_`, ending in `.gcode`.
pub fn safe_file_name(name: &str) -> String {
    let lower = name.trim().to_ascii_lowercase();
    let stem = lower.strip_suffix(".gcode").or_else(|| lower.strip_suffix(".nc")).or_else(|| lower.strip_suffix(".gc")).unwrap_or(&lower);
    let mut out = String::new();
    for ch in stem.chars() {
        if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
            out.push(ch);
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    let stem = out.trim_matches('-');
    let stem = if stem.is_empty() { "etchray" } else { stem };
    format!("{stem}.gcode")
}

/// FluidNC command that runs a file from the selected storage.
pub fn run_command(storage: Storage, name: &str) -> String {
    let name = safe_file_name(name);
    format!("{}/Run=/{name}", storage.command_prefix())
}

fn multipart(boundary: &str, name: &str, data: &[u8]) -> Vec<u8> {
    let file = format!("/{}", name.trim_start_matches('/'));
    let mut b = Vec::with_capacity(data.len() + 512);
    let field = |b: &mut Vec<u8>, k: &str, v: &str| {
        b.extend_from_slice(format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{k}\"\r\n\r\n{v}\r\n").as_bytes());
    };
    field(&mut b, "path", "/");
    field(&mut b, &format!("{file}S"), &data.len().to_string());
    b.extend_from_slice(
        format!("--{boundary}\r\nContent-Disposition: form-data; name=\"myfile[]\"; filename=\"{file}\"\r\nContent-Type: application/octet-stream\r\n\r\n").as_bytes(),
    );
    b.extend_from_slice(data);
    b.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    b
}

/// Sends one HTTP request and returns the status and body.
fn request(host: &str, port: u16, method: &str, path: &str, content_type: Option<&str>, body: &[u8], timeout: Duration) -> Result<(u16, String), String> {
    let addr: SocketAddr = (host, port).to_socket_addrs().map_err(|e| format!("{host}: {e}"))?.next().ok_or_else(|| format!("{host}: address not found"))?;
    let mut stream = TcpStream::connect_timeout(&addr, timeout.min(Duration::from_secs(5))).map_err(|e| format!("{addr}: {e}"))?;
    let _ = stream.set_nodelay(true);
    let _ = stream.set_read_timeout(Some(Duration::from_millis(120)));
    let _ = stream.set_write_timeout(Some(timeout));
    let mut head = format!("{method} {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\nUser-Agent: EtchRay\r\n");
    if let Some(ct) = content_type {
        head.push_str(&format!("Content-Type: {ct}\r\n"));
    }
    if method != "GET" || !body.is_empty() {
        head.push_str(&format!("Content-Length: {}\r\n", body.len()));
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes()).map_err(|e| e.to_string())?;
    for chunk in body.chunks(8192) {
        stream.write_all(chunk).map_err(|e| e.to_string())?;
    }
    stream.flush().map_err(|e| e.to_string())?;
    let deadline = Instant::now() + timeout;
    let mut raw = Vec::new();
    let mut buf = [0u8; 8192];
    while Instant::now() < deadline && raw.len() < 8 * 1024 * 1024 {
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
            Err(e) => return Err(format!("read failed: {e}")),
        }
    }
    parse_response_bytes(&raw).ok_or_else(|| "invalid reply from the controller".into())
}

/// Uploads G-code to the FluidNC SD card or flash over its web interface.
pub fn upload(host: &str, port: u16, storage: Storage, name: &str, data: &[u8], progress: &mut dyn FnMut(usize, usize)) -> Result<(), String> {
    let name = safe_file_name(name);
    let seed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(1) ^ (std::process::id() as u128);
    let boundary = format!("----EtchRay{seed:032x}");
    let body = multipart(&boundary, &name, data);
    let total = body.len();
    progress(0, total);
    let ct = format!("multipart/form-data; boundary={boundary}");
    let (status, reply) = request(host, port, "POST", storage.http_path(), Some(&ct), &body, Duration::from_secs(60))?;
    progress(total, total);
    if !(200..300).contains(&status) {
        let msg: String = reply.trim().chars().take(200).collect();
        return Err(format!("upload failed (HTTP {status}){}", if msg.is_empty() { String::new() } else { format!(": {msg}") }));
    }
    Ok(())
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
    fn upload_posts_multipart_to_sd_and_flash_and_sanitizes_names() {
        assert_eq!(safe_file_name("My Design (v2).nc"), "my-design-v2.gcode");
        assert_eq!(safe_file_name("..."), "etchray.gcode");
        assert_eq!(run_command(Storage::Sd, "job.gcode"), "$SD/Run=/job.gcode");
        assert_eq!(run_command(Storage::Flash, "job.gcode"), "$LocalFS/Run=/job.gcode");
        let data = b"G21\nG90\nG0 X1\n";
        for (storage, path) in [(Storage::Sd, "/upload"), (Storage::Flash, "/files")] {
            let srv = TcpListener::bind("127.0.0.1:0").unwrap();
            let port = srv.local_addr().unwrap().port();
            let reply = "HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok";
            let h = std::thread::spawn(move || {
                let (mut c, _) = srv.accept().unwrap();
                c.set_read_timeout(Some(Duration::from_millis(300))).unwrap();
                let mut got = Vec::new();
                let mut buf = [0u8; 8192];
                loop {
                    match c.read(&mut buf) {
                        Ok(0) => break,
                        Ok(n) => got.extend_from_slice(&buf[..n]),
                        Err(_) => break,
                    }
                    if got.windows(4).any(|w| w == b"\r\n\r\n") {
                        let head_end = got.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4;
                        let head = String::from_utf8_lossy(&got[..head_end]).to_ascii_lowercase();
                        let len = head.lines().find_map(|l| l.strip_prefix("content-length:")).and_then(|v| v.trim().parse::<usize>().ok()).unwrap_or(0);
                        if got.len() >= head_end + len {
                            break;
                        }
                    }
                }
                let _ = c.write_all(reply.as_bytes());
                got
            });
            upload("127.0.0.1", port, storage, "My Job", data, &mut |_, _| {}).expect("upload");
            let req = h.join().unwrap();
            let text = String::from_utf8_lossy(&req);
            assert!(text.starts_with(&format!("POST {path} HTTP/1.1\r\n")), "{text}");
            assert!(text.contains(&format!("name=\"/my-job.gcodeS\"\r\n\r\n{}", data.len())), "{text}");
            assert!(text.contains("filename=\"/my-job.gcode\""), "{text}");
            assert!(req.windows(data.len()).any(|w| w == data), "file bytes embedded unchanged");
        }
    }

    #[test]
    fn parse_rejects_other_http_services() {
        assert!(parse_esp800("SSH-2.0-OpenSSH_9.6").is_none());
        assert!(parse_esp800("FW version: OtherFirmware 1.0").is_none());
    }
}
