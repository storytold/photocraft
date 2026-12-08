//! The native WebSocket client: RFC 6455 over `std::net::TcpStream`.
//!
//! The cabinet terminates TLS, so this client speaks `ws://` and the host hands it the settled
//! socket; the document and the token never enter the URL. The implementation is deliberately
//! small: a blocking handshake, binary frames with the client mask, ping/pong and close. There is
//! no fragmentation, no extension and no subprotocol, and a frame over [`crate::wire::MAX_WIRE_TEXT`]
//! is refused before allocation. That is the whole surface the relay needs.
//!
//! The socket blocks, so [`super::WireSession`] is driven from the client's transport thread, not
//! from the UI's layout pass (the seam's contract). The browser half is [`super::browser`].

use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use super::Wire;
use crate::wire::{MAX_WIRE_TEXT, WireError, b64_encode};

const WEBSOCKET_GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";
const MAX_HEADER: usize = 16 * 1024;

/// A connected RFC 6455 client.
pub struct TcpWebSocket {
    stream: TcpStream,
    closed: bool,
}

impl TcpWebSocket {
    /// Connect to `ws://host[:port]/path` and complete the upgrade.
    ///
    /// `wss://` is refused: the TLS terminator is the cabinet's host, which passes the settled
    /// socket down. An IPv6 literal needs its brackets and a port (the parser does not guess).
    pub fn connect(url: &str) -> Result<TcpWebSocket, WireError> {
        let (host, port, path) = parse_ws_url(url)?;
        let mut stream = TcpStream::connect((host.as_str(), port)).map_err(io_error)?;
        stream.set_nodelay(true).map_err(io_error)?;
        let key = handshake_key();
        let request = format!(
            "GET {path} HTTP/1.1\r\nHost: {host}:{port}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\n\r\n"
        );
        stream.write_all(request.as_bytes()).map_err(io_error)?;
        stream.flush().map_err(io_error)?;
        let response = read_headers(&mut stream)?;
        let expected = expected_accept(&key);
        let first = response.split("\r\n").next().unwrap_or_default();
        if !first.starts_with("HTTP/1.1 101") {
            return Err(WireError::Protocol(format!("the relay did not upgrade the connection: {first}")));
        }
        let accept = response
            .lines()
            .filter_map(|line| line.split_once(':'))
            .find(|(name, _)| name.eq_ignore_ascii_case("sec-websocket-accept"))
            .map(|(_, value)| value.trim().to_owned());
        if accept.as_deref() != Some(expected.as_str()) {
            return Err(WireError::Protocol("the relay's Sec-WebSocket-Accept does not match the key".to_owned()));
        }
        Ok(TcpWebSocket { stream, closed: false })
    }

    fn write_frame(&mut self, opcode: u8, payload: &[u8]) -> Result<(), WireError> {
        if payload.len() > MAX_WIRE_TEXT {
            return Err(WireError::TooLarge { len: payload.len(), limit: MAX_WIRE_TEXT });
        }
        let mut frame = Vec::with_capacity(payload.len().saturating_add(14));
        frame.push(0x80 | (opcode & 0x0f));
        let len = payload.len();
        if len < 126 {
            frame.push(0x80 | len as u8);
        } else if len <= usize::from(u16::MAX) {
            frame.push(0x80 | 126);
            frame.extend_from_slice(&(len as u16).to_be_bytes());
        } else {
            frame.push(0x80 | 127);
            frame.extend_from_slice(&(len as u64).to_be_bytes());
        }
        let mask = mask_key();
        frame.extend_from_slice(&mask);
        frame.extend(payload.iter().enumerate().map(|(i, byte)| byte ^ mask[i % 4]));
        self.stream.write_all(&frame).map_err(io_error)?;
        self.stream.flush().map_err(io_error)
    }

    fn read_frame(&mut self) -> Result<(u8, Vec<u8>), WireError> {
        let mut head = [0u8; 2];
        self.stream.read_exact(&mut head).map_err(io_error)?;
        let fin = head[0] & 0x80 != 0;
        let opcode = head[0] & 0x0f;
        let masked = head[1] & 0x80 != 0;
        let mut len = u64::from(head[1] & 0x7f);
        if !fin {
            return Err(WireError::Protocol("fragmented frames are not part of this wire".to_owned()));
        }
        if len == 126 {
            let mut bytes = [0u8; 2];
            self.stream.read_exact(&mut bytes).map_err(io_error)?;
            len = u64::from(u16::from_be_bytes(bytes));
        } else if len == 127 {
            let mut bytes = [0u8; 8];
            self.stream.read_exact(&mut bytes).map_err(io_error)?;
            len = u64::from_be_bytes(bytes);
        }
        if len > MAX_WIRE_TEXT as u64 {
            return Err(WireError::TooLarge { len: usize::try_from(len).unwrap_or(usize::MAX), limit: MAX_WIRE_TEXT });
        }
        let mask = if masked {
            let mut bytes = [0u8; 4];
            self.stream.read_exact(&mut bytes).map_err(io_error)?;
            Some(bytes)
        } else {
            None
        };
        let mut payload = vec![0u8; len as usize];
        self.stream.read_exact(&mut payload).map_err(io_error)?;
        if let Some(mask) = mask {
            for (i, byte) in payload.iter_mut().enumerate() {
                *byte ^= mask[i % 4];
            }
        }
        Ok((opcode, payload))
    }
}

