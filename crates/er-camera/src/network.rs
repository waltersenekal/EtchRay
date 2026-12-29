//! Network camera capture: HTTP(S) MJPEG streams and JPEG snapshots natively, and RTSP/RTMP
//! through an installed `ffmpeg` executable.

use crate::Frame;
use std::io::Read;
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

pub(crate) fn capture(url: &str, allow_invalid_tls: bool, latest: &Mutex<Option<Frame>>, stop: &AtomicBool) -> Result<(), String> {
    let url = url.trim();
    if url.is_empty() {
        return Err("Enter a network camera URL (http://, https:// or rtsp://).".into());
    }
    let lower = url.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        capture_http(url, allow_invalid_tls, latest, stop)
    } else if lower.starts_with("rtsp://") || lower.starts_with("rtsps://") || lower.starts_with("rtmp://") || lower.starts_with("udp://") {
        capture_ffmpeg(url, latest, stop)
    } else {
        Err("Network camera URL must start with http://, https://, rtsp:// or rtmp://.".into())
    }
}

fn publish(latest: &Mutex<Option<Frame>>, sequence: &mut u64, width: usize, height: usize, rgb: Vec<u8>) {
    *sequence += 1;
    *latest.lock().unwrap() = Some(Frame { width, height, rgb, sequence: *sequence });
}

fn decode_frame(bytes: &[u8]) -> Result<(usize, usize, Vec<u8>), String> {
    let image = image::load_from_memory(bytes).map_err(|e| format!("network camera image: {e}"))?;
    let rgb = image.to_rgb8();
    Ok((rgb.width() as usize, rgb.height() as usize, rgb.into_raw()))
}

/// Pulls complete JPEG frames (`FF D8 … FF D9`) out of a byte stream, leaving any partial frame
/// in `buf` for the next read.
fn extract_jpegs(buf: &mut Vec<u8>) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    loop {
        let Some(start) = buf.windows(2).position(|w| w == [0xFF, 0xD8]) else {
            if buf.len() > 1 {
                let keep = buf.len() - 1;
                buf.drain(..keep);
            }
            break;
        };
        if start > 0 {
            buf.drain(..start);
        }
        let Some(end) = buf[2..].windows(2).position(|w| w == [0xFF, 0xD9]).map(|i| i + 4) else {
            if buf.len() > 8 * 1024 * 1024 {
                buf.clear();
            }
            break;
        };
        out.push(buf.drain(..end).collect());
    }
    out
}

fn capture_http(url: &str, allow_invalid_tls: bool, latest: &Mutex<Option<Frame>>, stop: &AtomicBool) -> Result<(), String> {
    let mut builder = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_connect(Some(Duration::from_secs(6)))
        .timeout_recv_response(Some(Duration::from_secs(10)))
        .timeout_global(None);
    if allow_invalid_tls {
        builder = builder.tls_config(ureq::tls::TlsConfig::builder().disable_verification(true).build());
    }
    let agent = ureq::Agent::new_with_config(builder.build());
    let mut sequence = 0u64;
    loop {
        if stop.load(Ordering::Relaxed) {
            return Ok(());
        }
        let mut response = agent.get(url).call().map_err(|e| format!("Could not open {url}: {e}"))?;
        let status = response.status().as_u16();
        if !(200..300).contains(&status) {
            return Err(format!("The network camera answered HTTP {status} for {url}"));
        }
        let content_type = response.headers().get("content-type").and_then(|v| v.to_str().ok()).unwrap_or("").to_ascii_lowercase();
        let stream = content_type.contains("multipart") || content_type.contains("mjpeg") || content_type.contains("motion-jpeg") || content_type.contains("mjpg");
        if stream {
            let mut reader = response.body_mut().as_reader();
            let mut buf = Vec::new();
            let mut chunk = [0u8; 8192];
            let mut got = false;
            loop {
                if stop.load(Ordering::Relaxed) {
                    return Ok(());
                }
                let n = reader.read(&mut chunk).map_err(|e| format!("Network camera read failed: {e}"))?;
                if n == 0 {
                    break;
                }
                buf.extend_from_slice(&chunk[..n]);
                for frame in extract_jpegs(&mut buf) {
                    if let Ok((w, h, rgb)) = decode_frame(&frame) {
                        publish(latest, &mut sequence, w, h, rgb);
                        got = true;
                    }
                }
            }
            if stop.load(Ordering::Relaxed) {
                return Ok(());
            }
            return Err(if got {
                "The network camera stream ended. Press Start to reconnect.".into()
            } else {
                "The network camera stream ended without an image.".into()
            });
        }
        // A plain image URL (snapshot camera): decode it and poll again.
        let bytes = response.body_mut().read_to_vec().map_err(|e| format!("Network camera read failed: {e}"))?;
        let (w, h, rgb) = decode_frame(&bytes)?;
        publish(latest, &mut sequence, w, h, rgb);
        for _ in 0..20 {
            if stop.load(Ordering::Relaxed) {
                return Ok(());
            }
            thread::sleep(Duration::from_millis(10));
        }
    }
}

