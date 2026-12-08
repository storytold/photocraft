//! The session seam: what the adapter needs from a live session, and nothing more.
//!
//! RFC-0020 puts the live-session contract in the shared layer, and the shared layer has not
//! landed yet. This module declares the seam the adapter writes against and that a backend
//! implements. It speaks the RFC's vocabulary — a join sequence, ordered submission, an
//! acknowledgement that means "sequenced", a refusal that says why, presence latest-wins per peer
//! — and carries no envelope, no message kind and no encoding: the payload is the adapter's own
//! [`ChangeSet`]. A backend may put anything it likes on the wire; the application never sees it.
//!
//! The payload is a delta, not a command, because PhotoCraft's mechanism is B (ADR-0001): the
//! relay executes and the replicas receive the authoritative result. A replica never applies
//! somebody else's intent locally; it applies the [`Delivery`] the relay sequenced, in the relay's
//! order, with [`crate::delta::apply`]. A tile patch is per-pixel, so two strokes inside one tile
//! merge at the relay instead of replacing each other.
//!
//! When the shared contract lands, its trait replaces [`Session`] and a thin `impl` delegates to
//! the backend below it. The document half (deltas, ids, properties, structure, undo) does not
//! change, which is the point of doing the seam first.

use photocraft_doc::{Document, LayerId};
use serde::{Deserialize, Serialize};

use crate::delta::ChangeSet;
use crate::presence::PresenceEntry;

/// What a peer may do in a session. The relay grants it (it comes from a token in a deployment)
/// and the adapter gates on it as well, so a viewer is refused even before a submission leaves the
/// process.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Role {
    /// Reads and shows presence, changes nothing, and cannot commit.
    Viewer,
    /// Edits.
    Editor,
    /// Edits and may ask the relay to commit the document for the cabinet.
    Owner,
}

impl Role {
    /// Whether the role may submit an edit.
    pub fn may_edit(self) -> bool {
        !matches!(self, Role::Viewer)
    }

    /// Whether the role may ask for a commit. The cabinet commit is the owner's act; an editor
    /// who could commit would save a document the person does not own.
    pub fn may_commit(self) -> bool {
        matches!(self, Role::Owner)
    }
}

/// Where a peer is working right now. Ephemeral and latest-wins: the value replaces the previous
/// one from the same peer, is never journalled and never enters the document.
///
/// v1 carries the two fields the panel shows; the shared presence contract will widen this to a
/// selection and a viewport without the document half changing.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Presence {
    /// The layer the peer has selected.
    pub layer: Option<LayerId>,
    /// The pointer in document pixels, when the session sends one.
    pub cursor: Option<(f32, f32)>,
}

/// Somebody else in the document right now.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Peer {
    /// The session's own identifier, stable while it is connected.
    pub id: String,
    pub role: Role,
    pub at: Option<Presence>,
}

/// Why a submission was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum RefusalCode {
    /// The peer's role does not allow the edit.
    ReadOnly,
    /// The peer has not joined a session (a fresh handle that never called [`Session::join`]).
    NotJoined,
    /// The submission was built on a version behind a structural or property change: retry after
    /// syncing. Nothing was sequenced. Tile patches are not refreshed this way — they merge
    /// per pixel — so a stale base alone never refuses a stroke.
    Stale,
    /// The layer or tile the edit addresses was removed before it was sequenced.
    Gone,
    /// A layer field or sibling order holds neither the value the edit saw nor the one it left:
    /// another actor changed it first. Nothing was sequenced.
    Conflict,
    /// The delta addresses something this adapter does not model (a surface reset, a content
    /// kind, a part the layer does not have).
    Unsupported,
    /// The edit is malformed for its kind (a structural batch that does not apply as a unit, an
    /// index past the tile).
    BadRequest,
    /// The session has no replica number or no layer id left to give the peer. Nothing was
    /// joined and nothing was sequenced: an identity is granted, never borrowed.
    NoReplica,
    /// A replica cannot be brought up to date from the journal it asked for; it must resync from
    /// the relay's document.
    Resync,
    /// The peer asked to commit but its role does not own the document.
    NotOwner,
    /// The transport link is down: the request did not leave the process and nothing was
    /// sequenced. Reconnect and resend; the adapter never pretends a queued request crossed.
    Offline,
}

/// A refusal with the reason in words, suitable for the panel and the log.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refusal {
    pub code: RefusalCode,
    pub detail: String,
}

impl Refusal {
    pub fn new(code: RefusalCode, detail: impl Into<String>) -> Refusal {
        Refusal { code, detail: detail.into() }
    }
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:?}: {}", self.code, self.detail)
    }
}

