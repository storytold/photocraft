//! Private session metadata codec. The caller bounds encoded bytes before serde
//! and owns the native document table; no document or history is flattened here.
//! Floating selections and painting symmetry, including its undo state, are unsupported.

use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;

use photocraft_doc::{Document, LayerId};
use photocraft_geom::Rect;
use photocraft_ops::{History, LayerTarget, handoff::HistoryHandoff};
use serde::{Deserialize, Serialize};

use super::{DocState, DocStateInputs, OpenTabId, SelectedOrder, next_snapshots_generation};
use crate::{EngineError, Result, channel_cmds, history_cmds};

const VERSION: u32 = 2;
const LEGACY_VERSION: u32 = 1;
const MAX_SNAPSHOTS: usize = 4096;
const MAX_REFS: usize = 65_536;
const MAX_TOTAL_REFS: usize = 262_144;
const MAX_STRING: usize = 16 * 1024;
const MAX_TOTAL_STRINGS: usize = 4 * 1024 * 1024;
const MAX_CHANNELS: usize = 65_536;
const MAX_SAMPLERS: usize = 64;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SnapshotHandoff {
    pub id: u64,
    pub name: String,
    pub document: u64,
    pub layers: LayerTarget,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DocStateHandoff {
    pub version: u32,
    pub document: u64,
    pub layers: LayerTarget,
    pub history: HistoryHandoff,
    pub layer_anchor: Option<LayerId>,
    pub path: Option<String>,
    pub source_read_only: bool,
    pub revision: u64,
    pub saved_revision: u64,
    pub view_revision: u64,
    pub last_damage: Option<Rect>,
    pub damage_span: Option<(u64, u64)>,
    pub damage_log: Vec<(u64, u64, Option<Rect>)>,
    pub coalesce: Option<String>,
    pub channel_view: channel_cmds::ChannelView,
    pub undo_channel_views: Vec<(u64, u64, channel_cmds::ChannelView)>,
    pub isolated_layers: Vec<LayerId>,
    pub fx_collapsed: Vec<LayerId>,
    pub show_only: Option<(LayerId, Vec<(LayerId, bool)>)>,
    pub color_samplers: Vec<[f64; 2]>,
    pub snapshots: Vec<SnapshotHandoff>,
    pub next_snapshot: u64,
    pub save_snapshot: Option<u64>,
    pub source_snapshot: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_state_id: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open_snapshot: Option<u64>,
    /// Sorted on export to make semantic observation independent of HashMap order.
    pub typed_names: Vec<(LayerId, String)>,
    pub pixel_revision: u64,
}

fn bad(reason: impl Into<String>) -> EngineError {
    EngineError::Other(format!("document state handoff: {}", reason.into()))
}

fn history_metadata(h: &HistoryHandoff) -> impl Iterator<Item = &photocraft_ops::handoff::StateMetadata> {
    std::iter::once(&h.current)
        .chain(h.undo.iter().chain(&h.redo).map(|s| &s.metadata))
        .chain(h.cleared.iter().flat_map(|c| c.undo.iter().chain(&c.redo).map(|s| &s.metadata)))
        .chain(h.last_record.iter().flat_map(|r| r.evicted.iter().map(|e| &e.state.metadata)))
}

impl DocStateHandoff {
    /// Highest layer ID in session metadata, including stale view/name refs.
    /// Document payload IDs are reserved separately by the native file decoder.
    pub(crate) fn max_layer_id(&self) -> u64 {
        let mut max = 0u64;
        let mut add = |id: LayerId| max = max.max(id.0);
        for id in self.layers.active.iter().chain(&self.layers.selected).chain(self.layer_anchor.iter()).chain(&self.isolated_layers).chain(&self.fx_collapsed)
        {
            add(*id);
        }
        if let Some((id, eyes)) = &self.show_only {
            add(*id);
            for (id, _) in eyes {
                add(*id);
            }
        }
        for (id, _) in &self.typed_names {
            add(*id);
        }
        for view in std::iter::once(&self.channel_view).chain(self.undo_channel_views.iter().map(|(_, _, view)| view)) {
            if let Some(mask) = view.layer_mask {
                add(mask.layer);
            }
        }
        for snapshot in &self.snapshots {
            for id in snapshot.layers.active.iter().chain(&snapshot.layers.selected) {
                add(*id);
            }
        }
        for state in history_metadata(&self.history) {
            for id in state.layers.active.iter().chain(&state.layers.selected).chain(&state.visibility) {
                add(*id);
            }
        }
        for id in
            self.history.visibility_capture.iter().flatten().chain(self.history.last_record.iter().flat_map(|r| r.visibility_capture_before.iter().flatten()))
        {
            add(*id);
        }
        max
    }

    pub(crate) fn document_keys(&self) -> impl Iterator<Item = u64> + '_ {
        std::iter::once(self.document)
            .chain(self.snapshots.iter().map(|s| s.document))
            .chain(self.history.undo.iter().chain(&self.history.redo).map(|s| s.document))
            .chain(self.history.cleared.iter().flat_map(|c| c.undo.iter().chain(&c.redo).map(|s| s.document)))
            .chain(self.history.last_record.iter().flat_map(|r| std::iter::once(r.before).chain(r.evicted.iter().map(|e| e.state.document))))
    }

    pub(crate) fn validate(&self) -> Result<()> {
        if !matches!(self.version, LEGACY_VERSION | VERSION) {
            return Err(bad("unsupported version"));
        }
        if self.version == LEGACY_VERSION && (self.source_state_id.is_some() || self.open_snapshot.is_some()) {
            return Err(bad("legacy state contains newer source markers"));
        }
        self.history.validate().map_err(bad)?;
        if self.source_state_id.is_some_and(|id| id >= self.history.next_id) {
            return Err(bad("unreserved history source"));
        }
        if self.snapshots.len() > MAX_SNAPSHOTS || self.undo_channel_views.len() > MAX_REFS || self.damage_log.len() > 64 {
            return Err(bad("too many snapshots, channel views or damage spans"));
        }
        if self.revision == u64::MAX || self.saved_revision > self.revision || self.view_revision > self.revision || self.pixel_revision > self.revision {
            return Err(bad("invalid revision markers"));
        }
        let span_valid = |from: u64, to: u64| from <= to && to <= self.revision;
        if self.damage_span.is_some_and(|(from, to)| !span_valid(from, to)) {
            return Err(bad("invalid damage span"));
        }
        let mut end = 0;
        for (from, to, _) in &self.damage_log {
            if !span_valid(*from, *to) || *from < end {
                return Err(bad("invalid damage log"));
            }
            end = *to;
        }
        let mut string_bytes = 0usize;
        for text in self.path.iter().chain(self.coalesce.iter()).chain(self.snapshots.iter().map(|s| &s.name)).chain(self.typed_names.iter().map(|(_, n)| n)) {
            string_bytes = string_bytes.saturating_add(text.len());
            if text.len() > MAX_STRING || string_bytes > MAX_TOTAL_STRINGS {
                return Err(bad("metadata strings exceed bounds"));
            }
        }
        let mut total_refs = 0;
        validate_refs(self.layers.active.iter().copied().chain(self.layers.selected.iter().copied()), &mut total_refs, false)?;
        validate_refs(self.layer_anchor.iter().copied(), &mut total_refs, false)?;
        validate_refs(self.isolated_layers.iter().copied(), &mut total_refs, true)?;
        validate_refs(self.fx_collapsed.iter().copied(), &mut total_refs, true)?;
        if let Some((id, eyes)) = &self.show_only {
            validate_refs(std::iter::once(*id), &mut total_refs, false)?;
            validate_refs(eyes.iter().map(|(id, _)| *id), &mut total_refs, true)?;
        }
        validate_refs(self.typed_names.iter().map(|(id, _)| *id), &mut total_refs, true)?;
        let mut snapshots = HashSet::new();
        if self.next_snapshot == u64::MAX {
            return Err(bad("snapshot allocator exhausted"));
        }
        for snapshot in &self.snapshots {
            if snapshot.id >= self.next_snapshot || !snapshots.insert(snapshot.id) {
                return Err(bad("duplicate or unreserved snapshot id"));
            }
            validate_refs(snapshot.layers.active.iter().copied(), &mut total_refs, false)?;
            validate_refs(snapshot.layers.selected.iter().copied(), &mut total_refs, true)?;
        }
        // Explicit source/save selections may outlive a snapshot's deletion; this
        // unresolved state must remain unresolved instead of selecting a new row.
        if self.save_snapshot.into_iter().chain(self.source_snapshot).chain(self.open_snapshot).any(|id| id >= self.next_snapshot) {
            return Err(bad("unreserved snapshot selection"));
        }
        // Folded history rows require their retained native snapshot to exist.
        if self.history.snapshot_source_ids().any(|id| !snapshots.contains(&id)) {
            return Err(bad("history brush alias references missing snapshot"));
        }
        validate_channel_bounds(&self.channel_view, &mut total_refs)?;
        let mut destinations = HashSet::new();
        for (from, to, view) in &self.undo_channel_views {
            if *from >= self.history.next_id || *to >= self.history.next_id || from == to || !destinations.insert(*to) {
                return Err(bad("invalid undo channel-view row references"));
            }
            validate_channel_bounds(view, &mut total_refs)?;
        }
        if self.color_samplers.len() > MAX_SAMPLERS || self.color_samplers.iter().flatten().any(|v| !v.is_finite()) {
            return Err(bad("invalid color sampler coordinates or count"));
        }
        Ok(())
    }
}

