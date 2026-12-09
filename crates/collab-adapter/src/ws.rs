//! The socket half of the live session: a blocking wire, the seam over it, and the relay behind it.
//!
//! [`seam::Session`](crate::seam::Session) is synchronous: an implementation owns its queue and
//! answers from it. This module supplies the pieces a WebSocket client and server need around that
//! seam without changing the document half:
//!
//! * [`Wire`] is one frame in each direction. A native `TcpStream` blocks; an in-process
//!   [`Loopback`] blocks on a condition variable; the browser's callbacks fill a queue that its
//!   frame loop drains (see [`browser`]).
//! * [`WireSession`] implements the seam over a [`Wire`]: one request, one answer, correlated by
//!   id. It is the native client and the server's peer; the browser's frame loop uses the same
//!   [`wire`] messages through [`browser::BrowserClient`] and [`browser_session::BrowserSession`],
//!   one step at a time.
//! * [`RelayService`] is the server side of one connection: it owns a [`MockRelay`] handle for the
//!   authenticated peer and answers the wire messages, blocking in [`RelayService::serve`] or one
//!   frame at a time in [`RelayService::answer`]. A real deployment replaces the relay with its
//!   authoritative room; the wire does not change.
//! * [`native`] is the RFC 6455 client (`ws://`; the cabinet terminates TLS and passes the socket),
//!   [`browser`] is the callback-fed data plane for wasm32.
//!
//! The payload is [`wire::ClientMsg`]/[`wire::ServerMsg`]; tile pixels stay zstd frames, and a
//! structural delta or a join from a compacted document is refused with
//! [`WireError::Unsupported`] until the shared document codec lands. That refusal is the honest
//! boundary of this increment: a replica that cannot receive the whole change must not apply half
//! of it.

use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex};

use crate::relay::{MockClient, MockRelay};
use crate::seam::{Accepted, Delivery, Edit, Join, Peer, Presence, Refusal, RefusalCode, Role, Session};
use crate::wire::{self, ClientMsg, ServerMsg, WireDelivery, WireEdit, WireError};

#[cfg(not(target_arch = "wasm32"))]
pub mod bridge;
pub mod browser;
pub mod browser_session;
#[cfg(not(target_arch = "wasm32"))]
pub mod host;
#[cfg(not(target_arch = "wasm32"))]
pub mod native;
#[cfg(target_arch = "wasm32")]
pub mod web;

/// One frame in each direction of a socket.
///
/// `send` and `recv` block until the frame is written or one arrives. A cut or closed link
/// returns an error instead of pretending the request crossed; [`WireSession`] turns that into
/// [`RefusalCode::Offline`].
pub trait Wire: Send {
    fn send(&mut self, bytes: &[u8]) -> Result<(), WireError>;
    fn recv(&mut self) -> Result<Vec<u8>, WireError>;
    fn close(&mut self);
}

/// The seam over a blocking [`Wire`].
///
/// One request is outstanding at a time, so the answers cannot overtake the requests and a
/// duplicate frame is a protocol error rather than a silent merge. The native client and the
/// conformance cases use this type; the browser's frame loop drives the same messages directly.
pub struct WireSession {
    wire: Box<dyn Wire>,
    next_id: u64,
    peers: Vec<Peer>,
}

impl WireSession {
    /// Put a session on an open wire.
    pub fn new(wire: Box<dyn Wire>) -> WireSession {
        WireSession { wire, next_id: 0, peers: Vec::new() }
    }

    /// Give the wire back (the driver may reopen it on another socket).
    pub fn into_inner(self) -> Box<dyn Wire> {
        self.wire
    }

    /// Ask for the peer list now instead of waiting for the next join.
    pub fn refresh_peers(&mut self) -> Result<Vec<Peer>, Refusal> {
        let id = self.next_id();
        match self.request(ClientMsg::Peers { id })? {
            ServerMsg::Peers { peers, .. } => {
                self.peers = peers.clone();
                Ok(peers)
            }
            other => Err(unexpected(other, "peers")),
        }
    }

    fn next_id(&mut self) -> u64 {
        self.next_id = self.next_id.wrapping_add(1);
        self.next_id
    }

    fn request(&mut self, msg: ClientMsg) -> Result<ServerMsg, Refusal> {
        let id = msg.id();
        let bytes = wire::encode(&msg).map_err(wire_refusal)?;
        self.wire.send(&bytes).map_err(wire_refusal)?;
        let answer: ServerMsg = wire::decode(&self.wire.recv().map_err(wire_refusal)?).map_err(wire_refusal)?;
        if answer.id() != id {
            return Err(Refusal::new(RefusalCode::BadRequest, format!("answer {} does not belong to request {id}", answer.id())));
        }
        if let Some(refusal) = answer.refusal() {
            return Err(refusal);
        }
        Ok(answer)
    }
}

