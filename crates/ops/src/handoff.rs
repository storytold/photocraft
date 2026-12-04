//! Bounded, versioned history metadata. Documents are owned by the caller's table;
//! this L2 crate deliberately knows nothing about the document file codec.
//!
//! The enclosing reader must bound encoded bytes before deserializing. Validation
//! here bounds semantic collections before resolving any document-table keys.

use std::collections::{HashSet, VecDeque};
use std::fmt;
use std::sync::Arc;

use photocraft_doc::{Document, LayerId};
use serde::{Deserialize, Serialize};

use crate::{Cleared, History, HistoryState, LastRecord, LayerTarget};

pub const HANDOFF_VERSION: u32 = 1;
pub const MAX_HANDOFF_STATES: usize = 4096;
pub const MAX_HANDOFF_LABEL_BYTES: usize = 16 * 1024;
pub const MAX_HANDOFF_LAYER_REFS: usize = 65_536;
pub const MAX_HANDOFF_TOTAL_LAYER_REFS: usize = 262_144;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StateMetadata {
    pub label: String,
    pub layers: LayerTarget,
    pub visibility: Vec<LayerId>,
    pub id: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StateHandoff {
    pub metadata: StateMetadata,
    pub document: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EvictedHandoff {
    pub at: usize,
    pub state: StateHandoff,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LastRecordHandoff {
    pub visibility_capture_before: Option<Vec<LayerId>>,
    pub before: u64,
    pub moved: usize,
    pub evicted: Vec<EvictedHandoff>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClearedHandoff {
    pub undo: Vec<StateHandoff>,
    pub redo: Vec<StateHandoff>,
    pub brush_source: Option<u64>,
    pub brush_source_snapshot: Option<u64>,
}

/// `redo` retains native stack order (the next redo is last). `current` has no
/// document key: the enclosing session supplies its current document separately.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HistoryHandoff {
    pub version: u32,
    pub undo: Vec<StateHandoff>,
    pub redo: Vec<StateHandoff>,
    pub current: StateMetadata,
    pub max_states: usize,
    pub max_bytes: usize,
    pub non_linear: bool,
    pub visibility_capture: Option<Vec<LayerId>>,
    pub purge_generation: u64,
    pub last_record: Option<LastRecordHandoff>,
    pub cleared: Option<ClearedHandoff>,
    pub next_id: u64,
    pub brush_source: Option<u64>,
    pub brush_source_snapshot: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HandoffError<E> {
    Callback(E),
    Invalid(&'static str),
}

impl<E: fmt::Display> fmt::Display for HandoffError<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Callback(error) => write!(f, "history document table: {error}"),
            Self::Invalid(reason) => write!(f, "invalid history handoff: {reason}"),
        }
    }
}

impl<E: std::error::Error + 'static> std::error::Error for HandoffError<E> {}

impl HistoryHandoff {
    /// Check metadata before calling a potentially costly document decoder.
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.version != HANDOFF_VERSION {
            return Err("unsupported version");
        }
        if self.max_states == 0 || self.max_states > MAX_HANDOFF_STATES {
            return Err("state budget outside handoff bounds");
        }
        let cleared_len = self.cleared.as_ref().map_or(0, |c| c.undo.len().saturating_add(c.redo.len()));
        let evicted_len = self.last_record.as_ref().map_or(0, |r| r.evicted.len());
        let count = self.undo.len().saturating_add(self.redo.len()).saturating_add(cleared_len).saturating_add(evicted_len).saturating_add(1);
        if count > MAX_HANDOFF_STATES {
            return Err("too many states");
        }
        if self.next_id == u64::MAX || self.current.id >= self.next_id {
            return Err("invalid next state id");
        }
        if self.cleared.is_some() && (!self.undo.is_empty() || !self.redo.is_empty() || self.last_record.is_some()) {
            return Err("cleared and live history overlap");
        }
        if self.last_record.is_some() && !self.redo.is_empty() {
            return Err("rollback context with redo states");
        }
        let mut ids = HashSet::new();
        let mut refs = 0;
        validate_metadata(&self.current, &mut ids, self.next_id, &mut refs)?;
        for state in self.states() {
            validate_metadata(&state.metadata, &mut ids, self.next_id, &mut refs)?;
        }
        validate_ids(self.visibility_capture.as_deref().unwrap_or_default(), &mut refs)?;
        validate_source(self.brush_source, self.brush_source_snapshot, self.next_id)?;
        if let Some(cleared) = &self.cleared {
            validate_source(cleared.brush_source, cleared.brush_source_snapshot, self.next_id)?;
        }
        if let Some(record) = &self.last_record {
            validate_ids(record.visibility_capture_before.as_deref().unwrap_or_default(), &mut refs)?;
            // The public non_linear setting can change after this record. The
            // stored moved count, not today's setting, governs rollback.
            let mut restored: Vec<_> = self.undo.iter().collect();
            for evicted in record.evicted.iter().rev() {
                if evicted.at > restored.len() {
                    return Err("rollback insertion outside undo list");
                }
                restored.insert(evicted.at, &evicted.state);
            }
            let Some(before) = restored.len().checked_sub(record.moved.saturating_add(1)).and_then(|i| restored.get(i)) else {
                return Err("rollback cursor outside undo list");
            };
            if before.document != record.before {
                return Err("rollback document does not match predecessor");
            }
        }
        Ok(())
    }

    /// The enclosing session must resolve these against its snapshot table.
    pub fn snapshot_source_ids(&self) -> impl Iterator<Item = u64> + '_ {
        self.brush_source_snapshot.into_iter().chain(self.cleared.as_ref().and_then(|c| c.brush_source_snapshot))
    }

    fn states(&self) -> impl Iterator<Item = &StateHandoff> {
        self.undo
            .iter()
            .chain(&self.redo)
            .chain(self.cleared.iter().flat_map(|c| c.undo.iter().chain(&c.redo)))
            .chain(self.last_record.iter().flat_map(|r| r.evicted.iter().map(|e| &e.state)))
    }
}