fn validate_refs(ids: impl Iterator<Item = LayerId>, total: &mut usize, unique: bool) -> Result<()> {
    let mut count = 0;
    let mut seen = HashSet::new();
    for id in ids {
        count += 1;
        *total = total.saturating_add(1);
        if count > MAX_REFS || *total > MAX_TOTAL_REFS {
            return Err(bad("too many metadata layer references"));
        }
        if id.0 == 0 || (unique && !seen.insert(id)) {
            return Err(bad("zero or duplicate metadata layer reference"));
        }
    }
    Ok(())
}

fn validate_channel_bounds(view: &channel_cmds::ChannelView, refs: &mut usize) -> Result<()> {
    if view.selected_colors.len() > MAX_CHANNELS || view.color_hidden.len() > MAX_CHANNELS || view.alpha_visible.len() > MAX_CHANNELS {
        return Err(bad("channel view exceeds bounds"));
    }
    let target = match view.target {
        channel_cmds::ChannelTarget::Color(i) | channel_cmds::ChannelTarget::Alpha(i) => Some(i),
        _ => None,
    };
    if target.is_some_and(|i| i >= MAX_CHANNELS) || view.selected_colors.iter().any(|i| *i >= MAX_CHANNELS) {
        return Err(bad("channel view index exceeds bounds"));
    }
    // Bound the combined channel arrays too, including views whose rows were pruned.
    *refs = refs.saturating_add(view.selected_colors.len()).saturating_add(view.color_hidden.len()).saturating_add(view.alpha_visible.len());
    if *refs > MAX_TOTAL_REFS {
        return Err(bad("combined channel views exceed bounds"));
    }
    if let Some(mask) = view.layer_mask {
        validate_refs(std::iter::once(mask.layer), refs, false)?;
    }
    Ok(())
}

