//! PhotoCraft's standalone editing-session checkpoint file.

#[cfg(not(target_arch = "wasm32"))]
use std::path::Path;

use craft::platform::session::checkpoint::{self, Limits};

#[cfg(not(target_arch = "wasm32"))]
use super::{DocState, HISTORY_VERSION, HistoryPayload, SNAPSHOT_VERSION, Session};
use super::{MAX_HISTORY_BYTES, MAX_SNAPSHOT_BYTES, PreparedEditingSession, bad, prepare};
use crate::Result;

const APP: &str = "photocraft";
const LIMITS: Limits = Limits { snapshot_bytes: MAX_SNAPSHOT_BYTES, history_bytes: MAX_HISTORY_BYTES };

/// Maximum bytes for the complete container, including its fixed header and app ID.
pub const MAX_CHECKPOINT_FILE_BYTES: usize = MAX_SNAPSHOT_BYTES + MAX_HISTORY_BYTES + 1024;

/// Immutable document state captured at a completed edit boundary. A worker can encode it
/// without reading from or changing the live editor.
#[cfg(not(target_arch = "wasm32"))]
pub struct Capture {
    state: DocState,
    writer: String,
}

#[cfg(not(target_arch = "wasm32"))]
impl Capture {
    pub fn active(session: &Session, writer: &str) -> Result<Self> {
        Ok(Self { state: session.editing_document()?.clone(), writer: writer.into() })
    }

    /// Publish to a fresh name and preserve any previous file at the destination.
    pub fn save_new(self, path: &Path) -> Result<()> {
        let saved = HistoryPayload::capture_document(&self.state, &self.writer, None)?.into_checkpoint()?;
        let snapshot = checkpoint::Payload { version: SNAPSHOT_VERSION, bytes: saved.snapshot };
        let history = checkpoint::Payload { version: HISTORY_VERSION, bytes: saved.history };
        checkpoint::save_new(path, APP, &snapshot, Some(&history)).map_err(bad)
    }
}

/// Publish the active session to a new file. A previous file at the destination is preserved.
#[cfg(not(target_arch = "wasm32"))]
pub fn save_new(session: &Session, path: &Path, writer: &str) -> Result<()> {
    Capture::active(session, writer)?.save_new(path)
}

/// Decode a file explicitly opened by the user in this editor.
pub fn prepare_local(bytes: &[u8]) -> Result<PreparedEditingSession> {
    if bytes.len() > MAX_CHECKPOINT_FILE_BYTES {
        return Err(bad("the editing-session file exceeds its byte limit"));
    }
    let file = checkpoint::read(bytes, APP, LIMITS).map_err(bad)?;
    let history = file.history.as_ref().map(|part| part.as_ref().map(|data| (data.version, data.bytes.as_slice()))).map_err(ToString::to_string);
    prepare(file.snapshot.version, &file.snapshot.bytes, history)
}
