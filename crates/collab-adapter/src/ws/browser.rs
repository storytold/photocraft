//! The wasm32 half of the socket: the callbacks, and a request/answer automaton over them.
//!
//! There are no threads on wasm32, so this type cannot block the way [`super::WireSession`] does.
//! [`BrowserSocket`] is the data plane: the app's `web-sys` callbacks push a whole WebSocket
//! message in and the frame loop takes the outgoing messages out. [`BrowserClient`] is the
//! automaton on top: one request at a time, a client-chosen correlation id, and an answer that
//! is handed back to the caller when it arrives. The bytes are exactly the [`crate::wire`]
//! messages the native client reads.
//!
//! The glue in the application layer is three calls (the app already links `web-sys`):
//!
//! ```text
//! ws.onopen    = () => session.on_open();
//! ws.onmessage = e  => session.on_message(&js_sys::Uint8Array::new(&e.data()).to_vec());
//! ws.onclose   = () => session.on_close();
//! // once per frame:
//! while let Some(frame) = session.poll_outgoing() { ws.send_with_u8_array(&frame).unwrap(); }
//! while let Some(event) = session.step()? { /* the document already moved */ }
//! ```
//!
//! The token is not part of the URL: it goes in the first application frame, exactly as on the
//! desktop (ADR-0008).
//!
//! ## What a close means
//!
//! A request is *handed to the JS side* when the frame loop takes its bytes from
//! [`BrowserSocket::poll_outgoing`]. A close before that point is unambiguous: the frame never
//! left the process, so [`RefusalCode::Offline`](crate::seam::RefusalCode::Offline) says resend.
//! A close after it is ambiguous: the browser may have flushed the frame before the socket
//! failed, so the request may be sequenced and its answer lost. [`BrowserClient`] keeps that
//! distinction in the refusal's detail, and a submission in that state is **not** resent — the
//! caller rejoins and syncs to learn whether it landed. The adapter never pretends a request
//! crossed, and never guesses that it did not.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use super::{Wire, wire_refusal};
use crate::seam::{Peer, Presence, Refusal, RefusalCode, Role};
use crate::wire::{self, ClientMsg, ServerMsg, WireEdit, WireError};

/// One browser WebSocket, as the UI frame sees it.
///
/// The queues live behind a shared lock, so the JS callbacks can feed the same socket through a
/// [`SocketHandle`] while the session owns the [`BrowserSocket`] (the glue in the app layer).
#[derive(Default)]
pub struct BrowserSocket {
    inner: Arc<Mutex<Channel>>,
}

#[derive(Default)]
struct Channel {
    incoming: VecDeque<Vec<u8>>,
    outgoing: VecDeque<Vec<u8>>,
    open: bool,
    closed: bool,
}

/// How many answers may wait for the frame loop before the socket gives up.
///
/// The relay answers one request at a time, so a queue this long means the peer is sending frames
/// nobody asked for. Dropping the socket is the safe end: the replica reports `Offline` instead of
/// growing without bound.
const MAX_QUEUED_INCOMING: usize = 64;

/// Queue one message, closing the socket when the queue is already full.
fn accept_message(channel: &mut Channel, bytes: &[u8]) {
    if channel.closed {
        return;
    }
    if channel.incoming.len() >= MAX_QUEUED_INCOMING {
        channel.open = false;
        channel.closed = true;
        channel.outgoing.clear();
        return;
    }
    channel.incoming.push_back(bytes.to_vec());
}

/// The callbacks' end of a [`BrowserSocket`]: the app's `web-sys` closures write through this.
///
/// It is the same queue the session reads, so a message handed here is visible to
/// [`BrowserSocket::recv`] on the next step. The handle cannot be turned back into the socket: the
/// session keeps that half, which is what makes the handover bookkeeping (a frame is *handed* when
/// the frame loop takes it) impossible to bypass.
#[derive(Clone, Default)]
pub struct SocketHandle {
    inner: Arc<Mutex<Channel>>,
}

impl BrowserSocket {
    /// A socket that has not opened yet. Feed it with the callbacks below.
    pub fn new() -> BrowserSocket {
        BrowserSocket::default()
    }

    /// The callbacks' end of this socket, for the app's `web-sys` glue.
    pub fn handle(&self) -> SocketHandle {
        SocketHandle { inner: Arc::clone(&self.inner) }
    }

    fn with_channel<T>(&self, f: impl FnOnce(&mut Channel) -> T) -> T {
        // The lock is held only for a queue operation, and a poisoned lock means a callback
        // panicked mid-update: the socket then behaves as closed rather than panicking the frame.
        let mut channel = match self.inner.lock() {
            Ok(channel) => channel,
            Err(poisoned) => poisoned.into_inner(),
        };
        f(&mut channel)
    }