fn validate_live_view(view: &channel_cmds::ChannelView, doc: &Document, active: Option<LayerId>) -> Result<()> {
    let colors = doc.pixel_format().mode.color_channels();
    let layer = active.and_then(|id| doc.layer(id));
    let valid = match view.target {
        channel_cmds::ChannelTarget::Composite => true,
        channel_cmds::ChannelTarget::Color(i) => i < colors && colors >= 2,
        channel_cmds::ChannelTarget::Alpha(i) => i < doc.channels.len(),
        channel_cmds::ChannelTarget::LayerMask => layer.is_some_and(|l| l.mask.is_some()),
        channel_cmds::ChannelTarget::VectorMask => layer.is_some_and(|l| l.vector_mask.is_some()),
    };
    if !valid || view.selected_colors.iter().any(|i| *i >= colors) {
        return Err(bad("channel target absent from document"));
    }
    if let Some(mask) = view.layer_mask
        && (active != Some(mask.layer) || doc.layer(mask.layer).and_then(|l| crate::mask_view_cmds::viewed_mask(l, mask.filter)).is_none())
    {
        return Err(bad("shown layer mask absent from document"));
    }
    Ok(())
}

fn validate_documents(dto: &DocStateHandoff, mut resolve: impl FnMut(u64) -> Result<Arc<Document>>) -> Result<()> {
    // Resolve every key even if it belongs to currently hidden/rollback state.
    for key in dto.document_keys() {
        resolve(key)?;
    }
    let current = resolve(dto.document)?;
    validate_live_view(&dto.channel_view, &current, dto.layers.active)?;
    for snapshot in &dto.snapshots {
        let doc = resolve(snapshot.document)?;
        if snapshot.layers.active.iter().chain(&snapshot.layers.selected).any(|id| doc.layer(*id).is_none()) {
            return Err(bad("snapshot target absent from its document"));
        }
    }
    for (from, _, view) in &dto.undo_channel_views {
        let source = if *from == dto.history.current.id {
            Some((dto.document, dto.history.current.layers.active))
        } else {
            dto.history
                .undo
                .iter()
                .chain(&dto.history.redo)
                .chain(dto.history.cleared.iter().flat_map(|c| c.undo.iter().chain(&c.redo)))
                .chain(dto.history.last_record.iter().flat_map(|r| r.evicted.iter().map(|e| &e.state)))
                .find(|s| s.metadata.id == *from)
                .map(|s| (s.document, s.metadata.layers.active))
        };
        if let Some((key, active)) = source {
            validate_live_view(view, resolve(key)?.as_ref(), active)?;
        }
        // A missing reserved row is deliberately retained until the native next
        // channel operation prunes it. It cannot restore a view to an unrelated row.
    }
    Ok(())
}

