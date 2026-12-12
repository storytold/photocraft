//! An in-process relay: the backend the conformance cases run against.
//!
//! This is a test double for the contract, not a server. It keeps a room the way RFC-0020's hard
//! constraints describe it: one authoritative document, a sequence number that outlives a peer's
//! socket, the journal a reconnecting peer replays, an authoritative role per peer and presence
//! that is latest-wins per peer and never journalled. Because it holds the document, it applies
//! every submission before sequencing it — the mechanism is B (ADR-0001), so the replica that
//! receives a [`Delivery`] receives the operation the relay already accepted over its own state.
//!
//! The relay also owns the commit callback. It serialises nothing itself: the [`CommitSink`] the
//! server supplies writes the document, and only the owner may ask for that (see
//! [`crate::commit`]).
//!
//! The real backend is a different process: it speaks a socket and a wire envelope, and it
//! implements the same [`Session`] trait without the adapter knowing which one is in use. This
//! module is deliberately small and lives under the same seam, so the conformance cases exercise
//! the adapter's ordering, role, merge and reconnect rules rather than a transport.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard};

use photocraft_doc::Document;

use crate::commit::{CommitReceipt, CommitSink};
use crate::delta::{ApplyError, apply};
use crate::presence::{PresenceBoard, PresenceEntry};
use crate::seam::{Accepted, Delivery, Edit, Join, Peer, Presence, Refusal, RefusalCode, Role, Session};
use crate::snapshot::{Snapshot, SnapshotSink};

/// How many presence entries the relay keeps for incremental reads. Presence is latest-wins and
/// ephemeral, so a peer that fell further behind than this is handed the current board instead of
/// a tail; the cap keeps a busy cursor from growing the room without bound.
const PRESENCE_HISTORY: usize = 128;

/// A relay several clients can join in one process.
#[derive(Clone)]
pub struct MockRelay {
    room: Arc<Mutex<Room>>,
}

impl MockRelay {
    /// Open a room on the document the relay is authoritative for.
    pub fn new(doc: Document) -> MockRelay {
        MockRelay { room: Arc::new(Mutex::new(Room::new(doc))) }
    }

    /// Open a room whose commit callback serialises the document.
    pub fn with_commit(doc: Document, sink: Box<dyn CommitSink>) -> MockRelay {
        let relay = MockRelay::new(doc);
        if let Ok(mut room) = relay.room.lock() {
            room.sink = Some(sink);
        }
        relay
    }

    /// Open a room whose commit and snapshot callbacks serialise the document.
    pub fn with_sinks(doc: Document, commit: Box<dyn CommitSink>, snapshot: Box<dyn SnapshotSink>) -> MockRelay {
        let relay = MockRelay::with_commit(doc, commit);
        if let Ok(mut room) = relay.room.lock() {
            room.snapshot_sink = Some(snapshot);
        }
        relay
    }

    /// Open a room with only the durable snapshot callback.
    pub fn with_snapshot(doc: Document, sink: Box<dyn SnapshotSink>) -> MockRelay {
        let relay = MockRelay::new(doc);
        if let Ok(mut room) = relay.room.lock() {
            room.snapshot_sink = Some(sink);
        }
        relay
    }

    /// Attach a peer to the room. `join` on the returned handle is a separate step, so a test can
    /// model a client that is connected but has not asked for the session yet.
    pub fn connect(&self, peer: &str) -> MockClient {
        MockClient { room: Arc::clone(&self.room), peer: peer.to_owned(), replica: 0, started: false }
    }

    /// The relay's copy of the document after every sequenced edit.
    pub fn document(&self) -> Option<Document> {
        lock(&self.room).ok().map(|room| room.doc.clone())
    }

    /// The sequence number of the last sequenced edit.
    pub fn head(&self) -> u64 {
        lock(&self.room).map(|room| room.head).unwrap_or(0)
    }

    /// How many operations the journal keeps.
    pub fn journal_len(&self) -> usize {
        lock(&self.room).map(|room| room.journal.len()).unwrap_or(0)
    }

