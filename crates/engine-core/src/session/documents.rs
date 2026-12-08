use crate::{EngineError, Result};

use super::history::fix_selection;
use super::{DocState, Document, LayerId, Session, channel_cmds};

/// Move item `i` of `v` to position `to`, clamped to the end. Returns where it went; `None` when
/// `i` is out of range.
pub fn move_item<T>(v: &mut Vec<T>, i: usize, to: usize) -> Option<usize> {
    if i >= v.len() {
        return None;
    }
    let x = v.remove(i);
    let to = to.min(v.len());
    v.insert(to, x);
    Some(to)
}

impl Session {
    /// A session on the process's command registry. It installs nothing itself: the process
    /// installs the commands first (`photocraft_engine::Session::new()`, or an engine crate's
    /// `install()` or `session()`), and scratch sessions inside commands use that install.
    pub fn new() -> Self {
        Self::default()
    }

    pub fn documents(&self) -> &[craft_tracked::Tracked<DocState>] {
        &self.docs
    }

    /// IDs of the documents still open, in the order they opened. Moving tabs does not change this order.
    pub fn document_opening_order(&self) -> &[photocraft_doc::DocId] {
        &self.open_document_order
    }

    /// Changes whenever a document is opened, closed, renamed or moved to another position.
    pub fn documents_generation(&self) -> u64 {
        self.documents_generation
    }

    pub fn active_index(&self) -> Option<usize> {
        self.active
    }

    pub fn active(&self) -> Option<&DocState> {
        self.active_tracked().map(|st| &**st)
    }

    /// The active document as the session tracks it, for views that key on its revision.
    pub fn active_tracked(&self) -> Option<&craft_tracked::Tracked<DocState>> {
        self.active.and_then(|i| self.docs.get(i))
    }

    /// The active document to change: the borrow moves its `Tracked` revision, so a caller that may write nothing
    /// reads through [`Self::active`] first.
    pub fn active_mut(&mut self) -> Option<&mut DocState> {
        self.active.and_then(|i| self.docs.get_mut(i)).map(|st| &mut **st)
    }

    /// The open document with this id as the session tracks it, active or not.
    pub fn tracked(&self, id: photocraft_doc::DocId) -> Option<&craft_tracked::Tracked<DocState>> {
        self.docs.iter().find(|d| d.doc.id == id)
    }

    /// The native save cache of the open document `id`, which its save workers share.
    pub fn pcraft_cache(&self, id: photocraft_doc::DocId) -> Option<&photocraft_io::PcraftExportCache> {
        self.pcraft_caches.get(&id)
    }

    /// Completes a successful save of the active document: the file becomes its path and names it, and its revision is
    /// the saved one. File identity is not a history step; callers finish the write first and don't call this for a
    /// copy or export.
    pub fn saved_to(&mut self, path: String) {
        let renamed = self.active_mut().is_some_and(|st| st.saved_to(path));
        if renamed {
            self.documents_generation = self.documents_generation.wrapping_add(1);
        }
    }

    /// The open document with this id, active or not.
    pub fn document_mut(&mut self, id: photocraft_doc::DocId) -> Option<&mut DocState> {
        self.docs.iter_mut().find(|d| d.doc.id == id).map(|st| &mut **st)
    }

    /// Monotonic active-document generation. It changes when a different document becomes
    /// active, including a switch away and back between two observations; equal values therefore
    /// mean the document was not switched in between.
    pub fn active_generation(&self) -> u64 {
        self.active_generation
    }

    /// Change marker: advances at least once whenever the active document or layer changes through
    /// the `Session` API (see the field). Compare two readings for equality to know whether anything
    /// changed in between; it is not an exact count of operations. A direct write to
    /// `DocState::active_layer` through `active_mut()` bypasses it.
    pub fn active_layer_changes(&self) -> u64 {
        self.active_layer_changes
    }

    /// Bump [`Self::active_generation`] when the active document id changed. Call after every
    /// assignment to `self.active`.
    pub(crate) fn note_active_change(&mut self) {
        let id = self.active().map(|st| st.doc.id);
        if id != self.active_doc_for_generation {
            self.end_find_round();
            self.active_layer_changes = self.active_layer_changes.wrapping_add(1);
            self.active_doc_for_generation = id;
            self.active_generation = self.active_generation.wrapping_add(1);
        }
    }

    /// The active document and its active layer, for [`Self::note_layer_change`].
    pub(crate) fn active_layer_stamp(&self) -> Option<(photocraft_doc::DocId, Option<LayerId>)> {
        self.active().map(|st| (st.doc.id, st.active_layer))
    }

