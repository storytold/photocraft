//! The browser's data plane on a native socket: the frame loop a `web-sys` callback drives,
//! with a real RFC 6455 connection underneath.
//!
//! On wasm the browser owns the socket: its callbacks push messages in and the UI frame loop
//! takes outgoing frames out. Off the web there is no such owner, so [`BridgedLink`] supplies
//! one — a reader thread fills a [`BrowserSocket`](super::browser::BrowserSocket) through its
//! [`SocketHandle`](super::browser::SocketHandle), and a writer thread sends the frames the frame
//! loop hands over. The replica sees exactly the browser's API
//! ([`BrowserSession`](super::browser_session::BrowserSession) over a `BrowserSocket`), so a
//! native case exercises the browser path over real bytes instead of an in-process pair.
//!
//! This is the test and shell half, not the browser's: the wasm side is
//! [`web`](super::web), which feeds the same socket from `web-sys` callbacks.

use std::sync::mpsc::{self, Sender};
use std::thread::JoinHandle;

use super::Wire;
use super::browser::BrowserSocket;
use super::native::TcpWebSocket;
use crate::wire::WireError;

/// A real connection presented as the browser's non-blocking socket.
pub struct BridgedLink {
    outgoing: Option<Sender<Vec<u8>>>,
    reader: Option<JoinHandle<()>>,
    writer: Option<JoinHandle<()>>,
}

impl BridgedLink {
    /// Dial `url` and return the socket the replica reads, plus the link the frame loop drains to.
    ///
    /// The socket is open when this returns (the upgrade completed), so a join can be sent at once.
    pub fn open(url: &str) -> Result<(BrowserSocket, BridgedLink), WireError> {
        let reader_socket = TcpWebSocket::connect(url)?;
        let writer_socket = reader_socket.try_clone()?;
        let socket = BrowserSocket::new();
        let handle = socket.handle();
        handle.on_open();
        let (outgoing, frames) = mpsc::channel::<Vec<u8>>();

        let reader = std::thread::spawn(move || {
            let mut socket = reader_socket;
            loop {
                match socket.recv() {
                    Ok(bytes) => handle.on_message(&bytes),
                    Err(_) => {
                        // The relay closed or the link was cut: the replica learns it from the
                        // socket, and `BrowserClient::poll` turns it into the `Offline` refusal.
                        handle.on_close();
                        break;
                    }
                }
            }
        });
        let writer = std::thread::spawn(move || {
            let mut socket = writer_socket;
            while let Ok(frame) = frames.recv() {
                if socket.send(&frame).is_err() {
                    break;
                }
            }
            // A polite close, then unblock the reader: `close` writes the close frame and the
            // shutdown ends the shared connection even if the relay never answers it.
            socket.close();
            socket.shutdown();
        });

        Ok((socket, BridgedLink { outgoing: Some(outgoing), reader: Some(reader), writer: Some(writer) }))
    }

    /// Send one frame the frame loop took from the replica.
    pub fn send_frame(&self, bytes: &[u8]) -> Result<(), WireError> {
        let Some(outgoing) = &self.outgoing else {
            return Err(WireError::Closed);
        };
        outgoing.send(bytes.to_vec()).map_err(|_| WireError::Closed)
    }

    /// Close the socket and wait for both threads. Idempotent.
    pub fn close(&mut self) {
        self.outgoing = None;
        if let Some(writer) = self.writer.take() {
            let _ = writer.join();
        }
        if let Some(reader) = self.reader.take() {
            let _ = reader.join();
        }
    }
}

impl Drop for BridgedLink {
    fn drop(&mut self) {
        self.close();
    }
}

impl std::fmt::Debug for BridgedLink {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BridgedLink").field("closed", &self.outgoing.is_none()).finish()
    }
}