impl Wire for TcpWebSocket {
    fn send(&mut self, bytes: &[u8]) -> Result<(), WireError> {
        if self.closed {
            return Err(WireError::Closed);
        }
        self.write_frame(0x2, bytes)
    }

    fn recv(&mut self) -> Result<Vec<u8>, WireError> {
        loop {
            let (opcode, payload) = self.read_frame()?;
            match opcode {
                0x1 | 0x2 => return Ok(payload),
                0x8 => {
                    self.closed = true;
                    return Err(WireError::Closed);
                }
                0x9 => self.write_frame(0xA, &payload)?,
                0xA => {}
                other => return Err(WireError::Protocol(format!("unexpected WebSocket opcode {other}"))),
            }
        }
    }

    fn close(&mut self) {
        if !self.closed {
            let _ = self.write_frame(0x8, &[]);
            self.closed = true;
        }
    }
}

impl std::fmt::Debug for TcpWebSocket {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TcpWebSocket").field("closed", &self.closed).finish()
    }
}

fn io_error(error: std::io::Error) -> WireError {
    WireError::Io(error.to_string())
}

/// Split `ws://host[:port]/path`.
fn parse_ws_url(url: &str) -> Result<(String, u16, String), WireError> {
    let rest =
        url.strip_prefix("ws://").ok_or_else(|| WireError::Unsupported("only ws:// is accepted here; wss:// is terminated by the cabinet host".to_owned()))?;
    let (authority, path) = match rest.find('/') {
        Some(index) => (&rest[..index], &rest[index..]),
        None => (rest, "/"),
    };
    if authority.is_empty() {
        return Err(WireError::Protocol("the WebSocket URL has no host".to_owned()));
    }
    let (host, port) = match authority.rsplit_once(':') {
        Some((host, port)) if !host.is_empty() => {
            (host.to_owned(), port.parse::<u16>().map_err(|_| WireError::Protocol("the WebSocket URL has an invalid port".to_owned()))?)
        }
        _ => (authority.to_owned(), 80),
    };
    Ok((host, port, path.to_owned()))
}

fn read_headers(stream: &mut TcpStream) -> Result<String, WireError> {
    let mut out = Vec::new();
    let mut byte = [0u8; 1];
    while out.len() < MAX_HEADER {
        stream.read_exact(&mut byte).map_err(io_error)?;
        out.push(byte[0]);
        if out.ends_with(b"\r\n\r\n") {
            return String::from_utf8(out).map_err(|_| WireError::Protocol("the handshake is not UTF-8".to_owned()));
        }
    }
    Err(WireError::Protocol("the handshake headers are too long".to_owned()))
}

fn handshake_key() -> String {
    let mut bytes = [0u8; 16];
    let mut filled = false;
    if let Ok(mut file) = std::fs::File::open("/dev/urandom") {
        filled = file.read_exact(&mut bytes).is_ok();
    }
    if !filled {
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map(|duration| duration.as_nanos()).unwrap_or(0);
        let pid = u64::from(std::process::id());
        let mixed = (nanos as u64) ^ pid.rotate_left(32) ^ (std::ptr::addr_of!(bytes) as usize as u64);
        bytes[..8].copy_from_slice(&mixed.to_be_bytes());
        bytes[8..].copy_from_slice(&mixed.rotate_left(29).to_be_bytes());
    }
    b64_encode(&bytes)
}

fn expected_accept(key: &str) -> String {
    let mut data = String::with_capacity(key.len() + WEBSOCKET_GUID.len());
    data.push_str(key);
    data.push_str(WEBSOCKET_GUID);
    b64_encode(&sha1(data.as_bytes()))
}

static MASKS: AtomicU32 = AtomicU32::new(0x9E37_79B9);

fn mask_key() -> [u8; 4] {
    let counter = MASKS.fetch_add(0x9E37_79B9, Ordering::Relaxed);
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map(|duration| duration.subsec_nanos()).unwrap_or(0);
    (counter ^ nanos).to_be_bytes()
}

