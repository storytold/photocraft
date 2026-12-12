//! The adapter's client half: one replica, one session seam, one sequence.
//!
//! A [`DocSession`] owns a replica of the document. It joins a session, applies what the relay
//! sequenced in the relay's order, submits the deltas the engine produced, and keeps the per-actor
//! undo log. The relay's copy and this one converge because both apply the same operations in the
//! same order through [`crate::delta::apply`] — and because a tile patch names the pixels it
//! changed, so two strokes inside one tile merge instead of replacing each other.
//!
//! The mechanism is B (ADR-0001): this replica does **not** apply its own edit before the relay
//! has sequenced it. A submission is a request; the document changes when the delivery comes back.
//! That is what keeps the undo log honest — the before/after pair it records is the relay's, not
//! a guess — and it is why a canvas preview, if the UI wants one, is not the document.
//!
//! Two rules the seam states, made concrete here:
//!
//! - **A viewer is refused before the submission leaves the process** and the relay refuses it
//!   again. The adapter is not the only gate (RFC-0020, roles).
//! - **A reconnect replays the journal, it does not rebuild from nothing.** The peer asks for the
//!   operations after the version it applied; a relay that cannot serve that point answers
//!   [`RefusalCode::Resync`], and only then does the replica rebuild from the join document and
//!   replay the whole journal. The undo stacks survive both paths: they describe this actor's
//!   steps, and their pixel checks still hold after a replay of the same operations.
//!
//! ## One replica, two drivers
//!
//! [`SessionCore`] is the transport-free half: the document, the version, the replica's layer-id
//! slice, the undo log and the presence board. [`DocSession`] puts the synchronous seam on it
//! (`WireSession`, [`crate::relay::MockRelay`], a blocking socket). The browser cannot block, so
//! [`crate::ws::browser_session::BrowserSession`] puts a frame-loop driver on the same core —
//! same [`crate::delta::apply`], same undo recording, same role gate. The document half is
//! written once; the two drivers differ only in how a request and its answer cross the process
//! boundary.

use photocraft_doc::{Document, LayerId};

use crate::delta::{ApplyError, ChangeSet, apply};
use crate::ids::{LayerIdIssuer, is_server_id};
use crate::presence::{PresenceBoard, PresenceEntry};
use crate::seam::{Delivery, Edit, Intent, Join, Peer, Presence, Refusal, RefusalCode, Role, Session};
use crate::undo::{Actor, ActorHistory, UndoLog, UndoRefusal};

/// The replica without its transport: what a join grants, what a delivery changes.
///
/// [`DocSession`] and [`crate::ws::browser_session::BrowserSession`] both own one of these and a
/// driver of their own. The core never calls the transport; every request is made by the driver
/// and every answer is handed back to the core through [`SessionCore::apply`] or the accessors.
pub(crate) struct SessionCore {
    peer: String,
    actor: Actor,
    role: Role,
    replica: u8,
    issuer: LayerIdIssuer,
    version: u64,
    undo: UndoLog,
    presence: PresenceBoard,
    presence_seen: u64,
}

impl SessionCore {
    pub(crate) fn new(peer: String, actor: Actor, role: Role, replica: u8, version: u64, undo_steps: usize) -> SessionCore {
        SessionCore {
            peer,
            actor,
            role,
            replica,
            issuer: LayerIdIssuer::for_replica(replica),
            version,
            undo: UndoLog::new(undo_steps),
            presence: PresenceBoard::new(),
            presence_seen: 0,
        }
    }

    pub(crate) fn peer(&self) -> &str {
        &self.peer
    }

    pub(crate) fn actor(&self) -> Actor {
        self.actor
    }

    pub(crate) fn role(&self) -> Role {
        self.role
    }

    pub(crate) fn replica(&self) -> u8 {
        self.replica
    }

    pub(crate) fn version(&self) -> u64 {
        self.version
    }

    pub(crate) fn presence_seen(&self) -> u64 {
        self.presence_seen
    }

    pub(crate) fn next_layer_id(&mut self) -> Result<LayerId, Refusal> {
        self.issuer.allocate().ok_or_else(|| Refusal::new(RefusalCode::NoReplica, format!("replica {} has minted every layer id of its slice", self.replica)))
    }