fn validate_source(source: Option<u64>, snapshot: Option<u64>, next: u64) -> Result<(), &'static str> {
    if source.is_some_and(|id| id >= next) || (source.is_some() && snapshot.is_some()) {
        return Err("invalid brush source");
    }
    // A reserved but absent row is intentional: deleting a selected source leaves
    // the brush unresolved. Do not retarget it to another row during migration.
    Ok(())
}

fn validate_metadata(metadata: &StateMetadata, ids: &mut HashSet<u64>, next: u64, refs: &mut usize) -> Result<(), &'static str> {
    if metadata.label.len() > MAX_HANDOFF_LABEL_BYTES {
        return Err("state label too long");
    }
    if metadata.id >= next || !ids.insert(metadata.id) {
        return Err("duplicate or unreserved state id");
    }
    if metadata.layers.active.is_some_and(|id| id.0 == 0) {
        return Err("zero active layer id");
    }
    validate_ids(&metadata.layers.selected, refs)?;
    validate_ids(&metadata.visibility, refs)
}

fn validate_ids(ids: &[LayerId], refs: &mut usize) -> Result<(), &'static str> {
    *refs = refs.saturating_add(ids.len());
    if ids.len() > MAX_HANDOFF_LAYER_REFS || *refs > MAX_HANDOFF_TOTAL_LAYER_REFS {
        return Err("too many layer references");
    }
    let mut seen = HashSet::with_capacity(ids.len());
    if ids.iter().any(|id| id.0 == 0 || !seen.insert(*id)) {
        return Err("zero or duplicate layer reference");
    }
    Ok(())
}

fn validate_target(metadata: &StateMetadata, doc: &Document) -> Result<(), &'static str> {
    if metadata.layers.active.iter().chain(&metadata.layers.selected).any(|id| doc.layer(*id).is_none()) {
        return Err("target layer absent from state document");
    }
    // Visibility provenance may mention a removed layer; it is not a layer target.
    Ok(())
}

fn metadata(state: &HistoryState) -> StateMetadata {
    StateMetadata { label: state.label.clone(), layers: state.layers.clone(), visibility: state.visibility.clone(), id: state.id }
}

fn encode_state<E>(state: &HistoryState, encode: &mut impl FnMut(&Arc<Document>) -> Result<u64, E>) -> Result<StateHandoff, HandoffError<E>> {
    let metadata = metadata(state);
    validate_target(&metadata, &state.doc).map_err(HandoffError::Invalid)?;
    Ok(StateHandoff { metadata, document: encode(&state.doc).map_err(HandoffError::Callback)? })
}

fn decode_state<E>(state: StateHandoff, decode: &mut impl FnMut(u64) -> Result<Arc<Document>, E>) -> Result<HistoryState, HandoffError<E>> {
    let doc = decode(state.document).map_err(HandoffError::Callback)?;
    validate_target(&state.metadata, &doc).map_err(HandoffError::Invalid)?;
    let StateMetadata { label, layers, visibility, id } = state.metadata;
    Ok(HistoryState { label, doc, layers, visibility, id })
}