    /// The socket opened: frames may be sent.
    pub fn on_open(&mut self) {
        self.with_channel(|channel| {
            channel.open = true;
            channel.closed = false;
        });
    }

    /// One whole WebSocket message arrived (binary or a text frame's UTF-8 bytes).
    pub fn on_message(&mut self, bytes: &[u8]) {
        self.with_channel(|channel| accept_message(channel, bytes));
    }

    /// The socket closed or failed. Queued outgoing frames are dropped: they never crossed.
    pub fn on_close(&mut self) {
        self.with_channel(|channel| {
            channel.open = false;
            channel.closed = true;
            channel.outgoing.clear();
        });
    }

    /// Whether the socket can send.
    pub fn is_open(&self) -> bool {
        self.with_channel(|channel| channel.open && !channel.closed)
    }

    /// Whether the socket's close callback has fired.
    pub fn is_closed(&self) -> bool {
        self.with_channel(|channel| channel.closed)
    }

    /// Take the next frame to hand to `WebSocket::send`.
    pub fn poll_outgoing(&mut self) -> Option<Vec<u8>> {
        self.with_channel(|channel| channel.outgoing.pop_front())
    }

    /// How many frames are waiting for the JS side.
    pub fn pending_outgoing(&self) -> usize {
        self.with_channel(|channel| channel.outgoing.len())
    }

    /// How many messages the callbacks delivered and the frame loop has not read.
    pub fn pending_incoming(&self) -> usize {
        self.with_channel(|channel| channel.incoming.len())
    }
}

impl SocketHandle {
    /// The socket opened (the JS `onopen` callback).
    pub fn on_open(&self) {
        self.with_channel(|channel| {
            channel.open = true;
            channel.closed = false;
        });
    }

    /// One whole message arrived (the JS `onmessage` callback).
    pub fn on_message(&self, bytes: &[u8]) {
        self.with_channel(|channel| accept_message(channel, bytes));
    }

    /// The socket closed or failed (the JS `onclose`/`onerror` callback).
    pub fn on_close(&self) {
        self.with_channel(|channel| {
            channel.open = false;
            channel.closed = true;
            channel.outgoing.clear();
        });
    }

    /// Whether the socket can send.
    pub fn is_open(&self) -> bool {
        self.with_channel(|channel| channel.open && !channel.closed)
    }

    fn with_channel<T>(&self, f: impl FnOnce(&mut Channel) -> T) -> T {
        let mut channel = match self.inner.lock() {
            Ok(channel) => channel,
            Err(poisoned) => poisoned.into_inner(),
        };
        f(&mut channel)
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
        self.with_channel(|channel| channel.outgoing.push_back(bytes.to_vec()));
        Ok(())
    }

    fn recv(&mut self) -> Result<Vec<u8>, WireError> {
        self.with_channel(|channel| {
            if let Some(bytes) = channel.incoming.pop_front() {
                return Ok(bytes);
            }
            if channel.closed {
                return Err(WireError::Closed);
            }
            Err(WireError::WouldBlock)
        })
    }

    fn close(&mut self) {
        self.on_close();
    }
}

impl std::fmt::Debug for BrowserSocket {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BrowserSocket")
            .field("open", &self.is_open())
            .field("incoming", &self.pending_incoming())
            .field("outgoing", &self.pending_outgoing())
            .finish()
    }
}

impl std::fmt::Debug for SocketHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SocketHandle").field("open", &self.is_open()).finish()
    }
}

/// One request the frame loop asks the relay for.
///
/// The client assigns the correlation id, so the caller never builds a [`ClientMsg`] and cannot
/// accidentally reuse an id the relay still has in flight.
#[derive(Clone, Debug, PartialEq)]
pub enum Request {
    Join { role: Role, since: Option<u64> },
    Submit { base: u64, edit: WireEdit },
    Receive { since: u64 },
    PublishPresence { at: Option<Presence> },
    PresenceSince { since: u64 },
    Peers,
}

impl Request {
    fn message(self, id: u64) -> ClientMsg {
        match self {
            Request::Join { role, since } => ClientMsg::Join { id, role, since },
            Request::Submit { base, edit } => ClientMsg::Submit { id, base, edit },
            Request::Receive { since } => ClientMsg::Receive { id, since },
            Request::PublishPresence { at } => ClientMsg::PublishPresence { id, at },
            Request::PresenceSince { since } => ClientMsg::PresenceSince { id, since },
            Request::Peers => ClientMsg::Peers { id },
        }
    }
}

struct Pending {
    id: u64,
    /// The frame loop handed these bytes to the JS side; the browser may have flushed them.
    handed: bool,
}

