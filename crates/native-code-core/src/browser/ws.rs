//! Minimal RFC 6455 client for loopback Chrome DevTools Protocol endpoints.
//!
//! The app only talks to a browser it launched on `127.0.0.1`, so this client
//! implements just what CDP needs: masked text frames, fragmentation, ping/pong
//! and close. Avoiding a TLS/WebSocket dependency keeps the native binary lean.
use base64::Engine;
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::{Shutdown, TcpStream, ToSocketAddrs},
    sync::{Arc, Mutex},
    time::Duration,
};

const MAX_MESSAGE_BYTES: usize = 64 * 1024 * 1024;
const MAX_HANDSHAKE_BYTES: usize = 16 * 1024;
const WS_GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";

pub struct WsWriter {
    stream: Mutex<TcpStream>,
}

pub struct WsReader {
    stream: BufReader<TcpStream>,
}

impl WsWriter {
    fn lock(&self) -> Result<std::sync::MutexGuard<'_, TcpStream>, String> {
        self.stream
            .lock()
            .map_err(|_| "WebSocket writer unavailable".to_owned())
    }

    pub fn send_text(&self, text: &str) -> Result<(), String> {
        let mut stream = self.lock()?;
        write_frame(&mut stream, 0x1, text.as_bytes())
    }

    fn send_control(&self, opcode: u8, payload: &[u8]) -> Result<(), String> {
        let mut stream = self.lock()?;
        write_frame(&mut stream, opcode, payload)
    }

    pub fn close(&self) {
        let _ = self.send_control(0x8, &[]);
        if let Ok(stream) = self.stream.lock() {
            let _ = stream.shutdown(Shutdown::Both);
        }
    }

    pub fn shutdown(&self) {
        if let Ok(stream) = self.stream.lock() {
            let _ = stream.shutdown(Shutdown::Both);
        }
    }
}

impl WsReader {
    /// Reads one complete text message. Control frames are handled internally.
    pub fn read_text(&mut self, writer: &WsWriter) -> Result<String, String> {
        let mut message = Vec::new();
        let mut expecting_continuation = false;
        loop {
            let mut head = [0u8; 2];
            self.stream
                .read_exact(&mut head)
                .map_err(|e| format!("WebSocket closed: {e}"))?;
            let fin = head[0] & 0x80 != 0;
            let opcode = head[0] & 0x0f;
            let masked = head[1] & 0x80 != 0;
            let mut length = u64::from(head[1] & 0x7f);
            if length == 126 {
                let mut ext = [0u8; 2];
                self.stream
                    .read_exact(&mut ext)
                    .map_err(|e| format!("WebSocket closed: {e}"))?;
                length = u64::from(u16::from_be_bytes(ext));
            } else if length == 127 {
                let mut ext = [0u8; 8];
                self.stream
                    .read_exact(&mut ext)
                    .map_err(|e| format!("WebSocket closed: {e}"))?;
                length = u64::from_be_bytes(ext);
            }
            if length > MAX_MESSAGE_BYTES as u64 {
                return Err("WebSocket message exceeds the 64 MiB limit".into());
            }
            let mut mask = [0u8; 4];
            if masked {
                self.stream
                    .read_exact(&mut mask)
                    .map_err(|e| format!("WebSocket closed: {e}"))?;
            }
            let mut payload = vec![0u8; length as usize];
            self.stream
                .read_exact(&mut payload)
                .map_err(|e| format!("WebSocket closed: {e}"))?;
            if masked {
                for (index, byte) in payload.iter_mut().enumerate() {
                    *byte ^= mask[index % 4];
                }
            }
            match opcode {
                0x0 => {
                    if !expecting_continuation {
                        return Err("Unexpected WebSocket continuation frame".into());
                    }
                    if message.len() + payload.len() > MAX_MESSAGE_BYTES {
                        return Err("WebSocket message exceeds the 64 MiB limit".into());
                    }
                    message.extend_from_slice(&payload);
                    if fin {
                        return String::from_utf8(message)
                            .map_err(|_| "WebSocket text frame was not UTF-8".into());
                    }
                }
                0x1 | 0x2 => {
                    if expecting_continuation {
                        return Err("Interleaved WebSocket data frame".into());
                    }
                    message.clear();
                    message.extend_from_slice(&payload);
                    if fin {
                        return String::from_utf8(message)
                            .map_err(|_| "WebSocket text frame was not UTF-8".into());
                    }
                    expecting_continuation = true;
                }
                0x8 => return Err("WebSocket closed by browser".into()),
                0x9 => {
                    let _ = writer.send_control(0xA, &payload);
                }
                0xA => {}
                other => return Err(format!("Unsupported WebSocket opcode {other}")),
            }
        }
    }
}

