#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

//! The PhotoCraft adapter between [`photocraft_doc::Document`] and a live session.
//!
//! RFC-0020 keeps the live-session contract in the shared layer and leaves each application an
//! adapter of its own. PhotoCraft's half is pixels: the document is a tree of layers whose pixels
//! live in 256×256 copy-on-write tiles, and an operation must cost kilobytes on the wire, not a
//! document. This crate turns a pair of documents — the one the session held before an edit and
//! the one the engine produced — into a [`delta::ChangeSet`], and keeps the per-actor inverse
//! history RFC-0020 and ADR-0010 ask for.
//!
//! What travels between two processes stays the shared contract's business: nothing here names a
//! wire envelope, a message kind or an encoding. The tiles are the ones the document already
//! holds; the undo log names the actor and the operation, not a transport.
//!
//! ## The tile delta
//!
//! A [`delta::TileDelta`] addresses one tile of one layer part ([`ids::Part::Pixels`] or
//! [`ids::Part::Mask`]) and carries either the whole tile ([`delta::TileDelta::Replace`]) or the
//! pixels that changed ([`delta::TileDelta::Patch`]). The patch is the load-bearing half: TASK §5
//! asks that two brushes in one tile lose no pixels, and a whole-tile replacement cannot promise
//! that. `diff` computes the patch pixel by pixel, so a server applies only the author's pixels
//! over its current tile and every replica converges on the same bytes.
//!
//! ## The undo log
//!
//! [`undo::UndoLog`] holds a stack per actor. A step keeps the changed pixels of every tile it
//! touched; undoing verifies those pixels first, so an edit another actor made elsewhere in the
//! same tile does not block the undo, while an edit to the step's own pixels is refused with
//! [`undo::UndoRefusal::Conflict`] instead of being silently overwritten (ADR-0010 §3). Undo and
//! redo produce a delta that goes back through the session as a new operation; the document's own
//! snapshot history (`photocraft-ops`) is not used for this and is not changed.
//!
//! Layer fields travel as [`props::PropertyDelta`]: a visibility toggle, a rename, an opacity or
//! blend change, locks and the sibling order of the root or a group. The delta carries the value
//! before and after the operation, so [`delta::apply`] can refuse a field another actor changed
//! first and [`undo::UndoLog`] can check each field before reverting it.
//!
//! Structure travels as [`structure::StructuralDelta`]: a layer created (with its pixels and
//! subtree) or deleted, a layer moved to another group, a mask added, removed or replaced, and a
//! smart object whose source, transform or filters changed. Placement is anchored by sibling id,
//! not index, and a creation carries the id [`ids::LayerIdIssuer`] handed the replica at join, so
//! two peers cannot mint the same layer id.
//!
//! The first three increments cover pixels, masks, those six layer fields and structure.
//!
//! ## The live session
//!
//! [`seam::Session`] is the interface the adapter writes against: join, submit a delta, receive
//! the operations the relay sequenced, publish presence. [`relay::MockRelay`] is the in-process
//! backend the conformance cases run against — an authoritative document, a sequence number that
//! outlives a socket, a journal a reconnecting peer replays and a role per peer.
//! [`session::DocSession`] is one replica: it applies only what the relay sequenced (mechanism B,
//! ADR-0001), submits the engine's delta, keeps the per-actor undo log and survives a reconnect —
//! the undo stacks are unaffected by a replay of the same operations. The commit callback
//! ([`commit::CommitSink`]) hands the authoritative document to the layer that can serialise
//! `.pcraft`; the adapter never writes a file. The durable snapshot
//! ([`snapshot::SnapshotSink`]) uses the same split and makes its version the compaction point:
//! once the image is written, the journal behind it is dropped and a peer that fell behind resyncs
//! from the document. Presence ([`presence::PresenceBoard`]) is the transport's data half —
//! latest-wins per peer, never journalled — and [`transport::Link`] models a socket that can be
//! cut: a request refused with [`seam::RefusalCode::Offline`] did not leave the process.
//!
//! The socket half is here too, but not the deployment's TLS or host bridge: [`wire`] is the
//! message envelope (a correlated request, the tile frame and the layer fields), [`ws::WireSession`]
//! is the seam over a blocking socket, [`ws::RelayService`] answers one authenticated connection
//! (blocking or frame by frame), and [`ws::native::TcpWebSocket`] is the RFC 6455 client.
//! [`ws::browser`] is the wasm32 data plane the app's `web-sys` callbacks feed, and
//! [`ws::browser::BrowserClient`] is the request/answer automaton over it; the browser cannot
//! block, so [`ws::browser_session::BrowserSession`] drives the same transport-free replica core
//! from a frame loop instead of through the synchronous seam. A
//! structural delta or a join from a compacted relay still needs the shared document codec and is
//! refused rather than half-applied; [`panel::ParticipantsPanel`] is the participants view over
//! presence.
//!
//! ## The tile frame
//!
//! [`frame`] turns the tile deltas of one operation into a compact payload compressed with zstd
//! and bounds both ends: [`frame::DEFAULT_FRAME_LIMIT`] caps one encoded frame,
//! [`frame::encode_batch`] splits a wide set at tile boundaries and [`frame::decode`] refuses a
//! declared payload over the caller's limit before decompressing. The bytes are validated on the
//! way in — format, default pixel, patch index count and order, pixel length, whole-tile length —
//! so [`delta::apply`] never sees a frame that only fails after allocation. The module changes no
//! delta semantics: it is the adapter's frame codec until the shared layer owns the envelope.
//!
//! ## The engine hook
//!
//! `Session::edit_with` is `pub(crate)`, so the adapter cannot subscribe to it. The engine instead
//! exposes `Session::add_edit_observer`, a callback that receives the edit label and the before
//! and after `Arc<Document>` pair the history already keeps. Wiring `diff` into that callback
//! gives every write through the seam — a command, a public `edit`, a finished background job —
//! the same pair without opening the session's command surface. The callback names no actor: the
//! live-session layer records the actor when it submits the operation and selects that actor's
//! log when the operation completes.
//!
//! Writes that bypass `edit_with` are **outside v1**: `with_timeline` (`timeline.*`) stores and
//! syncs frames and replaces the document directly, and `set_vars` (`image.variables.*`) replaces
//! it for variable configuration; history restore, History Options, Analysis and selection
//! restores also write outside the seam. No observer sees them. The adapter carries pixels, masks
//! and layer fields; a future increment for any of those needs its own seam rather than widening
//! `edit_with`.