    /// Count a change of the active document or layer since `before` (from
    /// [`Self::active_layer_stamp`]). Every path that can change either calls this after it.
    pub(crate) fn note_layer_change(&mut self, before: Option<(photocraft_doc::DocId, Option<LayerId>)>) {
        if self.active_layer_stamp() != before {
            self.active_layer_changes = self.active_layer_changes.wrapping_add(1);
        }
    }

    /// Make `layer` the active document's active layer and nothing else (the selection list and
    /// anchor are left as they are), counted in [`Self::active_layer_changes`]. Like
    /// [`Self::select_layer`], not an edit.
    pub fn set_active_layer(&mut self, layer: Option<LayerId>) {
        let before = self.active_layer_stamp();
        if let Some(st) = self.active_mut()
            && st.active_layer != layer
        {
            st.set_active_layer(layer);
            st.bump_selection_revision();
        }
        self.note_layer_change(before);
    }

    pub fn set_active(&mut self, index: usize) -> bool {
        if index < self.docs.len() {
            self.active = Some(index);
            self.note_active_change();
            self.sync_tools_mask_target();
            self.sync_tools_quick_mask();
            true
        } else {
            false
        }
    }

    /// Color Sampler points dropped by the last canvas-size change (crop, Canvas Size, Image Size,
    /// rotation) since this was last called, for the status message. See [`edit`](Self::edit).
    pub fn take_samplers_removed(&mut self) -> usize {
        std::mem::take(&mut self.samplers_removed)
    }

    /// Move the Color Sampler points through `a` in the next [`Session::edit`] (crop, Canvas Size,
    /// Image Size, rotation), dropping the ones that land outside the new canvas. View state: the
    /// points stay pinned to their pixels, no history step. Cleared by the edit it is set for.
    /// The painting symmetry moves through `a` too.
    pub(crate) fn set_sampler_map(&mut self, a: photocraft_geom::Affine) {
        self.set_canvas_map(a, a);
    }

    /// [`set_sampler_map`](Self::set_sampler_map) for an edit whose sampler map differs from its
    /// geometry map (a flip or rotation maps pixel centres): `geometry` moves the painting symmetry.
    pub(crate) fn set_canvas_map(&mut self, geometry: photocraft_geom::Affine, samplers: photocraft_geom::Affine) {
        self.sampler_map = Some(samplers);
        self.symmetry_map = Some(geometry);
    }

    pub fn sync_tools_mask_target(&mut self) {
        let mask = self.active().is_some_and(|st| st.channel_view.target == crate::channel_cmds::ChannelTarget::LayerMask);
        self.set_tools_mask_target(mask);
    }

    /// Synchronize the swatches with the mask target supplied by the canvas and the active alpha channel.
    pub fn set_tools_mask_target(&mut self, mask: bool) {
        let alpha = self.active().is_some_and(|st| st.channel_view.targets_alpha_swatches(&st.doc));
        self.tools.target_mask_with_alpha(mask, alpha);
    }

    /// Refresh the underlying alpha-channel swatches, then show the independent Quick Mask pair
    /// while Quick Mask is active ([`ToolState::quick_mask`](crate::ToolState::quick_mask)).
    pub fn sync_tools_quick_mask(&mut self) {
        self.set_tools_mask_target(self.tools.mask_targeted);
        let on = self.active().is_some_and(|st| st.doc.quick_mask.is_some());
        self.tools.quick_mask(on);
    }

    /// Move the document at `from` to tab position `to` (clamped to the last), keeping the active
    /// document active. Returns its new index; `None` when `from` is out of range.
    pub fn move_document(&mut self, from: usize, to: usize) -> Option<usize> {
        let active = self.active().map(|d| d.doc.id);
        let to = move_item(&mut self.docs, from, to)?;
        // A move changes the tab indices the Window menu's document commands target (#16252).
        if to != from {
            self.documents_generation = self.documents_generation.wrapping_add(1);
        }
        self.active = active.and_then(|id| self.docs.iter().position(|d| d.doc.id == id));
        self.note_active_change();
        Some(to)
    }

    /// Resolve a Photoshop action's offset in opening order, returning its current tab index.
    /// Tab dragging changes `docs`, but must not change which document an imported action edits.
    /// Offsets wrap at either end; native zero keeps the active document.
    pub(crate) fn document_at_offset(&self, offset: i64) -> Result<usize> {
        let id = self.active().ok_or(EngineError::NoDocument)?.doc.id;
        let active = self.open_document_order.iter().position(|&open| open == id).ok_or(EngineError::NoDocument)?;
        // Widen before addition so even extreme signed offsets wrap without overflow.
        let target = (active as i128 + i128::from(offset)).rem_euclid(self.open_document_order.len() as i128) as usize;
        let id = self.open_document_order.get(target).ok_or(EngineError::NoDocument)?;
        self.docs.iter().position(|st| st.doc.id == *id).ok_or(EngineError::NoDocument)
    }