impl History {
    /// Export all semantic history state. `encode` must return a stable key for
    /// each document identity, including repeated calls for rollback's `before`.
    /// Tile accounting and process-local change generation are reconstructed.
    pub fn export_handoff<E>(
        &self,
        current: Arc<Document>,
        mut encode: impl FnMut(&Arc<Document>) -> Result<u64, E>,
    ) -> Result<HistoryHandoff, HandoffError<E>> {
        // Refuse overlarge native histories before invoking the codec or copying states.
        let cleared_len = self.cleared.as_ref().map_or(0, |c| c.undo.len().saturating_add(c.redo.len()));
        let evicted_len = self.last_record.as_ref().map_or(0, |r| r.evicted.len());
        if self.undo.len().saturating_add(self.redo.len()).saturating_add(cleared_len).saturating_add(evicted_len).saturating_add(1) > MAX_HANDOFF_STATES {
            return Err(HandoffError::Invalid("too many states"));
        }
        let mut refs = 0;
        if self.current_label.len() > MAX_HANDOFF_LABEL_BYTES {
            return Err(HandoffError::Invalid("state label too long"));
        }
        validate_ids(&self.current_layers.selected, &mut refs).map_err(HandoffError::Invalid)?;
        validate_ids(&self.current_visibility, &mut refs).map_err(HandoffError::Invalid)?;
        validate_ids(self.visibility_capture.as_deref().map(Vec::as_slice).unwrap_or_default(), &mut refs).map_err(HandoffError::Invalid)?;
        for state in self
            .undo
            .iter()
            .chain(&self.redo)
            .chain(self.cleared.iter().flat_map(|c| c.undo.iter().chain(&c.redo)))
            .chain(self.last_record.iter().flat_map(|r| r.evicted.iter().map(|(_, s)| s)))
        {
            if state.label.len() > MAX_HANDOFF_LABEL_BYTES {
                return Err(HandoffError::Invalid("state label too long"));
            }
            validate_ids(&state.layers.selected, &mut refs).map_err(HandoffError::Invalid)?;
            validate_ids(&state.visibility, &mut refs).map_err(HandoffError::Invalid)?;
        }
        if let Some(record) = &self.last_record {
            validate_ids(record.visibility_capture_before.as_deref().map(Vec::as_slice).unwrap_or_default(), &mut refs).map_err(HandoffError::Invalid)?;
        }
        let current_metadata = StateMetadata {
            label: self.current_label.clone(),
            layers: self.current_layers.clone(),
            visibility: self.current_visibility.clone(),
            id: self.current_id,
        };
        validate_target(&current_metadata, &current).map_err(HandoffError::Invalid)?;
        let undo = self.undo.iter().map(|s| encode_state(s, &mut encode)).collect::<Result<_, _>>()?;
        let redo = self.redo.iter().map(|s| encode_state(s, &mut encode)).collect::<Result<_, _>>()?;
        let cleared = self
            .cleared
            .as_ref()
            .map(|c| -> Result<_, HandoffError<E>> {
                Ok(ClearedHandoff {
                    undo: c.undo.iter().map(|s| encode_state(s, &mut encode)).collect::<Result<_, _>>()?,
                    redo: c.redo.iter().map(|s| encode_state(s, &mut encode)).collect::<Result<_, _>>()?,
                    brush_source: c.brush_source,
                    brush_source_snapshot: c.brush_source_snapshot,
                })
            })
            .transpose()?;
        let last_record = self
            .last_record
            .as_ref()
            .map(|r| -> Result<_, HandoffError<E>> {
                Ok(LastRecordHandoff {
                    visibility_capture_before: r.visibility_capture_before.as_deref().cloned(),
                    before: encode(&r.before).map_err(HandoffError::Callback)?,
                    moved: r.moved,
                    evicted: r.evicted.iter().map(|(at, state)| Ok(EvictedHandoff { at: *at, state: encode_state(state, &mut encode)? })).collect::<Result<
                        _,
                        HandoffError<E>,
                    >>(
                    )?,
                })
            })
            .transpose()?;
        let dto = HistoryHandoff {
            version: HANDOFF_VERSION,
            undo,
            redo,
            current: current_metadata,
            max_states: self.max_states,
            max_bytes: self.max_bytes,
            non_linear: self.non_linear,
            visibility_capture: self.visibility_capture.as_deref().cloned(),
            purge_generation: self.purge_generation,
            last_record,
            cleared,
            next_id: self.next_id,
            brush_source: self.brush_source,
            brush_source_snapshot: self.brush_source_snapshot,
        };
        dto.validate().map_err(HandoffError::Invalid)?;
        Ok(dto)
    }

