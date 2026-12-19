//! The frame-loop driver: [`crate::session::DocSession`]'s job without a blocking seam.
//!
//! [`crate::ws::browser::BrowserClient`] answers one request at a time. This module chains the
//! requests the replica needs — join, submit, receive, presence — and applies each authoritative
//! answer through [`crate::session::SessionCore`], the same document path the blocking
//! [`crate::session::DocSession`] uses. The browser's frame loop calls [`BrowserSession::step`]
//! until it returns [`None`]; no `step` blocks, and between steps the UI draws.
//!
//! The mechanism and the invariants are the blocking client's (ADR-0001):
//!
//! * A submission changes nothing locally; the document moves when the relay's delivery arrives.
//!   [`BrowserSession::submit`] sends the request and returns its id, and a later `step` reports
//!   [`BrowserEvent::Synced`] once the delivery has been applied.
//! * A viewer is refused before the request is encoded, and the relay refuses it again.
//! * Undo is a new operation: its step moves to the redo stack before the request leaves, and
//!   moves back if the relay refused it. After a close that may have flushed the request, the
//!   step is not silently restored — the caller must rejoin and sync, because the relay may have
//!   sequenced the undo (see [`crate::ws::browser`] on the two close cases).
//! * An incremental join is the only join this transport carries. A relay that answers with a
//!   document, or refuses with [`RefusalCode::Resync`](crate::seam::RefusalCode::Resync), cannot
//!   be served here: the app reopens the file and builds a fresh session. That refusal is the
//!   same boundary the wire states.
//!
//! The driver is not `Session`: a synchronous trait method has to answer with a document change
//! in hand, and there is no thread to wait on in wasm32. Instead every call that would block in
//! [`crate::session::DocSession`] sends a request (`submit`, `sync`, `publish_presence`, `undo`)
//! and returns the request id; the answer is delivered by [`BrowserSession::step`].

use photocraft_doc::{Document, LayerId};

use crate::delta::ChangeSet;
use crate::presence::PresenceEntry;
use crate::seam::{Edit, Intent, Peer, Presence, Refusal, RefusalCode, Role};
use crate::session::SessionCore;
use crate::undo::ActorHistory;
use crate::wire::{ServerMsg, WireEdit};
use crate::ws::browser::{BrowserClient, BrowserSocket, Request};
use crate::ws::wire_refusal;

/// What one [`BrowserSession::step`] changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BrowserEvent {
    /// The join's answer was applied; the replica now holds `replayed` operations after `since`.
    Joined { version: u64, replayed: usize },
    /// The relay sequenced the submission; the sync that applies it follows.
    Accepted { version: u64 },
    /// Deliveries were applied; `applied` counts the operations this replica had not seen.
    Synced { applied: usize, version: u64 },
    /// Presence changed; `changed` is 0 when the feed repeated what the board held.
    Presence { changed: usize },
}

#[derive(Clone, Copy)]
enum Flight {
    Idle,
    /// A join is in flight; `record` is set for a reconnect replay.
    Joining {
        record: bool,
    },
    /// A submission is in flight; `restore` says which stack to return the step to on refusal.
    Submitting {
        restore: Option<Intent>,
    },
    /// A receive is in flight, either after a submission or on its own.
    Syncing,
    /// A presence publish is in flight; the feed request follows its `Ok`.
    Publishing,
    /// A presence feed is in flight.
    ReadingPresence,
}

/// A joined replica driven by the browser's frame loop.
pub struct BrowserSession {
    /// The document as this replica now has it.
    pub doc: Document,
    core: SessionCore,
    client: BrowserClient,
    flight: Flight,
    /// The frame loop handed the request in flight to the JS side; a close may have crossed it.
    handed: bool,
    /// A join or a resync could not be served; the caller must rebuild from the file.
    needs_reload: bool,
}