/// SHA-1, as RFC 6455's handshake needs it.
fn sha1(data: &[u8]) -> [u8; 20] {
    let mut state = [0x6745_2301u32, 0xEFCD_AB89, 0x98BA_DCFE, 0x1032_5476, 0xC3D2_E1F0];
    let mut message = data.to_vec();
    let bits = (data.len() as u64).wrapping_mul(8);
    message.push(0x80);
    while message.len() % 64 != 56 {
        message.push(0);
    }
    message.extend_from_slice(&bits.to_be_bytes());
    for chunk in message.as_chunks::<64>().0 {
        let mut words = [0u32; 80];
        for (i, word) in words.iter_mut().take(16).enumerate() {
            *word = u32::from_be_bytes([chunk[i * 4], chunk[i * 4 + 1], chunk[i * 4 + 2], chunk[i * 4 + 3]]);
        }
        for i in 16..80 {
            words[i] = (words[i - 3] ^ words[i - 8] ^ words[i - 14] ^ words[i - 16]).rotate_left(1);
        }
        let (mut a, mut b, mut c, mut d, mut e) = (state[0], state[1], state[2], state[3], state[4]);
        for (i, word) in words.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | ((!b) & d), 0x5A82_7999),
                20..=39 => (b ^ c ^ d, 0x6ED9_EBA1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1B_BCDC),
                _ => (b ^ c ^ d, 0xCA62_C1D6),
            };
            let temp = a.rotate_left(5).wrapping_add(f).wrapping_add(e).wrapping_add(k).wrapping_add(*word);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }
        state[0] = state[0].wrapping_add(a);
        state[1] = state[1].wrapping_add(b);
        state[2] = state[2].wrapping_add(c);
        state[3] = state[3].wrapping_add(d);
        state[4] = state[4].wrapping_add(e);
    }
    let mut out = [0u8; 20];
    for (i, word) in state.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{TcpWebSocket, Wire, parse_ws_url, sha1};
    use crate::wire::b64_encode;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    #[test]
    fn sha1_matches_the_rfc_3174_vectors() {
        assert_eq!(hex(&sha1(b"abc")), "a9993e364706816aba3e25717850c26c9cd0d89d");
        assert_eq!(hex(&sha1(b"")), "da39a3ee5e6b4b0d3255bfef95601890afd80709");
        assert_eq!(hex(&sha1(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq")), "84983e441c3bd26ebaae4aa1f95129e5e54670f1");
    }

    #[test]
    fn url_parsing_keeps_the_path_and_the_port() {
        assert_eq!(parse_ws_url("ws://127.0.0.1:9000/room?x=1"), Ok(("127.0.0.1".to_owned(), 9000, "/room?x=1".to_owned())));
        assert_eq!(parse_ws_url("ws://relay.local"), Ok(("relay.local".to_owned(), 80, "/".to_owned())));
        assert!(parse_ws_url("wss://relay.local/room").is_err());
    }

    /// A tiny RFC 6455 server: upgrades, reads one masked binary frame and echoes it back.
    #[test]
    fn connect_send_and_receive_over_a_socket() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("a loopback port");
        let port = listener.local_addr().expect("an address").port();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("the client connects");
            let mut request = Vec::new();
            let mut byte = [0u8; 1];
            while !request.ends_with(b"\r\n\r\n") {
                stream.read_exact(&mut byte).expect("a request byte");
                request.push(byte[0]);
            }
            let key = String::from_utf8(request)
                .expect("a UTF-8 request")
                .lines()
                .filter_map(|line| line.split_once(':'))
                .find(|(name, _)| name.eq_ignore_ascii_case("sec-websocket-key"))
                .map(|(_, value)| value.trim().to_owned())
                .expect("a key");
            let mut accept = key.clone();
            accept.push_str(super::WEBSOCKET_GUID);
            let response = format!(
                "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {}\r\n\r\n",
                b64_encode(&sha1(accept.as_bytes()))
            );
            stream.write_all(response.as_bytes()).expect("a response");
            let mut head = [0u8; 2];
            stream.read_exact(&mut head).expect("a frame head");
            let masked = head[1] & 0x80 != 0;
            let len = usize::from(head[1] & 0x7f);
            let mask = if masked {
                let mut mask = [0u8; 4];
                stream.read_exact(&mut mask).expect("a mask");
                Some(mask)
            } else {
                None
            };
            let mut payload = vec![0u8; len];
            stream.read_exact(&mut payload).expect("a payload");
            if let Some(mask) = mask {
                for (i, byte) in payload.iter_mut().enumerate() {
                    *byte ^= mask[i % 4];
                }
            }
            let mut reply = vec![0x82, payload.len() as u8];
            reply.extend_from_slice(&payload);
            stream.write_all(&reply).expect("an echo");
        });

        let mut client = TcpWebSocket::connect(&format!("ws://127.0.0.1:{port}/room")).expect("the handshake");
        client.send(b"hello").expect("the frame is written");
        assert_eq!(client.recv().expect("the echo"), b"hello");
        client.close();
        server.join().expect("the server stops");
    }

    fn hex(bytes: &[u8]) -> String {
        let mut out = String::with_capacity(bytes.len() * 2);
        for byte in bytes {
            out.push_str(&format!("{byte:02x}"));
        }
        out
    }
}