    /// Resolve an already bounded DTO into a private history. No states are
    /// trimmed or IDs retargeted, and failure cannot alter the caller's history.
    pub fn import_handoff<E>(
        dto: HistoryHandoff,
        current: Arc<Document>,
        mut decode: impl FnMut(u64) -> Result<Arc<Document>, E>,
    ) -> Result<Self, HandoffError<E>> {
        dto.validate().map_err(HandoffError::Invalid)?;
        validate_target(&dto.current, &current).map_err(HandoffError::Invalid)?;
        let undo: VecDeque<_> = dto.undo.into_iter().map(|s| decode_state(s, &mut decode)).collect::<Result<_, _>>()?;
        let redo = dto.redo.into_iter().map(|s| decode_state(s, &mut decode)).collect::<Result<_, _>>()?;
        let cleared = dto
            .cleared
            .map(|c| -> Result<_, HandoffError<E>> {
                Ok(Box::new(Cleared {
                    undo: c.undo.into_iter().map(|s| decode_state(s, &mut decode)).collect::<Result<_, _>>()?,
                    redo: c.redo.into_iter().map(|s| decode_state(s, &mut decode)).collect::<Result<_, _>>()?,
                    brush_source: c.brush_source,
                    brush_source_snapshot: c.brush_source_snapshot,
                }))
            })
            .transpose()?;
        let last_record = dto
            .last_record
            .map(|r| -> Result<_, HandoffError<E>> {
                Ok(LastRecord {
                    visibility_capture_before: r.visibility_capture_before.map(Arc::new),
                    before: decode(r.before).map_err(HandoffError::Callback)?,
                    moved: r.moved,
                    evicted: r.evicted.into_iter().map(|e| Ok((e.at, decode_state(e.state, &mut decode)?))).collect::<Result<_, HandoffError<E>>>()?,
                })
            })
            .transpose()?;
        Ok(Self {
            undo,
            redo,
            tiles: None,
            max_states: dto.max_states,
            max_bytes: dto.max_bytes,
            current_label: dto.current.label,
            current_layers: dto.current.layers,
            current_visibility: dto.current.visibility,
            visibility_capture: dto.visibility_capture.map(Arc::new),
            purge_generation: dto.purge_generation,
            non_linear: dto.non_linear,
            last_record,
            cleared,
            current_id: dto.current.id,
            next_id: dto.next_id,
            brush_source: dto.brush_source,
            brush_source_snapshot: dto.brush_source_snapshot,
            generation: crate::NEXT_GENERATION.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use photocraft_doc::{Color, ColorMode, SampleType, Size};

    fn base() -> Arc<Document> {
        Arc::new(Document::with_background("open", Size::new(8, 8), ColorMode::Rgb, SampleType::U8, Color::WHITE))
    }

    fn edit(history: &mut History, current: &mut Arc<Document>, label: &str) {
        let before = current.clone();
        Arc::make_mut(current).name = label.into();
        let id = current.layers[0].id;
        history.record(label, before, LayerTarget { active: Some(id), selected: vec![id] });
        history.add_current_visibility(&[id]);
    }

    fn export(history: &History, current: Arc<Document>) -> (HistoryHandoff, Vec<Arc<Document>>) {
        let mut documents: Vec<Arc<Document>> = Vec::new();
        let dto = history
            .export_handoff(current, |doc| {
                let key = match documents.iter().position(|held| Arc::ptr_eq(held, doc)) {
                    Some(key) => key,
                    None => {
                        documents.push(doc.clone());
                        documents.len() - 1
                    }
                };
                Ok::<_, &'static str>(key as u64)
            })
            .unwrap();
        (dto, documents)
    }

    fn restore(dto: HistoryHandoff, current: Arc<Document>, documents: &[Arc<Document>]) -> History {
        History::import_handoff(dto, current, |key| usize::try_from(key).ok().and_then(|key| documents.get(key)).cloned().ok_or("missing document")).unwrap()
    }

    #[test]
    fn restored_redo_cursor_then_branch_and_rollback_match_native_history() {
        let mut current = base();
        let mut history = History::new(2);
        history.non_linear = true;
        history.max_bytes = 1;
        edit(&mut history, &mut current, "A");
        edit(&mut history, &mut current, "B");
        edit(&mut history, &mut current, "C");
        current = history.undo(current).unwrap().0;
        let (dto, documents) = export(&history, current.clone());
        let mut restored = restore(dto.clone(), current.clone(), &documents);
        assert_eq!(export(&restored, current.clone()).0, dto);
        assert_eq!(restored.redo_labels().collect::<Vec<_>>(), history.redo_labels().collect::<Vec<_>>());
        let mut restored_current = current.clone();
        current = history.redo(current).unwrap().0;
        restored_current = restored.redo(restored_current).unwrap().0;
        assert_eq!(restored_current, current);
        current = history.undo(current).unwrap().0;
        restored_current = restored.undo(restored_current).unwrap().0;
        edit(&mut history, &mut current, "branch");
        edit(&mut restored, &mut restored_current, "branch");
        // Options are mutable independently of the record that rollback retains.
        history.non_linear = false;
        restored.non_linear = false;
        let (branch_dto, branch_docs) = export(&restored, restored_current.clone());
        restored = restore(branch_dto, restored_current, &branch_docs);
        assert_eq!(restored.row_ids().collect::<Vec<_>>(), history.row_ids().collect::<Vec<_>>());
        current = history.rollback().unwrap().0;
        restored_current = restored.rollback().unwrap().0;
        assert_eq!(restored_current, current);
        assert_eq!(restored.redo_labels().collect::<Vec<_>>(), history.redo_labels().collect::<Vec<_>>());
        assert_eq!(restored.current_visibility(), history.current_visibility());
    }

    #[test]
    fn cleared_rows_and_snapshot_source_return_on_undo_after_restore() {
        let mut current = base();
        let mut history = History::default();
        history.begin_visibility_capture(&[]);
        edit(&mut history, &mut current, "A");
        edit(&mut history, &mut current, "B");
        current = history.undo(current).unwrap().0;
        history.set_action_brush_snapshot(17);
        assert!(history.clear_states());
        let (dto, documents) = export(&history, current.clone());
        assert_eq!(dto.snapshot_source_ids().collect::<Vec<_>>(), vec![17]);
        let mut restored = restore(dto, current.clone(), &documents);
        assert!(restored.is_cleared());
        assert_eq!(restored.captured_visibility(), history.captured_visibility());
        restored.undo(current.clone()).unwrap();
        history.undo(current).unwrap();
        assert_eq!(restored.row_ids().collect::<Vec<_>>(), history.row_ids().collect::<Vec<_>>());
        assert_eq!(restored.brush_source_snapshot(), Some(17));
        assert_eq!(restored.redo_label(), history.redo_label());
        assert!(!restored.was_purged_since(&history));
    }

    #[test]
    fn malformed_cursor_or_ids_are_rejected_before_document_resolution() {
        let mut current = base();
        let mut history = History::default();
        edit(&mut history, &mut current, "A");
        let (dto, _) = export(&history, current.clone());
        let mut duplicate = dto.clone();
        duplicate.undo[0].metadata.id = duplicate.current.id;
        let mut invalid_cursor = dto;
        invalid_cursor.last_record.as_mut().unwrap().moved = usize::MAX;
        for invalid in [duplicate, invalid_cursor] {
            let mut decoded = false;
            let result = History::import_handoff(invalid, current.clone(), |_| {
                decoded = true;
                Ok::<_, &'static str>(current.clone())
            });
            assert!(matches!(result, Err(HandoffError::Invalid(_))));
            assert!(!decoded);
        }
    }

    #[test]
    fn missing_document_or_target_is_refused_without_losing_history() {
        let mut current = base();
        let mut history = History::default();
        edit(&mut history, &mut current, "A");
        let (dto, documents) = export(&history, current.clone());
        let result = History::import_handoff(dto.clone(), current.clone(), |_| Err::<Arc<Document>, _>("missing key"));
        assert!(matches!(result, Err(HandoffError::Callback("missing key"))));
        let mut missing_target = dto;
        missing_target.undo[0].metadata.layers.active = Some(LayerId(u64::MAX));
        let result = History::import_handoff(missing_target, current, |key| documents.get(key as usize).cloned().ok_or("missing key"));
        assert!(matches!(result, Err(HandoffError::Invalid(_))));
        assert!(history.can_undo());
    }
}