impl BrowserSession {
    /// Join from a document the replica already holds, replaying the tail after `since`.
    ///
    /// The socket must be open (the JS `onopen` callback has fired). The join request is sent
    /// immediately; [`Self::step`] reports the answer. `doc` is the same file the relay opened,
    /// as of `since` — zero for a fresh room.
    pub fn join_from(
        doc: Document,
        peer: &str,
        actor: crate::undo::Actor,
        role: Role,
        undo_steps: usize,
        socket: BrowserSocket,
        since: u64,
    ) -> Result<BrowserSession, Refusal> {
        let client = BrowserClient::new(socket);
        let mut session = BrowserSession {
            doc,
            core: SessionCore::new(peer.to_owned(), actor, role, 0, since, undo_steps),
            client,
            flight: Flight::Joining { record: false },
            handed: false,
            needs_reload: false,
        };
        session.client.send(Request::Join { role, since: Some(since) })?;
        Ok(session)
    }

    /// What this peer is called in the session.
    pub fn peer(&self) -> &str {
        self.core.peer()
    }

    /// The actor whose undo log this replica keeps.
    pub fn actor(&self) -> crate::undo::Actor {
        self.core.actor()
    }

    /// The role the relay holds for this peer.
    pub fn role(&self) -> Role {
        self.core.role()
    }

    /// The replica number the relay granted this peer at join.
    pub fn replica(&self) -> u8 {
        self.core.replica()
    }

    /// The sequence number this replica has applied.
    pub fn version(&self) -> u64 {
        self.core.version()
    }

    /// Whether no request is waiting for an answer.
    pub fn is_idle(&self) -> bool {
        matches!(self.flight, Flight::Idle)
    }

    /// Whether the relay refused a join or a replay past the point it can serve, so the caller
    /// must reopen the file and build a fresh session.
    pub fn needs_reload(&self) -> bool {
        self.needs_reload
    }

    /// Who is in the document now, from the last join or peer answer.
    pub fn peers(&self) -> Vec<Peer> {
        self.client.peers().to_vec()
    }

    /// The latest presence entry per peer, ordered by peer id.
    pub fn presence(&self) -> Vec<PresenceEntry> {
        self.core.presence()
    }

    /// Whether this actor has a step to undo.
    pub fn can_undo(&self) -> bool {
        self.core.can_undo()
    }

    /// Whether this actor has a step to redo.
    pub fn can_redo(&self) -> bool {
        self.core.can_redo()
    }

    /// The undo log, for the panel's history and for tests.
    pub fn history(&self) -> Option<&ActorHistory> {
        self.core.history()
    }

    /// The next layer id of this replica's slice.
    pub fn next_layer_id(&mut self) -> Result<LayerId, Refusal> {
        self.core.next_layer_id()
    }

    /// Submit a delta the engine produced. Returns the request id, or `None` for an empty delta,
    /// which spends no sequence number.
    ///
    /// The document does not change here. Once the relay has sequenced the edit, `step` chains
    /// the receive and reports [`BrowserEvent::Synced`].
    pub fn submit(&mut self, label: &str, changes: ChangeSet) -> Result<Option<u64>, Refusal> {
        self.require_idle()?;
        if !self.role().may_edit() {
            return Err(Refusal::new(RefusalCode::ReadOnly, "a viewer reads and does not write"));
        }
        if changes.is_empty() {
            return Ok(None);
        }
        let edit = Edit::new(label, changes);
        let wire = WireEdit::from_edit(&edit).map_err(wire_refusal)?;
        let id = self.client.send(Request::Submit { base: self.version(), edit: wire })?;
        self.handed = false;
        self.flight = Flight::Submitting { restore: None };
        Ok(Some(id))
    }

    /// Undo this actor's last step as a new operation.
    ///
    /// The step is checked against the replica first (ADR-0010 §3). If the relay refuses and the
    /// request provably never left the frame loop, the step returns to the undo stack; a close
    /// after the frame was handed to the browser leaves the step moved, because the relay may
    /// have sequenced it. Rejoin and sync to settle that case.
    pub fn undo(&mut self) -> Result<Option<u64>, Refusal> {
        self.require_idle()?;
        if !self.role().may_edit() {
            return Err(Refusal::new(RefusalCode::ReadOnly, "a viewer reads and does not write"));
        }
        let changes = self.core.prepare_undo(&self.doc)?;
        self.send_intent(Edit::undo(changes), Intent::Undo)
    }

    /// Redo the step this actor last undid.
    pub fn redo(&mut self) -> Result<Option<u64>, Refusal> {
        self.require_idle()?;
        if !self.role().may_edit() {
            return Err(Refusal::new(RefusalCode::ReadOnly, "a viewer reads and does not write"));
        }
        let changes = self.core.prepare_redo(&self.doc)?;
        self.send_intent(Edit::redo(changes), Intent::Redo)
    }