    /// The roles the room currently holds.
    pub fn roles(&self) -> BTreeMap<String, Role> {
        lock(&self.room).map(|room| room.roles.clone()).unwrap_or_default()
    }

    /// The last receipt a commit produced.
    pub fn last_commit(&self) -> Option<CommitReceipt> {
        lock(&self.room).ok().and_then(|room| room.commits.last().copied())
    }

    /// The last durable snapshot the relay took, if any.
    pub fn last_snapshot(&self) -> Option<Snapshot> {
        lock(&self.room).ok().and_then(|room| room.last_snapshot.clone())
    }

    /// The version the last snapshot captured, if any.
    pub fn snapshot_version(&self) -> Option<u64> {
        lock(&self.room).ok().and_then(|room| room.last_snapshot.as_ref().map(|snapshot| snapshot.version))
    }

    /// Serialise the authoritative document and make that version the compaction point.
    ///
    /// The sink runs first: an encoder that fails stored nothing, so the journal is untouched and
    /// the room keeps serving the whole tail. On success the operation is atomic with the
    /// compaction — the journal through the snapshot version is dropped, and a peer behind it
    /// resyncs from the document (the same path as [`MockRelay::compact`]). A snapshot does not
    /// move the sequence, the journal's surviving operations or the roles.
    pub fn snapshot(&self) -> Result<Snapshot, Refusal> {
        let mut room = lock(&self.room)?;
        let snapshot = room.snapshot()?;
        Ok(snapshot)
    }

    /// Drop the journal entries through `through`, as a compaction would.
    ///
    /// A peer that has not applied `through` can no longer be served its tail; its next reconnect
    /// is refused with [`RefusalCode::Resync`] and it joins from the document. Returns how many
    /// operations were dropped.
    pub fn compact(&self, through: u64) -> usize {
        let Ok(mut room) = lock(&self.room) else { return 0 };
        let through = through.min(room.head);
        let before = room.journal.len();
        room.journal.retain(|delivery| delivery.version > through);
        room.first_served = room.first_served.max(through);
        before - room.journal.len()
    }
}

/// One peer's handle on a [`MockRelay`]. Cheap to drop and reconnect: the room keeps the identity.
pub struct MockClient {
    room: Arc<Mutex<Room>>,
    peer: String,
    replica: u8,
    started: bool,
}

impl MockClient {
    /// The peer this handle speaks for.
    pub fn peer(&self) -> &str {
        &self.peer
    }

    /// Ask the relay to commit the authoritative document through its sink.
    ///
    /// Only the owner may; a viewer or an editor is refused before the sink is called, so a
    /// commit cannot be triggered by somebody who does not own the document.
    pub fn commit(&mut self) -> Result<CommitReceipt, Refusal> {
        let mut room = lock(&self.room)?;
        if !room.role_of(&self.peer).may_commit() {
            return Err(Refusal::new(RefusalCode::NotOwner, "only the owner commits the document for the cabinet"));
        }
        room.commit()
    }
}

impl Session for MockClient {
    fn join(&mut self, role: Role, since: Option<u64>) -> Result<Join, Refusal> {
        let mut room = lock(&self.room)?;
        let from = since.unwrap_or(0);
        if from > room.head {
            return Err(Refusal::new(RefusalCode::Resync, format!("the relay holds {} operations; the peer asked for {}", room.head, from)));
        }
        if since.is_some() && from < room.first_served {
            return Err(Refusal::new(
                RefusalCode::Resync,
                format!("the journal starts at version {}; the peer asked for {from} and must resync from the document", room.first_served),
            ));
        }
        // A peer that cannot be served its version has not joined, so it must not take a replica
        // number with it: a refused join would otherwise burn an identity for good.
        let replica = room.replica_of(&self.peer)?;
        room.roles.insert(self.peer.clone(), role);
        self.replica = replica;
        self.started = true;
        let document = since.is_none().then(|| room.doc.clone());
        let replay = match since {
            // The document is the relay's state at `head`; replaying the journal as well would
            // apply every operation twice.
            None => Vec::new(),
            Some(from) => room.journal_after(from),
        };
        Ok(Join { version: room.head, replica, document, replay, peers: room.peers() })
    }