impl Session for WireSession {
    fn join(&mut self, role: Role, since: Option<u64>) -> Result<Join, Refusal> {
        let id = self.next_id();
        match self.request(ClientMsg::Join { id, role, since })? {
            ServerMsg::Joined { version, replica, replay, peers, .. } => {
                let mut deliveries = Vec::with_capacity(replay.len());
                for delivery in replay {
                    deliveries.push(delivery.into_delivery().map_err(wire_refusal)?);
                }
                self.peers = peers.clone();
                Ok(Join { version, replica, document: None, replay: deliveries, peers })
            }
            other => Err(unexpected(other, "join")),
        }
    }

    fn submit(&mut self, edit: Edit, base: u64) -> Result<Accepted, Refusal> {
        let id = self.next_id();
        let edit = WireEdit::from_edit(&edit).map_err(wire_refusal)?;
        match self.request(ClientMsg::Submit { id, base, edit })? {
            ServerMsg::Accepted { version, .. } => Ok(Accepted { version }),
            other => Err(unexpected(other, "accepted")),
        }
    }

    fn receive(&mut self, since: u64) -> Result<Vec<Delivery>, Refusal> {
        let id = self.next_id();
        match self.request(ClientMsg::Receive { id, since })? {
            ServerMsg::Deliveries { deliveries, .. } => {
                let mut out = Vec::with_capacity(deliveries.len());
                for delivery in deliveries {
                    out.push(delivery.into_delivery().map_err(wire_refusal)?);
                }
                Ok(out)
            }
            other => Err(unexpected(other, "deliveries")),
        }
    }

    fn publish_presence(&mut self, at: Option<Presence>) -> Result<(), Refusal> {
        let id = self.next_id();
        match self.request(ClientMsg::PublishPresence { id, at })? {
            ServerMsg::Ok { .. } => Ok(()),
            other => Err(unexpected(other, "ok")),
        }
    }

    fn presence_since(&mut self, since: u64) -> Result<Vec<crate::presence::PresenceEntry>, Refusal> {
        let id = self.next_id();
        match self.request(ClientMsg::PresenceSince { id, since })? {
            ServerMsg::PresenceFeed { entries, .. } => Ok(entries),
            other => Err(unexpected(other, "presence")),
        }
    }

    fn peers(&self) -> Vec<Peer> {
        // The seam's `peers` takes `&self`: answer from the last answer that carried the list.
        // `refresh_peers` updates it; a presence entry still names a role, so the panel can work
        // without this list.
        self.peers.clone()
    }
}

impl std::fmt::Debug for WireSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WireSession").field("next_id", &self.next_id).field("peers", &self.peers.len()).finish()
    }
}

fn unexpected(answer: ServerMsg, expected: &str) -> Refusal {
    Refusal::new(RefusalCode::BadRequest, format!("expected {expected} from the relay, got {answer:?}"))
}

/// Map a wire failure to the seam's vocabulary.
pub fn wire_refusal(error: WireError) -> Refusal {
    let code = match &error {
        WireError::Unsupported(_) => RefusalCode::Unsupported,
        WireError::Io(_) | WireError::Closed | WireError::WouldBlock => RefusalCode::Offline,
        WireError::TooLarge { .. } => RefusalCode::Unsupported,
        WireError::Json(_) | WireError::Base64 | WireError::Frame(_) | WireError::Protocol(_) => RefusalCode::BadRequest,
    };
    Refusal::new(code, error.to_string())
}

/// An in-process, blocking pair of wires.
///
/// The conformance cases put a [`RelayService`] on one end and a [`WireSession`] on the other, so
/// the bytes, the correlation ids and the reconnect path are the same a socket uses.
pub struct Loopback {
    outgoing: Arc<Mailbox>,
    incoming: Arc<Mailbox>,
}

#[derive(Default)]
struct Channel {
    queue: VecDeque<Vec<u8>>,
    closed: bool,
}

#[derive(Default)]
struct Mailbox {
    channel: Mutex<Channel>,
    ready: Condvar,
}

impl Loopback {
    /// Two ends of one connection.
    pub fn pair() -> (Loopback, Loopback) {
        let a = Arc::new(Mailbox::default());
        let b = Arc::new(Mailbox::default());
        (Loopback { outgoing: Arc::clone(&a), incoming: Arc::clone(&b) }, Loopback { outgoing: b, incoming: a })
    }

    fn send_to(mailbox: &Mailbox, bytes: &[u8]) -> Result<(), WireError> {
        let mut channel = mailbox.channel.lock().map_err(|_| WireError::Io("the loopback was poisoned".to_owned()))?;
        if channel.closed {
            return Err(WireError::Closed);
        }
        channel.queue.push_back(bytes.to_vec());
        mailbox.ready.notify_one();
        Ok(())
    }

