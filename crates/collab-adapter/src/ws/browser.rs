//! The wasm32 half of the socket: a queue the browser's callbacks fill and the frame loop drains.
//!
//! There are no threads on wasm32, so this type cannot block the way [`super::WireSession`] does.
//! It is the data plane instead: the app's `web-sys` callbacks push a whole WebSocket message in
//! and the frame loop takes the outgoing messages out. A message is one [`crate::wire`] frame, so
//! the state machine on top reads the same bytes as the native client.
//!
//! The glue in the application layer is three calls (the app already links `web-sys`):
//!
//! ```text
//! ws.onopen    = () => socket.on_open();
//! ws.onmessage = e  => socket.on_message(&js_sys::Uint8Array::new(&e.data()).to_vec());
//! ws.onclose   = () => socket.on_close();
//! // once per frame, before the adapter reads:
//! while let Some(frame) = socket.poll_outgoing() { ws.send_with_u8_array(&frame).unwrap(); }
//! while let Ok(frame) = socket.recv() { /* feed the wire state machine */ }
//! ```
//!
//! The token is not part of the URL: it goes in the first application frame, exactly as on the
//! desktop (ADR-0008).

use std::collections::VecDeque;

use super::Wire;
use crate::wire::WireError;

/// One browser WebSocket, as the UI frame sees it.
#[derive(Default)]
pub struct BrowserSocket {
    incoming: VecDeque<Vec<u8>>,
    outgoing: VecDeque<Vec<u8>>,
    open: bool,
    closed: bool,
}

impl BrowserSocket {
    /// A socket that has not opened yet. Feed it with the callbacks below.
    pub fn new() -> BrowserSocket {
        BrowserSocket::default()
    }

    /// The socket opened: frames may be sent.
    pub fn on_open(&mut self) {
        self.open = true;
        self.closed = false;
    }

    /// One whole WebSocket message arrived (binary or a text frame's UTF-8 bytes).
    pub fn on_message(&mut self, bytes: &[u8]) {
        if !self.closed {
            self.incoming.push_back(bytes.to_vec());
        }
    }

    /// The socket closed or failed. Queued outgoing frames are dropped: they never crossed.
    pub fn on_close(&mut self) {
        self.open = false;
        self.closed = true;
        self.outgoing.clear();
    }

    /// Whether the socket can send.
    pub fn is_open(&self) -> bool {
        self.open && !self.closed
    }

    /// Take the next frame to hand to `WebSocket::send`.
    pub fn poll_outgoing(&mut self) -> Option<Vec<u8>> {
        self.outgoing.pop_front()
    }

    /// How many frames are waiting for the JS side.
    pub fn pending_outgoing(&self) -> usize {
        self.outgoing.len()
    }
}

impl Wire for BrowserSocket {
    fn send(&mut self, bytes: &[u8]) -> Result<(), WireError> {
        if !self.is_open() {
            return Err(WireError::Closed);
        }
        if bytes.len() > crate::wire::MAX_WIRE_TEXT {
            return Err(WireError::TooLarge { len: bytes.len(), limit: crate::wire::MAX_WIRE_TEXT });
        }
        self.outgoing.push_back(bytes.to_vec());
        Ok(())
    }

    fn recv(&mut self) -> Result<Vec<u8>, WireError> {
        if let Some(bytes) = self.incoming.pop_front() {
            return Ok(bytes);
        }
        if self.closed {
            return Err(WireError::Closed);
        }
        Err(WireError::WouldBlock)
    }

    fn close(&mut self) {
        self.on_close();
    }
}

impl std::fmt::Debug for BrowserSocket {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BrowserSocket").field("open", &self.is_open()).field("incoming", &self.incoming.len()).field("outgoing", &self.outgoing.len()).finish()
    }
}