impl std::error::Error for Refusal {}

/// The relay's answer to an accepted submission.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Accepted {
    /// The sequence number the operation was given. It is durable once the relay has answered
    /// with it (RFC-0020, mixed editing and recovery, guarantee 2).
    pub version: u64,
}

/// What the operation means to the replica that submitted it.
///
/// The relay journals this verbatim and does not interpret it; the author's replica uses it to
/// keep its undo stacks in step. A normal edit is recorded into the undo log when its delivery
/// comes back; an undo or redo has already moved a step between the stacks before it was
/// submitted, so its delivery must not be recorded a second time.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Intent {
    /// A person's edit.
    Edit,
    /// The inverse of the author's last undoable step.
    Undo,
    /// The step the author last undid.
    Redo,
}

/// One operation: what it changed, and what it means to its author.
#[derive(Clone, Debug, PartialEq)]
pub struct Edit {
    /// The engine's label for the operation (`paint.stroke`, `layer.delete`, …), for the journal
    /// and the audit trail. Never interpreted by the relay.
    pub label: String,
    pub intent: Intent,
    pub changes: ChangeSet,
}

impl Edit {
    /// An operation the person made.
    pub fn new(label: impl Into<String>, changes: ChangeSet) -> Edit {
        Edit { label: label.into(), intent: Intent::Edit, changes }
    }

    /// The inverse of the author's last step.
    pub fn undo(changes: ChangeSet) -> Edit {
        Edit { label: "undo".to_owned(), intent: Intent::Undo, changes }
    }

    /// The step the author last undid.
    pub fn redo(changes: ChangeSet) -> Edit {
        Edit { label: "redo".to_owned(), intent: Intent::Redo, changes }
    }
}

/// An operation the relay sequenced, in the order every replica applies it.
#[derive(Clone, Debug, PartialEq)]
pub struct Delivery {
    pub version: u64,
    /// The peer whose submission it was. The relay supplies it; a submission never names its
    /// author.
    pub author: String,
    pub edit: Edit,
}

/// The state a joining peer receives.
#[derive(Clone, Debug, PartialEq)]
pub struct Join {
    /// The relay's sequence state. A joiner reconciles with the persistent counter, never with a
    /// fresh zero (RFC-0020, constraint 2).
    pub version: u64,
    /// The identity space the relay granted this peer for the layers it creates (constraint 3).
    pub replica: u8,
    /// The relay's document at [`Join::version`], sent when the peer joined from the document
    /// (`since = None`) or resynced because the journal could not serve its point. `None` on an
    /// incremental reconnect: the peer already holds the document and only needs the tail.
    pub document: Option<Document>,
    /// The operations after the `since` the peer asked for, in order.
    pub replay: Vec<Delivery>,
    /// Who is in the document now.
    pub peers: Vec<Peer>,
}

/// The live session, as the adapter uses it.
///
/// Every method is synchronous: an implementation backed by a socket keeps its own queue and
/// answers from it, the way the collaboration branch's client does. The adapter never waits on a
/// network inside a layout pass.
pub trait Session {
    /// Join (or rejoin) the session at `role`, asking for the operations after `since`.
    ///
    /// `since = None` joins from the relay's document; `Some(version)` is a reconnect that replays
    /// only what it missed. A relay that cannot serve the requested point refuses
    /// [`RefusalCode::Resync`]: the peer starts again from the document rather than from an
    /// incomplete tail.
    fn join(&mut self, role: Role, since: Option<u64>) -> Result<Join, Refusal>;

    /// Submit an operation built on `base`, the version the peer had applied.
    ///
    /// An `Ok` means the relay sequenced it against the persistent counter; it does not mean the
    /// peer has applied it yet — that is [`Session::receive`].
    fn submit(&mut self, edit: Edit, base: u64) -> Result<Accepted, Refusal>;

    /// The sequenced operations after `since`, oldest first.
    fn receive(&mut self, since: u64) -> Result<Vec<Delivery>, Refusal>;

    /// Publish this peer's position. Allowed without edit permission, never journalled.
    fn publish_presence(&mut self, at: Option<Presence>) -> Result<(), Refusal>;

    /// Presence entries after `since`, oldest first. Never journalled: this is the fan-out a
    /// panel consumes, not a document operation. A backend that cannot serve the point (an old
    /// clock, a fresh join) answers with the current handoff instead of an incomplete tail.
    fn presence_since(&mut self, since: u64) -> Result<Vec<PresenceEntry>, Refusal>;

    /// Who is in the document, this peer included.
    fn peers(&self) -> Vec<Peer>;
}