    /// Ask for the operations sequenced after this replica's version.
    pub fn sync(&mut self) -> Result<u64, Refusal> {
        self.require_idle()?;
        self.request_receive()
    }

    /// Tell the session where this peer is working. Allowed to a viewer, never journalled.
    pub fn publish_presence(&mut self, at: Option<Presence>) -> Result<u64, Refusal> {
        self.require_idle()?;
        let id = self.client.send(Request::PublishPresence { at })?;
        self.handed = false;
        self.flight = Flight::Publishing;
        Ok(id)
    }

    /// Install a freshly opened socket and rejoin from the version this replica applied.
    ///
    /// Call after [`BrowserClient::on_close`](crate::ws::browser::BrowserClient::on_close) has
    /// surfaced the lost request through `step`. The join replays the tail, so an edit the relay
    /// sequenced before the cut is applied here.
    pub fn reopen(&mut self, socket: BrowserSocket) -> Result<u64, Refusal> {
        self.require_idle()?;
        if self.needs_reload {
            return Err(Refusal::new(RefusalCode::Resync, "this replica cannot be served its tail; rebuild it from the file"));
        }
        self.client.reopen(socket)?;
        let id = self.client.send(Request::Join { role: self.role(), since: Some(self.version()) })?;
        self.handed = false;
        self.flight = Flight::Joining { record: true };
        Ok(id)
    }

    /// Apply one answer, if one has arrived. `None` means the frame loop can draw.
    ///
    /// A refusal is returned once, with the request no longer pending. The caller decides what
    /// the refusal means: [`RefusalCode::Stale`] syncs and rebuilds a structural delta,
    /// [`RefusalCode::Offline`] reopens and rejoins, [`RefusalCode::Resync`] reopens the file.
    pub fn step(&mut self) -> Result<Option<BrowserEvent>, Refusal> {
        let answer = match self.client.poll() {
            Ok(Some(answer)) => answer,
            Ok(None) => return Ok(None),
            Err(refusal) => {
                self.abandon(&refusal);
                return Err(refusal);
            }
        };
        match answer {
            ServerMsg::Joined { version, replica, replay, .. } => {
                let Flight::Joining { record } = self.flight else {
                    let refusal = self.unexpected("join");
                    return Err(refusal);
                };
                let mut deliveries = Vec::with_capacity(replay.len());
                for delivery in replay {
                    deliveries.push(delivery.into_delivery().map_err(wire_refusal)?);
                }
                let replayed = deliveries.len();
                if let Err(refusal) = self.core.apply(&mut self.doc, &deliveries, record).and_then(|()| self.core.ensure_current(version)) {
                    self.needs_reload = true;
                    self.flight = Flight::Idle;
                    return Err(refusal);
                }
                self.core.set_replica(replica);
                self.flight = Flight::ReadingPresence;
                self.request_presence()?;
                Ok(Some(BrowserEvent::Joined { version, replayed }))
            }
            ServerMsg::Accepted { version, .. } => {
                if !matches!(self.flight, Flight::Submitting { .. }) {
                    return Err(self.unexpected("accepted"));
                }
                self.flight = Flight::Syncing;
                self.request_receive()?;
                Ok(Some(BrowserEvent::Accepted { version }))
            }
            ServerMsg::Deliveries { deliveries, .. } => {
                if !matches!(self.flight, Flight::Syncing) {
                    return Err(self.unexpected("deliveries"));
                }
                let mut seam = Vec::with_capacity(deliveries.len());
                for delivery in deliveries {
                    seam.push(delivery.into_delivery().map_err(wire_refusal)?);
                }
                let applied = seam.len();
                if let Err(refusal) = self.core.apply(&mut self.doc, &seam, true) {
                    self.needs_reload = true;
                    self.flight = Flight::Idle;
                    return Err(refusal);
                }
                self.flight = Flight::Idle;
                Ok(Some(BrowserEvent::Synced { applied, version: self.version() }))
            }
            ServerMsg::PresenceFeed { entries, .. } => {
                if !matches!(self.flight, Flight::ReadingPresence) {
                    return Err(self.unexpected("presence"));
                }
                let changed = self.core.merge_presence(entries);
                self.flight = Flight::Idle;
                Ok(Some(BrowserEvent::Presence { changed }))
            }
            ServerMsg::Ok { .. } => {
                if !matches!(self.flight, Flight::Publishing) {
                    return Err(self.unexpected("ok"));
                }
                // The publish moved the presence board; read the feed so this replica (and the
                // panel) sees the same latest-wins value the relay holds.
                self.flight = Flight::ReadingPresence;
                self.request_presence()?;
                Ok(None)
            }
            ServerMsg::Peers { .. } => {
                self.flight = Flight::Idle;
                Ok(None)
            }
            ServerMsg::Refused { code, detail, .. } => {
                let refusal = Refusal { code, detail };
                self.abandon(&refusal);
                Err(refusal)
            }
        }
    }