    /// Apply the operations after the replica's version, in the relay's order.
    ///
    /// A gap is a [`RefusalCode::Resync`]: the journal skipped a version this replica never saw,
    /// and applying later operations over missing ones would diverge.
    pub(crate) fn apply(&mut self, doc: &mut Document, deliveries: &[Delivery], record: bool) -> Result<(), Refusal> {
        for delivery in deliveries {
            if delivery.version <= self.version {
                continue;
            }
            if delivery.version != self.version.saturating_add(1) {
                return Err(Refusal::new(
                    RefusalCode::Resync,
                    format!("the journal skipped version {} (this replica applied {})", delivery.version, self.version),
                ));
            }
            let before = doc.clone();
            apply(doc, &delivery.edit.changes)
                .map_err(|error| Refusal::new(RefusalCode::Resync, format!("version {} does not apply here: {error}", delivery.version)))?;
            self.version = delivery.version;
            for delta in &delivery.edit.changes.structure {
                let id = delta.layer();
                if is_server_id(id) {
                    self.issuer.note(id);
                }
            }
            // A journal replay of an old step must not record it twice; a delivery of this actor's
            // own edit is recorded so it can be undone; an undo or a redo already moved its step.
            if record && delivery.author == self.peer && delivery.edit.intent == Intent::Edit {
                self.undo.record(self.actor, delivery.version, &before, &delivery.edit.changes, doc).map_err(|error| {
                    Refusal::new(RefusalCode::Resync, format!("version {} applied but its undo step is unreadable: {error}", delivery.version))
                })?;
            }
        }
        Ok(())
    }

    /// Refuse a join whose replay leaves the replica behind the relay's head.
    pub(crate) fn ensure_current(&self, version: u64) -> Result<(), Refusal> {
        if version == self.version {
            return Ok(());
        }
        Err(Refusal::new(RefusalCode::Resync, format!("the relay is at version {version} and this replica applied {}", self.version)))
    }

    /// Adopt the identity and version a join granted; the caller then replays the tail.
    pub(crate) fn adopt(&mut self, replica: u8, version: u64) {
        self.version = version;
        self.set_replica(replica);
    }

    /// Adopt the replica number a join granted, keeping the version the replay reached.
    pub(crate) fn set_replica(&mut self, replica: u8) {
        self.replica = replica;
        self.issuer = LayerIdIssuer::for_replica(replica);
    }

    /// Rebuild from the relay's document after a resync. The undo stacks stay with the actor.
    pub(crate) fn rebuild(&mut self, doc: &mut Document, join: &Join) -> Result<(), Refusal> {
        let fresh = join.document.clone().ok_or_else(|| Refusal::new(RefusalCode::Resync, "the relay resynced without a document"))?;
        *doc = fresh;
        self.adopt(join.replica, join.version);
        self.apply(doc, &join.replay, false)?;
        self.ensure_current(join.version)
    }

    pub(crate) fn prepare_undo(&mut self, doc: &Document) -> Result<ChangeSet, Refusal> {
        self.undo.prepare_undo(self.actor, doc).map_err(refuse_undo)
    }

    pub(crate) fn prepare_redo(&mut self, doc: &Document) -> Result<ChangeSet, Refusal> {
        self.undo.prepare_redo(self.actor, doc).map_err(refuse_undo)
    }

    pub(crate) fn restore_undo(&mut self) {
        self.undo.restore_undo(self.actor);
    }

    pub(crate) fn restore_redo(&mut self) {
        self.undo.restore_redo(self.actor);
    }

    pub(crate) fn can_undo(&self) -> bool {
        self.undo.history(self.actor).is_some_and(|history| history.can_undo())
    }

    pub(crate) fn can_redo(&self) -> bool {
        self.undo.history(self.actor).is_some_and(|history| history.can_redo())
    }

    pub(crate) fn history(&self) -> Option<&ActorHistory> {
        self.undo.history(self.actor)
    }

    /// Merge presence entries and advance the clock this replica has read up to.
    pub(crate) fn merge_presence(&mut self, entries: impl IntoIterator<Item = PresenceEntry>) -> usize {
        let changed = self.presence.merge(entries);
        self.presence_seen = self.presence.clock();
        changed
    }

    pub(crate) fn presence(&self) -> Vec<PresenceEntry> {
        self.presence.handoff()
    }
}

/// A joined replica of the document, driven by a blocking [`Session`].
pub struct DocSession {
    /// The document as this replica now has it.
    pub doc: Document,
    core: SessionCore,
    transport: Box<dyn Session>,
}

impl DocSession {
    /// Join the session on `transport`.
    ///
    /// The relay's document is the replica's starting point (join from the document ships the
    /// snapshot, RFC-0020), and the replica number comes from the relay; every layer id this
    /// replica mints is drawn from that space. Nothing is applied optimistically: the document
    /// holds the relay's sequence.
    pub fn attach(peer: &str, actor: Actor, role: Role, undo_steps: usize, mut transport: Box<dyn Session>) -> Result<DocSession, Refusal> {
        let join = transport.join(role, None)?;
        let doc = join.document.clone().ok_or_else(|| Refusal::new(RefusalCode::Resync, "the relay joined without a document"))?;
        let mut session = DocSession { doc, core: SessionCore::new(peer.to_owned(), actor, role, join.replica, join.version, undo_steps), transport };
        // A fresh join replays history this actor did not make, so nothing here is undoable.
        session.core.apply(&mut session.doc, &join.replay, false)?;
        session.core.ensure_current(join.version)?;
        session.presence_updates()?;
        Ok(session)
    }