/// The request/answer automaton over a [`BrowserSocket`].
///
/// One request is outstanding at a time, as on the blocking wire: answers cannot overtake
/// requests and a duplicate frame is a protocol error instead of a silent merge. [`Self::poll`]
/// returns `Ok(None)` while no answer has arrived, so the app's frame loop keeps drawing.
pub struct BrowserClient {
    socket: BrowserSocket,
    next_id: u64,
    pending: Option<Pending>,
    lost: Option<Refusal>,
    peers: Vec<Peer>,
}

impl BrowserClient {
    /// An automaton on a socket that is (or is about to be) open.
    pub fn new(socket: BrowserSocket) -> BrowserClient {
        BrowserClient { socket, next_id: 0, pending: None, lost: None, peers: Vec::new() }
    }

    /// The JS `onopen` callback.
    pub fn on_open(&mut self) {
        self.socket.on_open();
        self.lost = None;
    }

    /// The JS `onmessage` callback.
    pub fn on_message(&mut self, bytes: &[u8]) {
        self.socket.on_message(bytes);
    }

    /// The JS `onclose` callback.
    ///
    /// A request the frame loop had not handed over cannot have crossed; one it had may have.
    /// Either way the request is now refused rather than silently forgotten, and the caller
    /// decides between resending it and rejoining to see the relay's head.
    pub fn on_close(&mut self) {
        let was_open = self.socket.is_open();
        self.socket.on_close();
        if let Some(refusal) = self.take_lost(was_open) {
            self.lost = Some(refusal);
        }
    }

    /// Turn the request in flight (and an open socket) into the refusal the caller gets.
    fn take_lost(&mut self, was_open: bool) -> Option<Refusal> {
        if let Some(pending) = self.pending.take() {
            let detail = if pending.handed {
                format!("the socket closed after request {} was handed to the browser; it may be sequenced, rejoin and sync instead of resending", pending.id)
            } else {
                format!("the socket closed before request {} left the frame loop; resend it after reopening", pending.id)
            };
            Some(Refusal::new(RefusalCode::Offline, detail))
        } else if was_open {
            Some(Refusal::new(RefusalCode::Offline, "the socket closed with no request in flight"))
        } else {
            None
        }
    }

    /// Whether the socket can send right now.
    pub fn is_open(&self) -> bool {
        self.socket.is_open()
    }

    /// Whether a request is waiting for its answer.
    pub fn is_busy(&self) -> bool {
        self.pending.is_some()
    }

    /// The correlation id of the request in flight.
    pub fn pending_id(&self) -> Option<u64> {
        self.pending.as_ref().map(|pending| pending.id)
    }

    /// Frames waiting for `WebSocket::send`.
    pub fn pending_outgoing(&self) -> usize {
        self.socket.pending_outgoing()
    }

    /// Take the next frame for `WebSocket::send`, remembering that the browser now holds it.
    pub fn poll_outgoing(&mut self) -> Option<Vec<u8>> {
        let frame = self.socket.poll_outgoing();
        if let Some(pending) = self.pending.as_mut() {
            pending.handed |= frame.is_some();
        }
        frame
    }

    /// The peers the last join or peer answer carried.
    pub fn peers(&self) -> &[Peer] {
        &self.peers
    }

    /// Send one request. Refused while another is in flight: the wire correlates answers by id
    /// and does not multiplex.
    pub fn send(&mut self, request: Request) -> Result<u64, Refusal> {
        if self.pending.is_some() {
            return Err(Refusal::new(RefusalCode::BadRequest, "a request is already in flight; the browser wire is one request at a time"));
        }
        if self.lost.is_some() {
            return Err(Refusal::new(RefusalCode::Offline, "the socket is down; reopen it before sending"));
        }
        self.next_id = self.next_id.wrapping_add(1);
        let id = self.next_id;
        let bytes = wire::encode(&request.message(id)).map_err(wire_refusal)?;
        self.socket.send(&bytes).map_err(wire_refusal)?;
        self.pending = Some(Pending { id, handed: false });
        Ok(id)
    }