pub(crate) fn export(st: &DocState, mut encode: impl FnMut(&Arc<Document>) -> Result<u64>) -> Result<DocStateHandoff> {
    if st.floating.is_some() || st.symmetry.is_some() || !st.undo_symmetry.is_empty() {
        return Err(bad("floating selection or painting symmetry unsupported"));
    }
    if st.snapshots.len() > MAX_SNAPSHOTS
        || st.typed_names.len() > MAX_REFS
        || st.undo_channel_views.len() > MAX_REFS
        || st.selected_layers.len() > MAX_REFS
        || st.isolated_layers.len() > MAX_REFS
        || st.fx_collapsed.len() > MAX_REFS
        || st.show_only.as_ref().is_some_and(|(_, eyes)| eyes.len() > MAX_REFS)
        || st.color_samplers.len() > MAX_SAMPLERS
    {
        return Err(bad("native metadata exceeds handoff bounds"));
    }
    let mut string_bytes = 0usize;
    for text in st.path.iter().chain(st.coalesce.iter()).chain(st.snapshots.iter().map(|s| &s.name)).chain(st.typed_names.values()) {
        string_bytes = string_bytes.saturating_add(text.len());
        if text.len() > MAX_STRING || string_bytes > MAX_TOTAL_STRINGS {
            return Err(bad("native metadata strings exceed bounds"));
        }
    }
    // Preflight potentially large native vectors before cloning or encoding them.
    let mut total_refs = 0;
    validate_refs(st.active_layer.iter().copied().chain(st.selected_layers.iter().copied()), &mut total_refs, false)?;
    validate_refs(st.layer_anchor.iter().copied(), &mut total_refs, false)?;
    validate_refs(st.isolated_layers.iter().copied(), &mut total_refs, true)?;
    validate_refs(st.fx_collapsed.iter().copied(), &mut total_refs, true)?;
    validate_refs(st.typed_names.keys().copied(), &mut total_refs, true)?;
    if let Some((id, eyes)) = &st.show_only {
        validate_refs(std::iter::once(*id), &mut total_refs, false)?;
        validate_refs(eyes.iter().map(|(id, _)| *id), &mut total_refs, true)?;
    }
    for snapshot in &st.snapshots {
        validate_refs(snapshot.layers.active.iter().copied(), &mut total_refs, false)?;
        validate_refs(snapshot.layers.selected.iter().copied(), &mut total_refs, true)?;
    }
    validate_channel_bounds(&st.channel_view, &mut total_refs)?;
    for (_, _, view) in &st.undo_channel_views {
        validate_channel_bounds(view, &mut total_refs)?;
    }
    let mut documents = BTreeMap::<u64, Arc<Document>>::new();
    let mut encode = |doc: &Arc<Document>| -> Result<u64> {
        let key = encode(doc)?;
        if let Some(prior) = documents.get(&key) {
            if !Arc::ptr_eq(prior, doc) {
                return Err(bad("document table key aliases distinct identities"));
            }
        } else {
            documents.insert(key, doc.clone());
        }
        Ok(key)
    };
    let document = encode(&st.doc)?;
    let history = st.history.export_handoff(st.doc.clone(), &mut encode).map_err(|e| bad(e.to_string()))?;
    let snapshots = st
        .snapshots
        .iter()
        .map(|s| Ok(SnapshotHandoff { id: s.id, name: s.name.clone(), document: encode(&s.doc)?, layers: s.layers.clone() }))
        .collect::<Result<_>>()?;
    let mut typed_names: Vec<_> = st.typed_names.iter().map(|(id, name)| (*id, name.clone())).collect();
    typed_names.sort_unstable_by_key(|(id, _)| *id);
    let dto = DocStateHandoff {
        version: VERSION,
        document,
        layers: st.layer_target(),
        history,
        layer_anchor: st.layer_anchor,
        path: st.path.clone(),
        source_read_only: st.source_read_only,
        revision: st.revision,
        saved_revision: st.saved_revision,
        view_revision: st.view_revision,
        last_damage: st.last_damage,
        damage_span: st.damage_span,
        damage_log: st.damage_log.iter().copied().collect(),
        coalesce: st.coalesce.clone(),
        channel_view: st.channel_view.clone(),
        undo_channel_views: st.undo_channel_views.clone(),
        isolated_layers: st.isolated_layers.clone(),
        fx_collapsed: st.fx_collapsed.clone(),
        show_only: st.show_only.clone(),
        color_samplers: st.color_samplers.clone(),
        snapshots,
        next_snapshot: st.next_snapshot,
        save_snapshot: st.save_snapshot,
        source_snapshot: st.source_snapshot,
        source_state_id: st.source_state_id,
        open_snapshot: st.open_snapshot,
        typed_names,
        pixel_revision: st.pixel_revision,
    };
    dto.validate()?;
    validate_documents(&dto, |key| documents.get(&key).cloned().ok_or_else(|| bad("missing encoded document key")))?;
    Ok(dto)
}