    fn submit(&mut self, edit: Edit, base: u64) -> Result<Accepted, Refusal> {
        if !self.started {
            return Err(Refusal::new(RefusalCode::NotJoined, "the peer has not joined a session"));
        }
        let mut room = lock(&self.room)?;
        if !room.role_of(&self.peer).may_edit() {
            return Err(Refusal::new(RefusalCode::ReadOnly, "a viewer reads and does not write"));
        }
        room.submit(&self.peer, edit, base)
    }

    fn receive(&mut self, since: u64) -> Result<Vec<Delivery>, Refusal> {
        let room = lock(&self.room)?;
        if since > room.head {
            return Err(Refusal::new(RefusalCode::Resync, "the peer is ahead of the relay"));
        }
        Ok(room.journal_after(since))
    }

    fn publish_presence(&mut self, at: Option<Presence>) -> Result<(), Refusal> {
        if !self.started {
            return Err(Refusal::new(RefusalCode::NotJoined, "the peer has not joined a session"));
        }
        lock(&self.room)?.publish_presence(&self.peer, at);
        Ok(())
    }

    fn presence_since(&mut self, since: u64) -> Result<Vec<PresenceEntry>, Refusal> {
        let room = lock(&self.room)?;
        Ok(room.presence_since(since))
    }

    fn peers(&self) -> Vec<Peer> {
        lock(&self.room).map(|room| room.peers()).unwrap_or_default()
    }
}

impl std::fmt::Debug for MockClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MockClient").field("peer", &self.peer).field("replica", &self.replica).field("started", &self.started).finish()
    }
}

struct Room {
    doc: Document,
    head: u64,
    journal: Vec<Delivery>,
    /// The highest version a compacted journal dropped: a peer behind it cannot be served.
    first_served: u64,
    roles: BTreeMap<String, Role>,
    presence: PresenceBoard,
    /// The presence entries in publish order, capped at [`PRESENCE_HISTORY`].
    presence_events: Vec<PresenceEntry>,
    replicas: BTreeMap<String, u8>,
    sink: Option<Box<dyn CommitSink>>,
    snapshot_sink: Option<Box<dyn SnapshotSink>>,
    last_snapshot: Option<Snapshot>,
    commits: Vec<CommitReceipt>,
}

impl Room {
    fn new(doc: Document) -> Room {
        Room {
            doc,
            head: 0,
            journal: Vec::new(),
            first_served: 0,
            roles: BTreeMap::new(),
            presence: PresenceBoard::new(),
            presence_events: Vec::new(),
            replicas: BTreeMap::new(),
            sink: None,
            snapshot_sink: None,
            last_snapshot: None,
            commits: Vec::new(),
        }
    }

    fn replica_of(&mut self, peer: &str) -> Result<u8, Refusal> {
        if let Some(replica) = self.replicas.get(peer) {
            return Ok(*replica);
        }
        let Some(replica) = u8::try_from(self.replicas.len()).ok() else {
            return Err(Refusal::new(RefusalCode::NoReplica, format!("the session has granted all {} replica numbers", u32::from(u8::MAX).saturating_add(1))));
        };
        self.replicas.insert(peer.to_owned(), replica);
        Ok(replica)
    }

    fn role_of(&self, peer: &str) -> Role {
        self.roles.get(peer).copied().unwrap_or(Role::Viewer)
    }

    fn journal_after(&self, since: u64) -> Vec<Delivery> {
        self.journal.iter().filter(|delivery| delivery.version > since).cloned().collect()
    }

    fn peers(&self) -> Vec<Peer> {
        let mut peers: Vec<Peer> = self
            .roles
            .iter()
            .map(|(id, role)| {
                let at = self.presence.get(id).and_then(|entry| entry.at);
                Peer { id: id.clone(), role: *role, at }
            })
            .collect();
        peers.sort_by(|a, b| a.id.cmp(&b.id));
        peers
    }