    fn recv_from(mailbox: &Mailbox) -> Result<Vec<u8>, WireError> {
        let mut channel = mailbox.channel.lock().map_err(|_| WireError::Io("the loopback was poisoned".to_owned()))?;
        loop {
            if let Some(bytes) = channel.queue.pop_front() {
                return Ok(bytes);
            }
            if channel.closed {
                return Err(WireError::Closed);
            }
            channel = mailbox.ready.wait(channel).map_err(|_| WireError::Io("the loopback was poisoned".to_owned()))?;
        }
    }
}

impl Wire for Loopback {
    fn send(&mut self, bytes: &[u8]) -> Result<(), WireError> {
        Self::send_to(&self.outgoing, bytes)
    }

    fn recv(&mut self) -> Result<Vec<u8>, WireError> {
        Self::recv_from(&self.incoming)
    }

    fn close(&mut self) {
        if let Ok(mut channel) = self.outgoing.channel.lock() {
            channel.closed = true;
            self.outgoing.ready.notify_all();
        }
    }
}

impl Drop for Loopback {
    fn drop(&mut self) {
        self.close();
    }
}

impl std::fmt::Debug for Loopback {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Loopback").finish()
    }
}

/// The server side of one authenticated connection.
///
/// The relay is the authoritative room (a [`MockRelay`] in the conformance cases, a real room in
/// a deployment); the peer is known from authentication before the first frame. [`Self::answer`]
/// is the non-blocking half a browser frame loop or a worker drives; [`Self::serve`] loops it
/// over a blocking wire.
pub struct RelayService {
    peer: String,
    client: MockClient,
    closed: bool,
}

impl RelayService {
    /// Serve `peer` against `relay`.
    pub fn new(relay: MockRelay, peer: impl Into<String>) -> RelayService {
        let peer = peer.into();
        let client = relay.connect(&peer);
        RelayService { peer, client, closed: false }
    }

    /// Answer one client frame; `None` means the connection is finished.
    ///
    /// A malformed frame is answered with a refusal that carries id 0 and closes the connection:
    /// the relay cannot trust a peer that does not speak the envelope, and the client sees the
    /// close instead of a silent drop.
    pub fn answer(&mut self, bytes: &[u8]) -> Option<Vec<u8>> {
        if self.closed {
            return None;
        }
        let msg: ClientMsg = match wire::decode(bytes) {
            Ok(msg) => msg,
            Err(error) => {
                self.closed = true;
                return wire::encode(&ServerMsg::refused(0, wire_refusal(error))).ok();
            }
        };
        let id = msg.id();
        let answer = match handle(&mut self.client, msg) {
            Ok(answer) => answer,
            Err(refusal) => ServerMsg::refused(id, refusal),
        };
        match wire::encode(&answer) {
            Ok(bytes) => Some(bytes),
            Err(_) => {
                self.closed = true;
                None
            }
        }
    }

    /// Who this service speaks for.
    pub fn peer(&self) -> &str {
        &self.peer
    }

    /// Answer one connection until it closes.
    pub fn serve(mut self, mut wire: Box<dyn Wire>) {
        while let Ok(bytes) = wire.recv() {
            let Some(answer) = self.answer(&bytes) else { break };
            if wire.send(&answer).is_err() || self.closed {
                // `answer` closes the connection for a frame the host cannot parse: the refusal
                // is the last frame, as documented there.
                break;
            }
        }
        wire.close();
    }

    /// Run [`RelayService::serve`] on a native thread and return its handle.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn spawn(self, wire: Box<dyn Wire>) -> std::thread::JoinHandle<()> {
        std::thread::spawn(move || self.serve(wire))
    }
}

fn handle(client: &mut MockClient, msg: ClientMsg) -> Result<ServerMsg, Refusal> {
    match msg {
        ClientMsg::Join { id, role, since } => {
            let Some(_version) = since else {
                return Err(wire_refusal(wire::document_on_wire()));
            };
            let join = client.join(role, since)?;
            wire::joined(id, join).map_err(wire_refusal)
        }
        ClientMsg::Submit { id, base, edit } => {
            let edit = edit.into_edit().map_err(wire_refusal)?;
            let accepted = client.submit(edit, base)?;
            Ok(wire::accepted(id, accepted))
        }
        ClientMsg::Receive { id, since } => {
            let deliveries = client.receive(since)?;
            let mut wire_deliveries = Vec::with_capacity(deliveries.len());
            for delivery in &deliveries {
                wire_deliveries.push(WireDelivery::from_delivery(delivery).map_err(wire_refusal)?);
            }
            Ok(ServerMsg::Deliveries { id, deliveries: wire_deliveries })
        }
        ClientMsg::PublishPresence { id, at } => {
            client.publish_presence(at)?;
            Ok(ServerMsg::Ok { id })
        }
        ClientMsg::PresenceSince { id, since } => {
            let entries = client.presence_since(since)?;
            Ok(ServerMsg::PresenceFeed { id, entries })
        }
        ClientMsg::Peers { id } => Ok(ServerMsg::Peers { id, peers: client.peers() }),
    }
}