fn write_frame(stream: &mut TcpStream, opcode: u8, payload: &[u8]) -> Result<(), String> {
    let mut frame = Vec::with_capacity(payload.len() + 14);
    frame.push(0x80 | opcode);
    let mask_bit = 0x80;
    if payload.len() < 126 {
        frame.push(mask_bit | payload.len() as u8);
    } else if payload.len() <= u16::MAX as usize {
        frame.push(mask_bit | 126);
        frame.extend_from_slice(&(payload.len() as u16).to_be_bytes());
    } else {
        frame.push(mask_bit | 127);
        frame.extend_from_slice(&(payload.len() as u64).to_be_bytes());
    }
    let mask = rand::random::<[u8; 4]>();
    frame.extend_from_slice(&mask);
    for (index, byte) in payload.iter().enumerate() {
        frame.push(byte ^ mask[index % 4]);
    }
    stream
        .write_all(&frame)
        .and_then(|_| stream.flush())
        .map_err(|e| format!("WebSocket write failed: {e}"))
}

/// Upgrades a loopback `ws://host:port/path` connection.
pub fn connect(url: &str, timeout: Duration) -> Result<(WsReader, Arc<WsWriter>), String> {
    let (host, port, path) = parse_ws_url(url)?;
    let address = (host.as_str(), port)
        .to_socket_addrs()
        .map_err(|e| format!("Invalid DevTools address {host}:{port}: {e}"))?
        .next()
        .ok_or_else(|| format!("DevTools address {host}:{port} did not resolve"))?;
    let stream = TcpStream::connect_timeout(&address, timeout)
        .map_err(|e| format!("Cannot connect to the browser DevTools endpoint: {e}"))?;
    let _ = stream.set_nodelay(true);
    let _ = stream.set_read_timeout(Some(timeout));
    let _ = stream.set_write_timeout(Some(timeout));
    let key = base64::engine::general_purpose::STANDARD.encode(rand::random::<[u8; 16]>());
    let request = format!(
        "GET {path} HTTP/1.1\r\nHost: {host}:{port}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\n\r\n"
    );
    let mut writer = stream
        .try_clone()
        .map_err(|e| format!("Cannot clone DevTools socket: {e}"))?;
    writer
        .write_all(request.as_bytes())
        .and_then(|_| writer.flush())
        .map_err(|e| format!("Cannot send WebSocket handshake: {e}"))?;
    let mut reader = BufReader::new(stream);
    let mut response = Vec::new();
    loop {
        let mut line = String::new();
        let read = reader
            .read_line(&mut line)
            .map_err(|e| format!("WebSocket handshake failed: {e}"))?;
        if read == 0 {
            return Err("WebSocket handshake closed before headers".into());
        }
        response.extend_from_slice(line.as_bytes());
        if response.len() > MAX_HANDSHAKE_BYTES {
            return Err("WebSocket handshake headers are too large".into());
        }
        if line == "\r\n" || line == "\n" {
            break;
        }
    }
    let text = String::from_utf8_lossy(&response);
    let status = text.lines().next().unwrap_or_default();
    if !status.contains(" 101 ") {
        return Err(format!("DevTools rejected the WebSocket upgrade: {status}"));
    }
    let expected = {
        use sha1::{Digest, Sha1};
        let mut hasher = Sha1::new();
        hasher.update(key.as_bytes());
        hasher.update(WS_GUID.as_bytes());
        base64::engine::general_purpose::STANDARD.encode(hasher.finalize())
    };
    let accepted = text.lines().any(|line| {
        let Some((name, value)) = line.split_once(':') else {
            return false;
        };
        name.eq_ignore_ascii_case("sec-websocket-accept") && value.trim() == expected
    });
    if !accepted {
        return Err("WebSocket handshake did not confirm Sec-WebSocket-Accept".into());
    }
    let _ = reader.get_ref().set_read_timeout(None);
    let _ = writer.set_write_timeout(Some(Duration::from_secs(15)));
    Ok((
        WsReader { stream: reader },
        Arc::new(WsWriter {
            stream: Mutex::new(writer),
        }),
    ))
}

