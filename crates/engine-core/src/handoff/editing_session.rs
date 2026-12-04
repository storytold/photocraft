//! PhotoCraft's app-owned payloads for a saved editing checkpoint.
//! The current document is readable on its own. The history uses the native
//! before/after states and alias table without running the recorded commands.

use super::*;
use crate::doc_state::{self, DocState};

pub mod checkpoint;

pub const SNAPSHOT_VERSION: u32 = 1;
/// Version three was used by the rolling store for the snapshot-only marker.
pub const HISTORY_VERSION: u32 = 4;
const LEGACY_HISTORY_VERSION: u32 = 2;

/// Full-history payloads this editor can validate before opening a session.
pub fn supports_history_version(version: u32) -> bool {
    matches!(version, LEGACY_HISTORY_VERSION | HISTORY_VERSION)
}
pub const MAX_SNAPSHOT_BYTES: usize = MAX_NATIVE_BYTES;
pub const MAX_HISTORY_BYTES: usize = MAX_CHECKPOINT_BYTES;

/// Lossless native current document and the separately versioned history.
pub struct EditingSessionPayloads {
    pub snapshot: Vec<u8>,
    pub history: Vec<u8>,
}

/// History is installed only after the whole app-owned history validates.
/// Snapshot-only recovery requires a separate caller decision.
pub enum PreparedEditingSession {
    Complete(EditingDocument),
    SnapshotOnly { copy: EditingSnapshotCopy, reason: String },
}

/// The decoded session is consumed when attached to an empty editor. Apps
/// cannot attach arbitrary document state through this preparation boundary.
pub struct EditingDocument {
    state: Box<DocState>,
    writer: String,
}

impl EditingDocument {
    pub fn writer(&self) -> &str {
        &self.writer
    }

    pub fn open(self, editor: &mut Session) -> Result<()> {
        editor.editing_checkpoint_idle()?;
        if !editor.docs.is_empty() {
            return Err(bad("restoring an editing session requires an empty editor"));
        }
        self.attach(editor).map(|_| ())
    }

    /// Admit a verified recovery job into the current editor. Recovery carries
    /// no original-file writer claim and the tab remains unsaved.
    pub fn recover(mut self, editor: &mut Session) -> Result<DocId> {
        self.state.path = None;
        self.state.saved_revision = 0;
        self.attach(editor)
    }

    fn attach(self, editor: &mut Session) -> Result<DocId> {
        let state = *self.state;
        let id = state.doc.id;
        if editor.docs.iter().any(|existing| existing.doc.id == id) || crate::registry::hooks().doc_id_reserved.iter().any(|reserved| reserved(editor, id)) {
            return Err(bad("the editing document's identity is already reserved in this editor"));
        }
        editor.pcraft_caches.insert(id, Default::default());
        editor.open_document_order.push(id);
        editor.docs.push(craft_tracked::Tracked::new(state));
        editor.documents_generation = editor.documents_generation.wrapping_add(1);
        editor.active = Some(editor.docs.len() - 1);
        editor.note_active_change();
        editor.sync_tools_quick_mask();
        Ok(id)
    }
}

/// A verified current document for the caller to open after the user chooses
/// snapshot-only recovery.
pub struct EditingSnapshotCopy(Box<Document>);

impl EditingSnapshotCopy {
    pub fn name(&self) -> &str {
        &self.0.name
    }

    pub fn source_id(&self) -> DocId {
        self.0.id
    }