    /// Join from a document the replica already holds, replaying only the tail after `since`.
    ///
    /// This is the WebSocket client's path: both browsers open the same file, the relay assigned
    /// that file version `since` (zero for a fresh room), and the join carries no document — only
    /// the operations after the version and the peers. A relay that answers with a document or
    /// with [`RefusalCode::Resync`] is refused: this transport has no document codec yet, and
    /// silently rebuilding from a partial tail would lose pixels.
    ///
    /// `doc` must be the relay's document as of `since`. A replicated document that has diverged
    /// from that point cannot be detected here; the cabinet server opens the same `.pcraft` both
    /// sides load, which is the contract this constructor states.
    pub fn join_from(
        doc: Document,
        peer: &str,
        actor: Actor,
        role: Role,
        undo_steps: usize,
        mut transport: Box<dyn Session>,
        since: u64,
    ) -> Result<DocSession, Refusal> {
        let join = transport.join(role, Some(since))?;
        if join.document.is_some() {
            return Err(Refusal::new(RefusalCode::Resync, "the relay answered an incremental join with a document; this transport carries no document codec"));
        }
        let mut session = DocSession { doc, core: SessionCore::new(peer.to_owned(), actor, role, join.replica, since, undo_steps), transport };
        session.core.apply(&mut session.doc, &join.replay, false)?;
        session.core.ensure_current(join.version)?;
        session.presence_updates()?;
        Ok(session)
    }

    /// What this peer is called in the session.
    pub fn peer(&self) -> &str {
        self.core.peer()
    }