fn parse_ws_url(url: &str) -> Result<(String, u16, String), String> {
    let rest = url
        .strip_prefix("ws://")
        .ok_or_else(|| format!("Only loopback ws:// DevTools endpoints are supported: {url}"))?;
    let (authority, path) = match rest.split_once('/') {
        Some((authority, path)) => (authority, format!("/{path}")),
        None => (rest, "/".to_owned()),
    };
    let (host, port) = authority
        .rsplit_once(':')
        .ok_or_else(|| format!("DevTools endpoint has no port: {url}"))?;
    let port: u16 = port
        .parse()
        .map_err(|_| format!("DevTools endpoint has an invalid port: {url}"))?;
    let host = host.trim_matches(['[', ']']).to_owned();
    if !matches!(host.as_str(), "127.0.0.1" | "localhost" | "::1") {
        return Err(format!("Refusing a non-loopback DevTools endpoint: {host}"));
    }
    Ok((host, port, path))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::thread;

    #[test]
    fn rejects_non_loopback_and_malformed_endpoints() {
        assert!(parse_ws_url("wss://example.com/devtools").is_err());
        assert!(parse_ws_url("ws://10.0.0.5:9222/devtools").is_err());
        assert!(parse_ws_url("ws://127.0.0.1/devtools").is_err());
        assert_eq!(
            parse_ws_url("ws://127.0.0.1:9222/devtools/browser/x").unwrap(),
            ("127.0.0.1".into(), 9222, "/devtools/browser/x".into())
        );
    }

    #[test]
    fn exchanges_masked_client_frames_and_handles_fragmented_server_messages() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut headers = Vec::new();
            let mut byte = [0u8; 1];
            while !headers.ends_with(b"\r\n\r\n") {
                stream.read_exact(&mut byte).unwrap();
                headers.push(byte[0]);
            }
            let headers = String::from_utf8(headers).unwrap();
            let key = headers
                .lines()
                .find_map(|line| line.strip_prefix("Sec-WebSocket-Key: "))
                .unwrap();
            use sha1::{Digest, Sha1};
            let mut hasher = Sha1::new();
            hasher.update(key.as_bytes());
            hasher.update(WS_GUID.as_bytes());
            let accept = base64::engine::general_purpose::STANDARD.encode(hasher.finalize());
            write!(
                stream,
                "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n"
            )
            .unwrap();
            stream.flush().unwrap();
            // Client frame must be masked.
            let mut head = [0u8; 2];
            stream.read_exact(&mut head).unwrap();
            assert_eq!(head[1] & 0x80, 0x80);
            let len = (head[1] & 0x7f) as usize;
            let mut mask = [0u8; 4];
            stream.read_exact(&mut mask).unwrap();
            let mut payload = vec![0u8; len];
            stream.read_exact(&mut payload).unwrap();
            for (index, byte) in payload.iter_mut().enumerate() {
                *byte ^= mask[index % 4];
            }
            assert_eq!(String::from_utf8(payload).unwrap(), "ping-cdp");
            // Fragmented server message: "hel" + "lo".
            stream.write_all(&[0x01, 3]).unwrap();
            stream.write_all(b"hel").unwrap();
            stream.write_all(&[0x80, 2]).unwrap();
            stream.write_all(b"lo").unwrap();
            stream.flush().unwrap();
            thread::sleep(Duration::from_millis(20));
        });
        let (mut reader, writer) = connect(
            &format!("ws://127.0.0.1:{port}/devtools/browser/x"),
            Duration::from_secs(2),
        )
        .unwrap();
        writer.send_text("ping-cdp").unwrap();
        assert_eq!(reader.read_text(&writer).unwrap(), "hello");
        server.join().unwrap();
    }
}