    pub fn open_as_copy(self, editor: &mut Session) -> Result<DocId> {
        editor.editing_checkpoint_idle()?;
        let mut document = *self.0;
        let source_id = document.id;
        document.id = DocId::fresh();
        let index = editor.add_document_avoiding_id(document, None, Some(source_id));
        Ok(editor.docs[index].edit(|state| {
            state.saved_revision = 0;
            state.doc.id
        }))
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct HistoryPayload {
    writer: String,
    state: doc_state::handoff::DocStateHandoff,
    documents: Vec<NativeDocument>,
}

impl EditingSessionPayloads {
    /// Convert the older engine recovery schema without installing its session
    /// preferences, external paths or recorded actions into the running editor.
    pub fn from_legacy_recovery(bytes: &[u8], writer: &str) -> Result<Self> {
        Session::import_handoff_recovery(bytes)?.capture_editing_session(writer)
    }
}

impl Session {
    fn editing_checkpoint_idle(&self) -> Result<()> {
        self.document_checkpoint_quiescent()?;
        if !self.checkpoint_actions_idle() {
            return Err(bad("action/script/event is active"));
        }
        Ok(())
    }

    /// This first adapter saves the one active document at a completed edit boundary.
    pub fn capture_editing_session(&self, writer: &str) -> Result<EditingSessionPayloads> {
        self.capture_editing_history(writer, None)?.into_checkpoint()
    }

    fn capture_editing_history(&self, writer: &str, cache: Option<&mut ObservationCache>) -> Result<HistoryPayload> {
        HistoryPayload::capture_document(self.editing_document()?, writer, cache)
    }

    fn editing_document(&self) -> Result<&DocState> {
        self.editing_checkpoint_idle()?;
        if self.docs.len() != 1 {
            return Err(bad("saving an editing session requires one open document"));
        }
        self.active().ok_or_else(|| bad("no active editing document"))
    }
}

impl HistoryPayload {
    fn capture_document(document: &DocState, writer: &str, mut cache: Option<&mut ObservationCache>) -> Result<Self> {
        if writer.is_empty() || writer.len() > 256 {
            return Err(bad("the editing-session writer identifier is missing or too long"));
        }
        let mut documents = Vec::new();
        let mut identities = Vec::new();
        let mut tile_aliases = tiles::ExportTiles::new();
        let mut state = doc_state::handoff::export(document, |document| {
            encode_document(document, &mut documents, &mut identities, &mut tile_aliases, cache.as_deref_mut())
        })?;
        // The saved session carries no right to write the path that was open in the writer.
        state.path = None;
        Ok(Self { writer: writer.into(), state, documents })
    }

    fn into_checkpoint(mut self) -> Result<EditingSessionPayloads> {
        let current = self.documents.get_mut(self.state.document as usize).ok_or_else(|| bad("current editing document has no snapshot"))?;
        // The provider stores this once as the independently readable document payload.
        let native = std::mem::replace(&mut current.bytes, Arc::from(""));
        let snapshot = base64::engine::general_purpose::STANDARD.decode(native.as_bytes()).map_err(bad)?;
        let history = serde_json::to_vec(&self).map_err(bad)?;
        if history.len() > MAX_HISTORY_BYTES {
            return Err(bad("editing-session history exceeds its byte bound"));
        }
        Ok(EditingSessionPayloads { snapshot, history })
    }
}

/// Prepare the snapshot and history outside any active editor. The provider
/// passes a history integrity error here so the app can offer the usable snapshot.
pub fn prepare(snapshot_version: u32, snapshot: &[u8], history: std::result::Result<Option<(u32, &[u8])>, String>) -> Result<PreparedEditingSession> {
    if snapshot_version != SNAPSHOT_VERSION || snapshot.len() > MAX_SNAPSHOT_BYTES {
        return Err(bad("unsupported or oversized editing-session snapshot"));
    }
    let prepared = match history {
        Ok(Some((version, bytes))) if supports_history_version(version) => decode_history(snapshot, bytes).map_err(|error| error.to_string()),
        Ok(Some((version, _))) => Err(format!("This editor cannot read editing history version {version}.")),
        Ok(None) => Err("The saved session contains no editing history.".into()),
        Err(reason) => Err(reason),
    };
    Ok(match prepared {
        Ok((state, writer)) => PreparedEditingSession::Complete(EditingDocument { state: Box::new(state), writer }),
        Err(reason) => {
            let document = photocraft_format::load_from_bytes_with(snapshot, &load_options()).map_err(bad)?;
            PreparedEditingSession::SnapshotOnly { copy: EditingSnapshotCopy(Box::new(document)), reason }
        }
    })
}

fn decode_history(snapshot: &[u8], bytes: &[u8]) -> Result<(DocState, String)> {
    decode_history_payload(HistoryPayload::read(bytes)?, Some(snapshot))
}

impl HistoryPayload {
    fn read(bytes: &[u8]) -> Result<Self> {
        if bytes.len() > MAX_HISTORY_BYTES {
            return Err(bad("editing-session history exceeds its byte bound"));
        }
        serde_json::from_slice(bytes).map_err(bad)
    }
}

fn decode_history_payload(mut history: HistoryPayload, snapshot: Option<&[u8]>) -> Result<(DocState, String)> {
    let current = usize::try_from(history.state.document).map_err(bad)?;
    if history.writer.is_empty() || history.writer.len() > 256 || history.documents.len() > MAX_SNAPSHOTS || current >= history.documents.len() {
        return Err(bad("invalid editing-session history table"));
    }
    history.state.validate()?;
    // Catch a missing history entry before decoding any native history data.
    for key in history.state.document_keys() {
        if usize::try_from(key).ok().is_none_or(|key| key >= history.documents.len()) {
            return Err(history_entry_error(&history.state, key, "the document snapshot is missing"));
        }
    }
    let mut tiles = tiles::ImportTiles::new();
    let mut decoded = 0;
    let mut documents = Vec::with_capacity(history.documents.len());
    for (index, entry) in history.documents.iter().enumerate() {
        let result = if let Some(snapshot) = snapshot.filter(|_| index == current) {
            if !entry.bytes.is_empty() {
                return Err(bad("the history unexpectedly embeds another current snapshot"));
            }
            decode_native_document(entry, snapshot, &mut decoded, &mut tiles)
        } else {
            base64::engine::general_purpose::STANDARD
                .decode(entry.bytes.as_bytes())
                .map_err(bad)
                .and_then(|bytes| decode_native_document(entry, &bytes, &mut decoded, &mut tiles))
        };
        documents.push(result.map_err(|error| history_entry_error(&history.state, index as u64, error))?);
    }
    let max_layer = history.state.max_layer_id();
    if max_layer > MAX_ID {
        return Err(bad("implausible editing-session layer ID"));
    }
    photocraft_doc::ensure_ids_above(max_layer);
    history.state.path = None;
    history.state.coalesce = None;
    let state = doc_state::handoff::import(history.state, &documents)?;
    Ok((state, history.writer))
}

fn history_entry_error(state: &doc_state::handoff::DocStateHandoff, key: u64, cause: impl std::fmt::Display) -> EngineError {
    let entry = state
        .history
        .undo
        .iter()
        .map(|entry| ("Undo", entry))
        .chain(state.history.redo.iter().rev().map(|entry| ("Redo", entry)))
        .find(|(_, entry)| entry.document == key);
    match entry {
        Some((side, entry)) => bad(format!("{side} entry {} ({:?}) cannot be restored: {cause}", entry.metadata.id, entry.metadata.label)),
        None => bad(format!("editing-session snapshot {key} cannot be restored: {cause}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use photocraft_doc::{Color, ColorMode, SampleType};
    use serde_json::json;

    fn editing_document() -> Session {
        let mut session = crate::session();
        session.add_document(Document::with_background("Unsaved", Size::new(8, 8), ColorMode::Rgb, SampleType::U8, Color::WHITE), None);
        session.execute("layer.new.layer", json!({"name":"Original"})).unwrap();
        session.execute("layer.setProps", json!({"name":"Earlier saved result","opacity":0.4})).unwrap();
        session.execute("layer.setProps", json!({"name":"Later saved result","opacity":0.7})).unwrap();
        session.execute("edit.undo", json!({})).unwrap();
        assert!(session.active().unwrap().is_dirty());
        assert!(session.active().unwrap().history.can_undo());
        assert!(session.active().unwrap().history.can_redo());
        session
    }

    #[test]
    fn same_version_checkpoint_preserves_the_current_document_and_both_history_sides() {
        let source = editing_document();
        let before = source.active().unwrap();
        let recorded_rows = before.history.row_ids().collect::<Vec<_>>();
        let cursor = before.history.row_id(before.history.past_len());
        let saved = source.capture_editing_session("current editor").unwrap();
        let prepared = prepare(SNAPSHOT_VERSION, &saved.snapshot, Ok(Some((HISTORY_VERSION, &saved.history)))).unwrap();
        let PreparedEditingSession::Complete(document) = prepared else { panic!("current history should restore") };
        let mut reopened = crate::session();
        document.open(&mut reopened).unwrap();

        let after = reopened.active().unwrap();
        assert_eq!(after.doc, before.doc);
        assert_eq!(after.history.row_ids().collect::<Vec<_>>(), recorded_rows);
        assert_eq!(after.history.row_id(after.history.past_len()), cursor);
        assert!(after.is_dirty() && after.history.can_undo() && after.history.can_redo());
    }

    #[test]
    fn legacy_conversion_keeps_the_actual_undo_and_redo_states() {
        let mut source = editing_document();
        let current = source.active().unwrap().doc.clone();
        let current_id = source.active().unwrap().history.row_id(source.active().unwrap().history.entries().len() - 1);
        let legacy = source.export_handoff_recovery().unwrap();
        let saved = EditingSessionPayloads::from_legacy_recovery(&legacy, "older editor").unwrap();
        source.execute("edit.undo", json!({})).unwrap();
        let undone = source.active().unwrap().doc.clone();
        source.execute("edit.redo", json!({})).unwrap();
        source.execute("edit.redo", json!({})).unwrap();
        let redone = source.active().unwrap().doc.clone();

        let prepared = prepare(SNAPSHOT_VERSION, &saved.snapshot, Ok(Some((HISTORY_VERSION, &saved.history)))).unwrap();
        let PreparedEditingSession::Complete(document) = prepared else { panic!("the converted history should restore") };
        assert_eq!(document.writer(), "older editor");
        let mut receiver = crate::session();
        document.open(&mut receiver).unwrap();
        let opened = receiver.active().unwrap();
        assert_eq!(opened.history.row_id(opened.history.entries().len() - 1), current_id);
        assert_eq!(opened.doc, current);
        assert!(opened.path.is_none() && opened.is_dirty());
        receiver.execute("edit.undo", json!({})).unwrap();
        assert_eq!(receiver.active().unwrap().doc, undone);
        receiver.execute("edit.redo", json!({})).unwrap();
        receiver.execute("edit.redo", json!({})).unwrap();
        assert_eq!(receiver.active().unwrap().doc, redone);
        receiver.execute("edit.undo", json!({})).unwrap();
        receiver.execute("layer.setProps", json!({"name":"New editor branch","opacity":0.2})).unwrap();
        assert!(!receiver.active().unwrap().history.can_redo());
        assert_ne!(receiver.active().unwrap().doc, redone);
    }

    #[test]
    fn the_previous_history_payload_keeps_undo_and_redo_available() {
        use crate::history_source_cmds::{HistorySource, source};

        let editor = editing_document();
        let saved = editor.capture_editing_session("old editor").unwrap();
        let mut legacy: HistoryPayload = serde_json::from_slice(&saved.history).unwrap();
        legacy.state.version = 1;
        legacy.state.open_snapshot = None;
        let legacy = serde_json::to_vec(&legacy).unwrap();
        let prepared = prepare(SNAPSHOT_VERSION, &saved.snapshot, Ok(Some((LEGACY_HISTORY_VERSION, &legacy)))).unwrap();
        let PreparedEditingSession::Complete(document) = prepared else { panic!("the previous history schema should restore") };
        let mut reopened = crate::session();
        document.open(&mut reopened).unwrap();
        let state = reopened.active().unwrap();
        assert!(state.history.can_undo() && state.history.can_redo());
        assert_eq!(source(state), Some(HistorySource::State(0)));
    }

    #[test]
    fn a_known_unreadable_history_entry_preserves_the_current_document() {
        let mut source = editing_document();
        let saved = source.capture_editing_session("writer").unwrap();
        let mut history: HistoryPayload = serde_json::from_slice(&saved.history).unwrap();
        let redo = history.state.history.redo.last().unwrap();
        let entry_id = redo.metadata.id;
        history.documents[redo.document as usize].bytes = Arc::from("!");
        let incompatible = serde_json::to_vec(&history).unwrap();
        let document_before = source.active().unwrap().doc.clone();
        let prepared = prepare(SNAPSHOT_VERSION, &saved.snapshot, Ok(Some((HISTORY_VERSION, &incompatible)))).unwrap();
        let PreparedEditingSession::SnapshotOnly { copy, reason } = prepared else { panic!("corrupt history must detach") };
        assert!(reason.contains(&format!("Redo entry {entry_id}")));
        assert_eq!(source.active().unwrap().doc, document_before);
        assert!(source.active().unwrap().history.can_redo());

        let copy_id = copy.open_as_copy(&mut source).unwrap();
        let opened = source.active().unwrap();
        assert_ne!(copy_id, document_before.id);
        assert_eq!(opened.doc.id, copy_id);
        assert!(opened.path.is_none() && opened.is_dirty());
        assert!(!opened.history.can_undo() && !opened.history.can_redo());
        let mut expected = (*document_before).clone();
        expected.id = copy_id;
        assert_eq!(opened.doc.as_ref(), &expected);
        assert_eq!(source.docs[0].doc, document_before);
        assert!(source.docs[0].history.can_redo());
    }
}