    /// The JS `onopen` callback.
    pub fn on_open(&mut self) {
        self.client.on_open();
    }

    /// The JS `onmessage` callback.
    pub fn on_message(&mut self, bytes: &[u8]) {
        self.client.on_message(bytes);
    }

    /// The JS `onclose` callback.
    pub fn on_close(&mut self) {
        self.client.on_close();
    }

    /// Take the next frame for `WebSocket::send`; the browser now holds it.
    pub fn poll_outgoing(&mut self) -> Option<Vec<u8>> {
        let frame = self.client.poll_outgoing();
        if frame.is_some() && self.client.is_busy() {
            self.handed = true;
        }
        frame
    }

    /// Frames waiting for `WebSocket::send`.
    pub fn pending_outgoing(&self) -> usize {
        self.client.pending_outgoing()
    }

    /// Whether the socket can send.
    pub fn is_open(&self) -> bool {
        self.client.is_open()
    }

    fn require_idle(&self) -> Result<(), Refusal> {
        if self.is_idle() {
            return Ok(());
        }
        Err(Refusal::new(RefusalCode::BadRequest, "a request is in flight; call step until it answers"))
    }

    fn send_intent(&mut self, edit: Edit, intent: Intent) -> Result<Option<u64>, Refusal> {
        let restore = Some(intent);
        let wire = WireEdit::from_edit(&edit).map_err(wire_refusal)?;
        let id = match self.client.send(Request::Submit { base: self.version(), edit: wire }) {
            Ok(id) => id,
            Err(refusal) => {
                self.restore_intent(intent);
                return Err(refusal);
            }
        };
        self.handed = false;
        self.flight = Flight::Submitting { restore };
        Ok(Some(id))
    }

    fn request_receive(&mut self) -> Result<u64, Refusal> {
        let id = self.client.send(Request::Receive { since: self.version() })?;
        self.handed = false;
        self.flight = Flight::Syncing;
        Ok(id)
    }

    fn request_presence(&mut self) -> Result<u64, Refusal> {
        let id = self.client.send(Request::PresenceSince { since: self.core.presence_seen() })?;
        self.handed = false;
        Ok(id)
    }

    fn restore_intent(&mut self, intent: Intent) {
        match intent {
            Intent::Undo => self.core.restore_undo(),
            Intent::Redo => self.core.restore_redo(),
            Intent::Edit => {}
        }
    }

    fn abandon(&mut self, refusal: &Refusal) {
        if let Flight::Submitting { restore: Some(intent) } = self.flight {
            // A close after the frame was handed to the browser may have sequenced the operation;
            // restoring the step then would let the next undo invert twice. Only a request that
            // provably stayed in the frame loop returns its step.
            if !(refusal.code == RefusalCode::Offline && self.handed) {
                self.restore_intent(intent);
            }
        }
        self.flight = Flight::Idle;
    }

    fn unexpected(&mut self, expected: &str) -> Refusal {
        self.flight = Flight::Idle;
        Refusal::new(RefusalCode::BadRequest, format!("expected {expected} from the relay"))
    }
}

impl std::fmt::Debug for BrowserSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BrowserSession")
            .field("peer", &self.peer())
            .field("role", &self.role())
            .field("version", &self.version())
            .field("layers", &self.doc.layers.len())
            .field("idle", &self.is_idle())
            .finish()
    }
}