    /// Stamp and fan out one peer's presence. The role comes from the room, not the caller.
    fn publish_presence(&mut self, peer: &str, at: Option<Presence>) -> PresenceEntry {
        let role = self.role_of(peer);
        let entry = self.presence.publish(peer, role, at);
        self.presence_events.push(entry.clone());
        if self.presence_events.len() > PRESENCE_HISTORY {
            let excess = self.presence_events.len() - PRESENCE_HISTORY;
            self.presence_events.drain(..excess);
        }
        entry
    }

    /// Presence entries after `since`. When the log no longer reaches `since`, the current board
    /// is the handoff: presence is latest-wins, so the state is enough to catch up.
    fn presence_since(&self, since: u64) -> Vec<PresenceEntry> {
        let Some(first) = self.presence_events.first() else {
            return if since == 0 { self.presence.handoff() } else { Vec::new() };
        };
        if since.saturating_add(1) < first.clock {
            return self.presence.handoff();
        }
        self.presence_events.iter().filter(|entry| entry.clock > since).cloned().collect()
    }

    /// Serialise the document through the sink, then compact through its version.
    fn snapshot(&mut self) -> Result<Snapshot, Refusal> {
        let Some(sink) = self.snapshot_sink.as_mut() else {
            return Err(crate::snapshot::no_sink());
        };
        let bytes = sink.snapshot(&self.doc, self.head).map_err(|error| Refusal::new(RefusalCode::Unsupported, error))?;
        let snapshot = Snapshot { version: self.head, bytes };
        self.journal.retain(|delivery| delivery.version > snapshot.version);
        self.first_served = self.first_served.max(snapshot.version);
        self.last_snapshot = Some(snapshot.clone());
        Ok(snapshot)
    }

    fn submit(&mut self, peer: &str, edit: Edit, base: u64) -> Result<Accepted, Refusal> {
        // A tile patch merges per pixel at the relay, so a stroke built on an older version still
        // lands. Structure and layer fields are not commutative: applying them over a newer head
        // could undo somebody's change or read a stale order, so they are refused and the author
        // syncs and rebuilds the delta.
        if base != self.head && (!edit.changes.structure.is_empty() || !edit.changes.properties.is_empty()) {
            return Err(Refusal::new(
                RefusalCode::Stale,
                format!("the edit was built on version {base} and the relay is at {}; sync and rebuild the delta", self.head),
            ));
        }
        match apply(&mut self.doc, &edit.changes) {
            Ok(()) => {
                self.head = self.head.saturating_add(1);
                let version = self.head;
                self.journal.push(Delivery { version, author: peer.to_owned(), edit });
                Ok(Accepted { version })
            }
            Err(error) => Err(refuse(error)),
        }
    }

    fn commit(&mut self) -> Result<CommitReceipt, Refusal> {
        let Some(sink) = self.sink.as_mut() else {
            return Err(Refusal::new(RefusalCode::Unsupported, "this relay has no commit callback configured"));
        };
        let receipt = sink.commit(&self.doc, self.head).map_err(|error| Refusal::new(RefusalCode::Unsupported, error))?;
        self.commits.push(receipt);
        Ok(receipt)
    }
}

/// The relay's answer for a delta the authoritative document refused.
fn refuse(error: ApplyError) -> Refusal {
    let code = match &error {
        ApplyError::NoLayer(_) | ApplyError::NoPart(_) => RefusalCode::Gone,
        ApplyError::PropertyConflict { .. } | ApplyError::Order { .. } | ApplyError::Structure { .. } => RefusalCode::Conflict,
        ApplyError::NoGroup { .. } => RefusalCode::BadRequest,
        ApplyError::Format { .. } | ApplyError::Default { .. } | ApplyError::Reset { .. } => RefusalCode::Unsupported,
        ApplyError::Storage { .. } | ApplyError::Allocation { .. } => RefusalCode::Resync,
        ApplyError::Shape { .. } | ApplyError::Pixel { .. } => RefusalCode::BadRequest,
    };
    Refusal::new(code, error.to_string())
}

fn lock(room: &Arc<Mutex<Room>>) -> Result<MutexGuard<'_, Room>, Refusal> {
    room.lock().map_err(|_| Refusal::new(RefusalCode::Resync, "the room was poisoned by a failed holder"))
}