pub(crate) fn import(dto: DocStateHandoff, docs: &[Arc<Document>]) -> Result<DocState> {
    dto.validate()?;
    let resolve = |key: u64| -> Result<Arc<Document>> {
        usize::try_from(key).ok().and_then(|key| docs.get(key)).cloned().ok_or_else(|| bad("document table reference out of bounds"))
    };
    validate_documents(&dto, resolve)?;
    let doc = resolve(dto.document)?;
    let history = History::import_handoff(dto.history, doc.clone(), resolve).map_err(|e| bad(e.to_string()))?;
    let snapshots = dto
        .snapshots
        .into_iter()
        .map(|s| Ok(history_cmds::Snapshot { id: s.id, name: s.name, doc: resolve(s.document)?, layers: s.layers }))
        .collect::<Result<_>>()?;
    Ok(DocState {
        inputs: DocStateInputs { doc, active_layer: dto.layers.active, selected_layers: dto.layers.selected },
        open_tab_id: OpenTabId::fresh(),
        selected_cache: SelectedOrder::default(),
        history,
        layer_anchor: dto.layer_anchor,
        path: dto.path,
        opened_file: None,
        source_read_only: dto.source_read_only,
        revision: dto.revision,
        saved_revision: dto.saved_revision,
        view_revision: dto.view_revision,
        last_damage: dto.last_damage,
        damage_span: dto.damage_span,
        damage_log: dto.damage_log.into(),
        coalesce: dto.coalesce,
        channel_view: dto.channel_view,
        undo_channel_views: dto.undo_channel_views,
        undo_symmetry: Vec::new(),
        isolated_layers: dto.isolated_layers,
        symmetry: None,
        fx_collapsed: dto.fx_collapsed,
        show_only: dto.show_only,
        floating: None,
        color_samplers: dto.color_samplers,
        snapshots,
        snapshots_generation: next_snapshots_generation(),
        next_snapshot: dto.next_snapshot,
        save_snapshot: dto.save_snapshot,
        source_snapshot: dto.source_snapshot,
        // The legacy codec left History in charge of the default and explicit row selections.
        source_state_id: dto.source_state_id,
        open_snapshot: dto.open_snapshot,
        typed_names: dto.typed_names.into_iter().collect(),
        pixel_revision: dto.pixel_revision,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use photocraft_doc::{Color, ColorMode, SampleType, Size};

    fn state() -> DocState {
        DocState::new(Document::with_background("open", Size::new(8, 8), ColorMode::Rgb, SampleType::U8, Color::WHITE), None)
    }

    fn capture(st: &DocState) -> (DocStateHandoff, Vec<Arc<Document>>) {
        let mut docs = Vec::<Arc<Document>>::new();
        let dto = export(st, |doc| {
            let key = match docs.iter().position(|held| Arc::ptr_eq(held, doc)) {
                Some(key) => key,
                None => {
                    docs.push(doc.clone());
                    docs.len() - 1
                }
            };
            Ok(key as u64)
        })
        .unwrap();
        (dto, docs)
    }

    #[test]
    fn full_view_metadata_and_redo_survive_without_pruning_stale_refs() {
        let mut st = state();
        let layer = st.active_layer.unwrap();
        let stale = LayerId(layer.0 + 100);
        let before = st.doc.clone();
        Arc::make_mut(st.doc_mut()).name = "edited".into();
        let target = st.layer_target();
        st.history.record("edit", before, target);
        let current = st.doc.clone();
        let undone = st.history.undo(current).unwrap().0;
        *st.doc_mut() = undone;
        st.selection_mut().extend([stale, layer]); // raw order and duplicates are meaningful inputs
        st.layer_anchor = Some(stale);
        st.path = Some("private-fixture.pcraft".into());
        st.source_read_only = true;
        st.coalesce = Some("fixture-drag".into());
        st.isolated_layers = vec![stale, layer];
        st.fx_collapsed = vec![stale];
        st.show_only = Some((layer, vec![(layer, true), (stale, false)]));
        st.color_samplers = vec![[2.25, -1.5]];
        st.typed_names.insert(stale, "Deleted named layer".into());
        st.source_snapshot = Some(0);
        st.save_snapshot = Some(0);
        st.history.set_action_brush_snapshot(0);
        st.channel_view.target = channel_cmds::ChannelTarget::Color(1);
        st.channel_view.selected_colors = vec![1];
        st.channel_view.color_hidden = vec![false, true, false];
        st.undo_channel_views.push((0, 1, channel_cmds::ChannelView::default()));
        st.bump_view_revision(false);
        st.pixel_revision = 1;
        let (dto, docs) = capture(&st);
        assert_eq!(dto.max_layer_id(), stale.0);
        let dto: DocStateHandoff = serde_json::from_slice(&serde_json::to_vec(&dto).unwrap()).unwrap();
        let mut restored = import(dto.clone(), &docs).unwrap();
        assert_ne!(restored.snapshots_generation(), st.snapshots_generation());
        assert_ne!(restored.open_tab_id(), st.open_tab_id());
        assert!(restored.opened_file.is_none());
        assert_eq!(capture(&restored).0, dto);
        assert_eq!(restored.selection(), st.selection());
        assert_eq!(restored.damage_since(1), st.damage_since(1));
        let current = restored.doc.clone();
        let redone = restored.history.redo(current).unwrap().0;
        assert_eq!(redone.name, "edited");
        assert!(restored.is_dirty());
    }

    #[test]
    fn legacy_history_brush_resolves_the_original_row() {
        use crate::history_source_cmds::{HistorySource, source};

        let st = state();
        assert_eq!(source(&st), Some(HistorySource::Snapshot(0)));
        let (mut dto, docs) = capture(&st);
        let current = import(dto.clone(), &docs).unwrap();
        assert_eq!(source(&current), Some(HistorySource::Snapshot(0)));

        dto.version = LEGACY_VERSION;
        assert!(import(dto.clone(), &docs).is_err());
        dto.open_snapshot = None;
        let legacy = import(dto, &docs).unwrap();
        assert_eq!(source(&legacy), Some(HistorySource::State(0)));
    }

    #[test]
    fn deleted_default_snapshot_stays_unresolved() {
        use crate::history_source_cmds::source;

        let mut st = state();
        st.snapshots_mut().clear();
        assert_eq!(source(&st), None);

        let (dto, docs) = capture(&st);
        let restored = import(dto, &docs).unwrap();
        assert_eq!(source(&restored), None);
    }

    #[test]
    fn malformed_document_snapshot_alias_and_undo_refs_are_refused() {
        let st = state();
        let (dto, docs) = capture(&st);
        let mut missing_document = dto.clone();
        missing_document.snapshots[0].document = u64::MAX;
        let mut missing_alias = dto.clone();
        missing_alias.history.brush_source_snapshot = Some(1);
        let mut invalid_undo = dto;
        invalid_undo.undo_channel_views.push((0, invalid_undo.history.next_id, channel_cmds::ChannelView::default()));
        for malformed in [missing_document, missing_alias, invalid_undo] {
            assert!(import(malformed, &docs).is_err());
        }
        assert!(st.history.row_ids().next().is_some());
    }
}