pub mod commit;
pub mod delta;
pub mod frame;
pub mod ids;
pub mod panel;
pub mod presence;
pub mod props;
pub mod relay;
pub mod seam;
pub mod session;
pub mod snapshot;
pub mod structure;
pub mod transport;
pub mod undo;
pub mod wire;
pub mod ws;

pub use commit::{CommitReceipt, CommitSink, FailingSink};
pub use delta::{
    ApplyError, ChangeSet, DiffError, SurfaceAddr, TileDelta, TileImage, TilePatch, apply, diff, fingerprint, image_fingerprint, tile_fingerprint, tile_image,
};
pub use frame::{DEFAULT_DECODED_LIMIT, DEFAULT_FRAME_LIMIT, FrameError, decode, decode_batch, encode, encode_batch};
pub use ids::{IDS_PER_REPLICA, LayerIdIssuer, Part, SERVER_ID_BASE, TileAddr, is_server_id, replica_base};
pub use panel::{Participant, ParticipantsPanel};
pub use presence::{PresenceBoard, PresenceEntry};
pub use props::{LayerOrder, PropertyDelta, PropertyKind, PropertySide, order_of};
pub use relay::{MockClient, MockRelay};
pub use seam::{Accepted, Delivery, Edit, Intent, Join, Peer, Presence, Refusal, RefusalCode, Role, Session};
pub use session::DocSession;
pub use snapshot::{FailingSnapshot, Snapshot, SnapshotSink};
pub use structure::{StructuralDelta, StructuralStep};
pub use transport::Link;
pub use undo::{Actor, ActorHistory, UndoLog, UndoRefusal, UndoStep};
pub use wire::{ClientMsg, ServerMsg, WireChanges, WireDelivery, WireEdit, WireError};
#[cfg(not(target_arch = "wasm32"))]
pub use ws::bridge::BridgedLink;
pub use ws::browser::{BrowserClient, BrowserSocket, Request, SocketHandle};
pub use ws::browser_session::{BrowserEvent, BrowserSession};
#[cfg(not(target_arch = "wasm32"))]
pub use ws::host::RelayHost;
#[cfg(not(target_arch = "wasm32"))]
pub use ws::native::TcpWebSocket;
#[cfg(target_arch = "wasm32")]
pub use ws::web::{WebSocketEvent, WebSocketLink};
pub use ws::{Loopback, RelayService, Wire, WireSession};