    /// A recorded index is one-based opening order, even after tabs are dragged.
    pub(crate) fn document_at_index(&self, index: u64) -> Result<usize> {
        let id = index
            .checked_sub(1)
            .and_then(|index| usize::try_from(index).ok())
            .and_then(|index| self.open_document_order.get(index))
            .ok_or_else(|| EngineError::Other(format!("no document at opening index {index}")))?;
        self.docs.iter().position(|st| st.doc.id == *id).ok_or(EngineError::NoDocument)
    }

    /// Relative opening-order distance between two open documents, for portable action steps.
    pub(crate) fn document_offset_between(&self, from: photocraft_doc::DocId, to: photocraft_doc::DocId) -> Option<i64> {
        let from = self.open_document_order.iter().position(|&id| id == from)?;
        let to = self.open_document_order.iter().position(|&id| id == to)?;
        i64::try_from(to).ok()?.checked_sub(i64::try_from(from).ok()?)
    }

    /// Add a document (from File → New, an import, etc.) and make it active.
    /// Preserve its identity unless an open document or a picked clone source reserves it.
    /// Identity-dependent callers must read the admitted document at the returned index.
    pub fn add_document(&mut self, mut doc: Document, path: Option<String>) -> usize {
        // A saved copy can reuse a closed source's persisted ID. Give the new tab another ID so
        // a closed clone source stays invalid until the user explicitly picks a new source.
        // Persisted IDs can overlap the allocator, so check every replacement too.
        while self.docs.iter().any(|st| st.doc.id == doc.id) || crate::registry::hooks().doc_id_reserved.iter().any(|reserved| reserved(self, doc.id)) {
            doc.id = photocraft_doc::DocId::fresh();
        }
        self.open_document_order.push(doc.id);
        let mut st = DocState::new(doc, path);
        // A new document, or a file without its own, takes the Layer Mask Display Options last
        // confirmed in any document.
        if !st.mask_overlay_own {
            st.mask_overlay = self.prefs.get().layer_mask_overlay.overlay();
        }
        st.history.max_states = self.prefs.get().performance.history_states.max(1) as usize;
        st.history.max_bytes = self.prefs.get().performance.history_cap_bytes();
        st.history.non_linear = self.prefs.get().history_options.allow_non_linear_history;
        // History Options › Automatically Create First Snapshot off: no snapshot of the document
        // as opened, so the History panel starts at the opening state (#2966) and the History
        // Brush's default stays the oldest state held (#12845).
        if !self.prefs.get().history_options.automatically_create_first_snapshot {
            st.snapshots_mut().clear();
            st.open_snapshot = None;
        }
        self.pcraft_caches.insert(st.doc.id, Default::default());
        self.docs.push(craft_tracked::Tracked::new(st));
        self.documents_generation = self.documents_generation.wrapping_add(1);
        let i = self.docs.len() - 1;
        self.active = Some(i);
        self.note_active_change();
        // A new document opens outside Quick Mask (#17490).
        self.sync_tools_quick_mask();
        i
    }

    /// Every open document holds its Layer Mask Display Options from now on
    /// ([`DocState::mask_overlay_own`]): before the value last confirmed changes.
    pub(crate) fn own_mask_overlays(&mut self) {
        for st in &mut self.docs {
            if !st.mask_overlay_own {
                st.mask_overlay_own = true;
            }
        }
    }

    /// Before a save: the document at `index` holds its Layer Mask Display Options from now on
    /// ([`DocState::mask_overlay_own`]) and gets them written in, so its file keeps the value it
    /// shows, as the reference application stores it in every file, also one it inherited and never
    /// set. Not a history step; the document's clean state is unchanged.
    pub fn own_mask_overlay(&mut self, index: usize) {
        let Some(st) = self.docs.get_mut(index) else { return };
        if !st.mask_overlay_own {
            st.mask_overlay_own = true;
        }
        self.sync_mask_overlays();
    }