    /// The actor whose undo log this replica keeps (the `sub` from the token, ADR-0008 §7).
    pub fn actor(&self) -> Actor {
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

    /// The next layer id of this replica's slice, for a layer the person is about to create.
    ///
    /// Fails only when this replica has minted every id of its slice; the caller then has no
    /// identity left to create a layer with and is told so instead of sharing one.
    pub fn next_layer_id(&mut self) -> Result<LayerId, Refusal> {
        self.core.next_layer_id()
    }

    /// Submit a delta the engine produced, built on the version this replica has applied.
    ///
    /// On `Ok` the edit is sequenced and applied here too, because [`Self::submit`] syncs before
    /// it returns. An empty delta is not submitted and returns the current version: an operation
    /// that changed nothing (a cache rebuild, a selection) must not spend a sequence number.
    ///
    /// A [`RefusalCode::Stale`] refusal means nothing was sequenced. The caller syncs and rebuilds
    /// the delta against the document as it now reads — a structural or order delta built on a
    /// moved document addresses layers that may have changed — then resubmits the rebuilt delta.
    ///
    /// A [`RefusalCode::Resync`] refusal is the other case: the relay answered `Ok` and only the
    /// sync that follows failed. The edit *is* sequenced, this replica is behind, and the caller
    /// brings it up to date by syncing or reconnecting. Submitting the same delta again would be
    /// a second, non-idempotent edit, so a `Resync` is never retried as a submission.
    pub fn submit(&mut self, label: &str, changes: ChangeSet) -> Result<u64, Refusal> {
        if !self.role().may_edit() {
            return Err(Refusal::new(RefusalCode::ReadOnly, "a viewer reads and does not write"));
        }
        if changes.is_empty() {
            return Ok(self.version());
        }
        self.transport.submit(Edit::new(label, changes), self.version())?;
        if let Err(refusal) = self.sync() {
            return Err(Refusal::new(
                RefusalCode::Resync,
                format!("the edit was sequenced but this replica could not apply it ({refusal}); sync or reconnect, do not resubmit"),
            ));
        }
        Ok(self.version())
    }

    /// Undo this actor's last step: build its inverse and submit it as a new operation.
    ///
    /// The step is verified against the replica before anything is submitted: a pixel another
    /// actor changed, a field somebody else set or a structure that moved refuses the undo with
    /// [`RefusalCode::Conflict`] and leaves the document untouched (ADR-0010 §3). If the relay
    /// refuses the submission, the step returns to the undo stack.
    pub fn undo(&mut self) -> Result<u64, Refusal> {
        if !self.role().may_edit() {
            return Err(Refusal::new(RefusalCode::ReadOnly, "a viewer reads and does not write"));
        }
        let changes = self.core.prepare_undo(&self.doc)?;
        self.send_intent(Edit::undo(changes))
    }

    /// Redo the step this actor last undid.
    pub fn redo(&mut self) -> Result<u64, Refusal> {
        if !self.role().may_edit() {
            return Err(Refusal::new(RefusalCode::ReadOnly, "a viewer reads and does not write"));
        }
        let changes = self.core.prepare_redo(&self.doc)?;
        self.send_intent(Edit::redo(changes))
    }

    /// Whether this actor has a step to undo, as far as this replica knows.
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

    /// Apply every operation the relay sequenced after this replica's version.
    pub fn sync(&mut self) -> Result<usize, Refusal> {
        let deliveries = self.transport.receive(self.version())?;
        let count = deliveries.len();
        self.core.apply(&mut self.doc, &deliveries, true)?;
        Ok(count)
    }

    /// Rejoin through a new transport, replaying only what this replica missed.
    pub fn reconnect(&mut self, mut transport: Box<dyn Session>) -> Result<(), Refusal> {
        match transport.join(self.role(), Some(self.version())) {
            Ok(join) => {
                self.core.apply(&mut self.doc, &join.replay, true)?;
                self.core.ensure_current(join.version)?;
                self.transport = transport;
                self.presence_updates()?;
                Ok(())
            }
            Err(refusal) if refusal.code == RefusalCode::Resync => {
                // The journal cannot serve the point this replica applied: start again from the
                // relay's document. The undo stacks stay with the actor — their pixel checks are
                // made against whatever the document now holds, so a step somebody else moved
                // past is refused rather than reverted.
                let join = transport.join(self.role(), None)?;
                self.core.rebuild(&mut self.doc, &join)?;
                self.transport = transport;
                self.presence_updates()?;
                Ok(())
            }
            Err(refusal) => Err(refusal),
        }
    }

    /// Who is in the document now, this replica included.
    pub fn peers(&self) -> Vec<Peer> {
        self.transport.peers()
    }

    /// Tell the session where this peer is working. Allowed to a viewer, never journalled.
    pub fn publish_presence(&mut self, at: Option<Presence>) -> Result<(), Refusal> {
        self.transport.publish_presence(at)?;
        self.presence_updates()?;
        Ok(())
    }

    /// Merge the presence entries the relay fanned out since this replica last read them.
    ///
    /// Returns how many entries were added or replaced; `0` means the panel needs no redraw. A
    /// clock the relay can no longer serve from its history brings the current handoff instead,
    /// so this is also the catch-up after a reconnect or a rebuild.
    pub fn presence_updates(&mut self) -> Result<usize, Refusal> {
        let entries = self.transport.presence_since(self.core.presence_seen())?;
        Ok(self.core.merge_presence(entries))
    }

    /// The latest presence entry per peer, ordered by peer id.
    pub fn presence(&self) -> Vec<PresenceEntry> {
        self.core.presence()
    }

    fn send_intent(&mut self, edit: Edit) -> Result<u64, Refusal> {
        let undo = match edit.intent {
            Intent::Undo => true,
            Intent::Redo => false,
            Intent::Edit => return Err(Refusal::new(RefusalCode::BadRequest, "send_intent carries an undo or a redo")),
        };
        if let Err(refusal) = self.transport.submit(edit, self.version()) {
            if undo {
                self.core.restore_undo();
            } else {
                self.core.restore_redo();
            }
            return Err(refusal);
        }
        // The operation is sequenced. A sync failure is a Resync, never a retry: the step has
        // already moved between the stacks, and a replay of the delivery settles the document.
        if let Err(refusal) = self.sync() {
            return Err(Refusal::new(
                RefusalCode::Resync,
                format!("the operation was sequenced but this replica could not apply it ({refusal}); sync or reconnect, do not resubmit"),
            ));
        }
        Ok(self.version())
    }
}

impl std::fmt::Debug for DocSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DocSession")
            .field("peer", &self.peer())
            .field("role", &self.role())
            .field("version", &self.version())
            .field("layers", &self.doc.layers.len())
            .field("can_undo", &self.can_undo())
            .finish()
    }
}

/// The panel's answer for an undo the replica refused.
pub(crate) fn refuse_undo(refusal: UndoRefusal) -> Refusal {
    let code = match &refusal {
        UndoRefusal::Empty => RefusalCode::BadRequest,
        UndoRefusal::Conflict { .. } | UndoRefusal::PropertyConflict { .. } | UndoRefusal::OrderConflict { .. } => RefusalCode::Conflict,
        UndoRefusal::Unreadable(_) => RefusalCode::Resync,
        UndoRefusal::Apply(ApplyError::NoLayer(_) | ApplyError::NoPart(_)) => RefusalCode::Gone,
        UndoRefusal::Apply(ApplyError::Storage { .. } | ApplyError::Allocation { .. }) => RefusalCode::Resync,
        UndoRefusal::Apply(_) => RefusalCode::Conflict,
    };
    Refusal::new(code, refusal.to_string())
}
