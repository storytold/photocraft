//! The commit seam: what the relay hands the host when a session is saved.
//!
//! The cabinet commits a document by calling the sync server, and the server must serialise the
//! document it is authoritative for — not bytes a client sent. Serialising `.pcraft` needs
//! `photocraft-format` (L3), one layer above this crate (L2), so the adapter declares the callback
//! and the server supplies the encoder. The adapter itself never touches a file: it hands over
//! the authoritative [`Document`] and the version it holds.
//!
//! A commit does not change the document, does not advance the sequence and does not touch the
//! journal: the session continues from the same version, and an editor who joins after the commit
//! still replays the same operations. The relay answers the host with the receipt, and only the
//! owner may ask for it (the cabinet's contract in `INTEGRATION.md` §4).

use photocraft_doc::Document;

/// What the host is told after a commit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CommitReceipt {
    /// The sequence number the committed document contained.
    pub version: u64,
    /// The size of the serialised document the sink produced, in bytes.
    pub bytes: u64,
}

/// The host-side commit callback: serialise the authoritative document, store it, return the
/// receipt.
///
/// The implementation lives where `photocraft-format` is available (the server's `Headless::save`
/// path). It must be deterministic about what it serialises: the document it is handed is the
/// relay's, not a replica's. The server owns the sink on its own thread, so it is `Send`.
pub trait CommitSink: Send {
    /// Called once per commit with the relay's document and its version.
    fn commit(&mut self, doc: &Document, version: u64) -> Result<CommitReceipt, String>;
}

/// A sink that fails with a fixed message, for the cases that assert the refusal path.
#[derive(Clone, Debug)]
pub struct FailingSink(pub String);

impl CommitSink for FailingSink {
    fn commit(&mut self, _doc: &Document, _version: u64) -> Result<CommitReceipt, String> {
        Err(self.0.clone())
    }
}