    /// Take the next answer, if one has arrived.
    ///
    /// * `Ok(None)` — nothing yet; the frame loop keeps drawing.
    /// * `Ok(Some(answer))` — the answer to the request in flight.
    /// * `Err(refusal)` — a refusal from the relay, a lost socket, or a frame that does not belong
    ///   to the request in flight. In every error case the request is no longer pending.
    pub fn poll(&mut self) -> Result<Option<ServerMsg>, Refusal> {
        if let Some(lost) = self.lost.take() {
            return Err(lost);
        }
        let bytes = match self.socket.recv() {
            Ok(bytes) => bytes,
            Err(WireError::WouldBlock) => return Ok(None),
            // A transport that closed without a callback (a shared socket sees the close in the
            // queue) must not leave the request in flight: report it exactly as `on_close` would.
            Err(WireError::Closed) => {
                self.socket.on_close();
                let refusal = self.take_lost(false).unwrap_or_else(|| Refusal::new(RefusalCode::Offline, "the socket closed with no request in flight"));
                return Err(refusal);
            }
            Err(error) => return Err(wire_refusal(error)),
        };
        let answer: ServerMsg = match wire::decode(&bytes) {
            Ok(answer) => answer,
            Err(error) => {
                self.pending = None;
                return Err(wire_refusal(error));
            }
        };
        let Some(pending) = self.pending.take() else {
            return Err(Refusal::new(RefusalCode::BadRequest, format!("answer {} arrived with no request in flight", answer.id())));
        };
        if answer.id() != pending.id {
            return Err(Refusal::new(RefusalCode::BadRequest, format!("answer {} does not belong to request {}", answer.id(), pending.id)));
        }
        if let ServerMsg::Peers { peers, .. } = &answer {
            self.peers = peers.clone();
        }
        if let ServerMsg::Joined { peers, .. } = &answer {
            self.peers = peers.clone();
        }
        match answer.refusal() {
            Some(refusal) => Err(refusal),
            None => Ok(Some(answer)),
        }
    }

    /// Install a socket the app has just opened and forget the lost-socket state.
    ///
    /// Refused while a request is still in flight: its answer could still arrive, and reusing the
    /// automaton would lose the correlation.
    pub fn reopen(&mut self, socket: BrowserSocket) -> Result<(), Refusal> {
        if self.pending.is_some() {
            return Err(Refusal::new(RefusalCode::BadRequest, "a request is still in flight; let it be refused before reopening"));
        }
        self.socket = socket;
        self.lost = None;
        Ok(())
    }
}

impl std::fmt::Debug for BrowserClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BrowserClient").field("open", &self.is_open()).field("pending", &self.pending_id()).field("peers", &self.peers.len()).finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::seam::Role;

    fn open() -> BrowserSocket {
        let mut socket = BrowserSocket::new();
        socket.on_open();
        socket
    }

    #[test]
    fn the_handle_feeds_the_socket_the_session_owns() {
        let mut socket = open();
        let handle = socket.handle();
        handle.on_message(b"answer");
        assert_eq!(socket.pending_incoming(), 1);
        assert_eq!(socket.recv().expect("the callback's message"), b"answer");
    }

    #[test]
    fn a_flood_of_frames_closes_the_socket() {
        let socket = open();
        let handle = socket.handle();
        for _ in 0..super::MAX_QUEUED_INCOMING {
            handle.on_message(b"{}");
        }
        assert!(socket.is_open(), "the queue is not full yet");
        handle.on_message(b"{}");
        assert!(socket.is_closed(), "a queue past the cap closes the socket");
    }

    #[test]
    fn a_close_before_handover_says_resend() {
        let mut client = BrowserClient::new(open());
        client.send(Request::Join { role: Role::Editor, since: Some(0) }).expect("the join queues");
        client.on_close();
        let refusal = client.poll().expect_err("the close is reported");
        assert_eq!(refusal.code, RefusalCode::Offline);
        assert!(refusal.detail.contains("before request"), "{}", refusal.detail);
        assert_eq!(client.pending_outgoing(), 0, "a cut socket drops the queued frames");
    }

    #[test]
    fn a_close_after_handover_says_it_may_have_crossed() {
        let mut client = BrowserClient::new(open());
        client.send(Request::Join { role: Role::Editor, since: Some(0) }).expect("the join queues");
        assert!(client.poll_outgoing().is_some());
        client.on_close();
        let refusal = client.poll().expect_err("the close is reported");
        assert_eq!(refusal.code, RefusalCode::Offline);
        assert!(refusal.detail.contains("may be sequenced"), "{}", refusal.detail);
    }

    #[test]
    fn a_second_request_waits_for_the_first() {
        let mut client = BrowserClient::new(open());
        client.send(Request::Join { role: Role::Editor, since: Some(0) }).expect("the join queues");
        let refusal = client.send(Request::Peers).expect_err("the wire is one request at a time");
        assert_eq!(refusal.code, RefusalCode::BadRequest);
        assert!(client.is_busy());
    }

    #[test]
    fn an_answer_with_no_request_is_a_protocol_error() {
        let mut client = BrowserClient::new(open());
        let bytes = crate::wire::encode(&ServerMsg::refused(9, Refusal::new(RefusalCode::BadRequest, "stray"))).expect("the answer encodes");
        client.on_message(&bytes);
        let refusal = client.poll().expect_err("a stray answer is refused");
        assert_eq!(refusal.code, RefusalCode::BadRequest);
        assert!(refusal.detail.contains("no request in flight"));
    }
}