    /// Writes the Layer Mask Display Options of each document that holds its own
    /// ([`DocState::mask_overlay_own`]) into its current document, also where undo or a history step
    /// brought back an older value, so a save keeps the live one. Runs before and after every
    /// command; a comparison per document when nothing changed.
    pub(crate) fn sync_mask_overlays(&mut self) {
        for i in 0..self.docs.len() {
            // A running job applies only to the document it started on: a write here would make it
            // discard its result (a finished save would report a failure). It syncs when it ends.
            if self.job_locks(self.docs[i].doc.id) {
                continue;
            }
            let st = &mut self.docs[i];
            let o = st.mask_overlay;
            if st.mask_overlay_own && st.doc.mask_overlay != Some(o) {
                std::sync::Arc::make_mut(st.doc_mut()).mask_overlay = Some(o);
            }
        }
    }

    /// Holds a decoded document back from opening (see `held_opens`); returns its id.
    pub(crate) fn hold_open(&mut self, doc: Document, source_read_only: bool) -> u64 {
        self.next_held_open = self.next_held_open.wrapping_add(1);
        self.held_opens.push((self.next_held_open, doc, source_read_only));
        self.next_held_open
    }

    /// Whether a document held back for its prompt already has `name`.
    pub(crate) fn held_open_named(&self, name: &str) -> bool {
        self.held_opens.iter().any(|(_, d, _)| d.name == name)
    }

    /// Takes a document a background open held back for the profile prompt: the document and
    /// whether its source is read-only. `None` when there is no such document (already taken).
    pub fn take_held_open(&mut self, id: u64) -> Option<(Document, bool)> {
        let i = self.held_opens.iter().position(|(h, _, _)| *h == id)?;
        let (_, doc, read_only) = self.held_opens.remove(i);
        Some((doc, read_only))
    }

    pub fn close(&mut self, index: usize) -> Option<DocState> {
        if index >= self.docs.len() {
            return None;
        }
        for closing in &crate::registry::hooks().document_closing {
            closing(self, index);
        }
        if let Some(id) = self.docs.get(index).map(|d| d.doc.id) {
            self.cancel_jobs_on(id);
            if self.link_missing.iter().any(|(d, _)| *d == id.0) {
                self.link_missing.retain(|(d, _)| *d != id.0);
            }
            self.link_scan = None;
        }
        let d = self.docs.remove(index).into_inner();
        self.pcraft_caches.remove(&d.doc.id);
        self.documents_generation = self.documents_generation.wrapping_add(1);
        self.open_document_order.retain(|&id| id != d.doc.id);
        self.active = if self.docs.is_empty() {
            None
        } else {
            Some(match self.active {
                Some(active) if active > index => active - 1,
                Some(active) if active < index => active,
                _ => index.min(self.docs.len() - 1),
            })
        };
        self.note_active_change();
        // The swatches follow the document now active, in or out of Quick Mask (#17490).
        self.sync_tools_quick_mask();
        Some(d)
    }
}

pub(super) fn fix_active(st: &mut DocState) {
    if st.active_layer.is_none_or(|id| st.doc.layer(id).is_none()) {
        st.set_active_layer(st.doc.top_layer());
    }
    fix_selection(st);
    channel_cmds::fix_view(st);
}

#[cfg(test)]
mod document_generation_tests {
    use photocraft_color::SampleType;
    use photocraft_doc::{ColorMode, Document};
    use photocraft_geom::Size;

    #[test]
    fn document_generation_tracks_open_and_close_but_not_selection() {
        let mut session = crate::session();
        let before = session.documents_generation();
        session.add_document(Document::new("test", Size::new(2, 2), ColorMode::Rgb, SampleType::U8), None);
        let opened = session.documents_generation();
        assert_eq!(opened, before.wrapping_add(1));
        session.set_active(0);
        assert_eq!(session.documents_generation(), opened);
        session.close(0);
        assert_eq!(session.documents_generation(), opened.wrapping_add(1));
        session.close(0);
        assert_eq!(session.documents_generation(), opened.wrapping_add(1));
    }

    /// A reorder that leaves the active document where it was still moves the generation: the Window menu's
    /// entries open other documents now (#16252).
    #[test]
    fn document_generation_moves_when_documents_are_reordered() {
        let mut session = crate::session();
        for _ in 0..3 {
            session.add_document(Document::new("test", Size::new(2, 2), ColorMode::Rgb, SampleType::U8), None);
        }
        session.set_active(0);
        let before = session.documents_generation();
        assert_eq!(session.move_document(1, 2), Some(2));
        assert_eq!(session.active_index(), Some(0), "the active document stays first");
        assert_eq!(session.documents_generation(), before.wrapping_add(1));
        let moved = session.documents_generation();
        assert_eq!(session.move_document(1, 1), Some(1));
        assert_eq!(session.documents_generation(), moved, "a move to the same place changes nothing");
    }
}