fn capture_ffmpeg(url: &str, latest: &Mutex<Option<Frame>>, stop: &AtomicBool) -> Result<(), String> {
    let mut command = Command::new("ffmpeg");
    command.arg("-nostdin").arg("-loglevel").arg("error");
    if url.to_ascii_lowercase().starts_with("rtsp") {
        command.arg("-rtsp_transport").arg("tcp");
    }
    command
        .arg("-i")
        .arg(url)
        .args(["-an", "-f", "image2pipe", "-vcodec", "mjpeg", "-q:v", "4", "-"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut child = command.spawn().map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            "RTSP/RTMP network cameras need ffmpeg in PATH (or use an HTTP MJPEG or snapshot URL).".to_string()
        } else {
            format!("Could not start ffmpeg for the network camera: {e}")
        }
    })?;
    let mut stdout = child.stdout.take().ok_or_else(|| "Could not open ffmpeg's image output".to_string())?;
    let mut buf = Vec::new();
    let mut chunk = [0u8; 8192];
    let mut sequence = 0u64;
    let mut got = false;
    loop {
        if stop.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            return Ok(());
        }
        match stdout.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                buf.extend_from_slice(&chunk[..n]);
                for frame in extract_jpegs(&mut buf) {
                    if let Ok((w, h, rgb)) = decode_frame(&frame) {
                        publish(latest, &mut sequence, w, h, rgb);
                        got = true;
                    }
                }
            }
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("ffmpeg camera read failed: {e}"));
            }
        }
    }
    let status = child.wait().map(|s| s.to_string()).unwrap_or_default();
    if stop.load(Ordering::Relaxed) {
        Ok(())
    } else {
        Err(format!(
            "ffmpeg ended{}; check the network camera URL and credentials (ffmpeg {status}).",
            if got { "" } else { " without an image" }
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::net::TcpListener;
    use std::sync::Arc;

    fn test_jpeg() -> Vec<u8> {
        let image = image::RgbImage::from_pixel(4, 3, image::Rgb([10, 20, 30]));
        let mut out = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 85).encode_image(&image).unwrap();
        out
    }

    #[test]
    fn extracts_jpeg_frames_across_chunk_boundaries() {
        let jpeg = test_jpeg();
        let mut stream = vec![0u8, 1, 2];
        stream.extend_from_slice(&jpeg);
        stream.extend_from_slice(b"junk");
        stream.extend_from_slice(&jpeg);
        let mut buf = Vec::new();
        let mut frames = Vec::new();
        for chunk in stream.chunks(7) {
            buf.extend_from_slice(chunk);
            frames.extend(extract_jpegs(&mut buf));
        }
        assert_eq!(frames.len(), 2);
        assert!(frames.iter().all(|f| f.starts_with(&[0xFF, 0xD8]) && f.ends_with(&[0xFF, 0xD9])));
        assert_eq!(decode_frame(&frames[0]).unwrap().0, 4);
    }

    #[test]
    fn network_camera_reads_mjpeg_stream_and_reports_bad_urls() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let jpeg = test_jpeg();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0u8; 1024];
            let _ = stream.read(&mut request);
            stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: multipart/x-mixed-replace; boundary=frame\r\nConnection: close\r\n\r\n").unwrap();
            for _ in 0..3 {
                stream.write_all(b"--frame\r\nContent-Type: image/jpeg\r\n\r\n").unwrap();
                stream.write_all(&jpeg).unwrap();
                stream.write_all(b"\r\n").unwrap();
                let _ = stream.flush();
                thread::sleep(Duration::from_millis(20));
            }
        });
        let camera = crate::CameraStream::start_network(&format!("http://127.0.0.1:{port}/video"), false);
        let mut got = None;
        for _ in 0..100 {
            if let Some(frame) = camera.latest() {
                got = Some(frame);
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }
        let frame = got.expect("a frame from the MJPEG stream");
        assert_eq!((frame.width, frame.height), (4, 3));
        assert_eq!(frame.rgb.len(), 4 * 3 * 3);
        drop(camera);
        let _ = server.join();

        let bad = crate::CameraStream::start_network("ftp://192.168.1.50/video", false);
        let mut error = None;
        for _ in 0..100 {
            if let Some(e) = bad.error() {
                error = Some(e);
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        assert!(error.unwrap_or_default().contains("must start with"));
    }

    #[test]
    fn snapshot_camera_polls_a_plain_image_url() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let jpeg = Arc::new(test_jpeg());
        let stop_server = Arc::new(AtomicBool::new(false));
        let s = stop_server.clone();
        let server = thread::spawn(move || {
            for conn in listener.incoming() {
                if s.load(Ordering::Relaxed) {
                    break;
                }
                let Ok(mut stream) = conn else { continue };
                let mut request = [0u8; 1024];
                let _ = stream.read(&mut request);
                let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: image/jpeg\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", jpeg.len());
                let _ = stream.write_all(&jpeg);
                let _ = stream.flush();
            }
        });
        let camera = crate::CameraStream::start_network(&format!("http://127.0.0.1:{port}/snapshot.jpg"), false);
        let mut got = None;
        for _ in 0..100 {
            if let Some(frame) = camera.latest() {
                got = Some(frame);
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(got.expect("snapshot frame").width, 4);
        drop(camera);
        stop_server.store(true, Ordering::Relaxed);
        let _ = std::net::TcpStream::connect(("127.0.0.1", port));
        let _ = server.join();
    }
}
