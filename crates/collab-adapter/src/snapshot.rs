//! Durable snapshots: the relay's document written where the journal can be compacted.
//!
//! A live room cannot keep every operation forever, and a restarting room should not have to
//! replay a journal from the day the file was opened. A snapshot is the authoritative document at
//! its version, serialised by the host: `.pcraft` is an L3 format, so the adapter declares the
//! callback and the server supplies the encoder — the same split as [`crate::commit`]. The
//! difference is what the result is for:
//!
//! - a commit is the cabinet's artifact and does not move the sequence or the journal;
//! - a snapshot is the compaction point. Once the bytes are safely stored at version `v`, every
//!   operation up to `v` is behind the document, so the relay drops them and a peer that has not
//!   applied `v` resyncs from the document instead of replaying a tail it can no longer get.
//!
//! The adapter never touches a file. [`SnapshotSink`] is the host's encoder, and [`Snapshot`] is
//! the bytes and version the host produced; the `photocraft-io` test round-trips the bytes through
//! `photocraft_format` to prove they open as the same document.

use photocraft_doc::Document;

use crate::seam::{Refusal, RefusalCode};

/// The serialised image of the document at one version.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Snapshot {
    /// The sequence number the document contained.
    pub version: u64,
    /// The bytes the host's encoder produced (a `.pcraft` bundle).
    pub bytes: Vec<u8>,
}

impl Snapshot {
    /// The size of the encoded image, in bytes.
    pub fn len(&self) -> usize {
        self.bytes.len()
    }

    /// Whether the encoder produced an empty image. A real `.pcraft` bundle is never empty, so
    /// this is a signal that the sink stored nothing usable.
    pub fn is_empty(&self) -> bool {
        self.bytes.is_empty()
    }
}

/// The server-side snapshot callback: serialise the authoritative document at its version.
///
/// The implementation lives where `photocraft-format` is available (the server's `Headless::save`
/// path). It must serialise the document it is handed — the relay's, not a replica's — and return
/// the bytes the host stored, so the relay can name the compaction point. An error means nothing
/// was stored and the journal is left alone.
pub trait SnapshotSink: Send {
    fn snapshot(&mut self, doc: &Document, version: u64) -> Result<Vec<u8>, String>;
}

/// A snapshot sink that fails with a fixed message, for the cases that assert the refusal path.
#[derive(Clone, Debug)]
pub struct FailingSnapshot(pub String);

impl SnapshotSink for FailingSnapshot {
    fn snapshot(&mut self, _doc: &Document, _version: u64) -> Result<Vec<u8>, String> {
        Err(self.0.clone())
    }
}

/// The relay's answer when it has no sink to write a snapshot through.
pub(crate) fn no_sink() -> Refusal {
    Refusal::new(RefusalCode::Unsupported, "this relay has no snapshot callback configured")
}
