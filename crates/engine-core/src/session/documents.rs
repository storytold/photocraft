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

/// One opening of a document id ([`Session::instance_of`]): an id that closed and opened again is another one.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct DocInstance(u64);

/// The order of use as [`Session::use_order`] took it.
#[derive(Clone)]
pub struct UseOrder {
    order: Vec<(photocraft_doc::DocId, DocInstance)>,
    /// The document that was active then without counting as used: a run was visiting it.
    uncounted: Option<(photocraft_doc::DocId, DocInstance)>,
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

    /// IDs of the documents still open, in the order they opened. A member of a set opened together, or a
    /// replacement for another document, takes its place through [`Self::move_in_opening_order`]. Moving tabs does
    /// not change this order.
    pub fn document_opening_order(&self) -> &[photocraft_doc::DocId] {
        &self.open_document_order
    }

    /// Changes whenever a document is opened, closed, renamed or moved to another position, in the tabs or in the opening order.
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

    /// The admission serial of the open document `id`: differs between two documents that had the
    /// same ID one after the other. `None` when no open document has it.
    pub fn document_serial(&self, id: photocraft_doc::DocId) -> Option<u64> {
        self.open_serials.get(&id).copied()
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
            self.note_used();
        }
    }

    /// Move the active document to the recent end of the order of use.
    fn note_used(&mut self) {
        self.provisional_use = None;
        if let Some(id) = self.active().map(|st| st.doc.id) {
            self.used_order.retain(|&used| used != id);
            self.used_order.push(id);
        }
    }

    /// The order of use, for a caller that makes another document active for its own work and then goes back:
    /// [`Self::restore_use_order`] undoes what the visit recorded.
    pub fn use_order(&self) -> UseOrder {
        let instance = |id: photocraft_doc::DocId| self.document_instances.get(&id).map(|&instance| (id, instance));
        let uncounted = self.visited_active().and_then(instance);
        UseOrder { order: self.used_order.iter().filter_map(|&id| instance(id)).collect(), uncounted }
    }

    /// The opening of the open document `id`, for [`Self::note_replaced`].
    pub fn instance_of(&self, id: photocraft_doc::DocId) -> Option<DocInstance> {
        self.document_instances.get(&id).copied()
    }

    /// The document `old` was closed and `new` opened in its place under another id. An order of use taken
    /// while `old` was open ([`Self::use_order`]) gives `new` the place `old` had in it, instead of
    /// counting `new` as opened since.
    pub fn note_replaced(&mut self, old: DocInstance, new: photocraft_doc::DocId) {
        let Some(&new_instance) = self.document_instances.get(&new) else { return };
        self.replaced_documents.push((old, new_instance));
        // A replacement is only followed to a document that is still open, or on to its own replacement.
        loop {
            let before = self.replaced_documents.len();
            let kept: Vec<_> = self
                .replaced_documents
                .iter()
                .copied()
                .filter(|(_, to)| self.document_instances.values().any(|open| open == to) || self.replaced_documents.iter().any(|(from, _)| from == to))
                .collect();
            self.replaced_documents = kept;
            if self.replaced_documents.len() == before {
                break;
            }
        }
    }

    /// The document an entry of a saved order stands for now: itself while that opening is still open, the
    /// document that replaced it, or none.
    fn current_of(&self, id: photocraft_doc::DocId, instance: DocInstance) -> Option<photocraft_doc::DocId> {
        if self.document_instances.get(&id) == Some(&instance) {
            return Some(id);
        }
        let mut at = instance;
        for _ in 0..=self.replaced_documents.len() {
            at = self.replaced_documents.iter().find(|(from, _)| *from == at)?.1;
            if let Some((&id, _)) = self.document_instances.iter().find(|(_, open)| **open == at) {
                return Some(id);
            }
        }
        None
    }

    /// Put back an order taken with [`Self::use_order`], once the caller's own document is active again.
    /// Documents opened in between stay in the order, as used after the ones it holds. A document that was
    /// only being visited when the order was taken still does not count.
    pub fn restore_use_order(&mut self, used: UseOrder) {
        let uncounted = used.uncounted.and_then(|(id, instance)| self.current_of(id, instance));
        self.keep_use_order(used);
        if self.active().map(|st| st.doc.id) != uncounted {
            self.note_used();
        }
    }

    /// [`Self::restore_use_order`] while the visited document stays active: it does not count as used.
    pub(crate) fn keep_use_order(&mut self, used: UseOrder) {
        self.provisional_use = None;
        let mut order: Vec<photocraft_doc::DocId> = Vec::new();
        for (id, instance) in used.order {
            if let Some(id) = self.current_of(id, instance)
                && !order.contains(&id)
            {
                order.push(id);
            }
        }
        let opened: Vec<_> = self.used_order.iter().copied().filter(|id| !order.contains(id)).collect();
        order.extend(opened);
        self.used_order = order;
        self.used_order.retain(|&id| self.docs.iter().any(|st| st.doc.id == id));
    }

    /// Make document `index` active for a run that may wait on the user, without counting it as used. What the
    /// user activates meanwhile counts as usual. End the run with [`Self::return_from_visits`].
    pub fn visit(&mut self, index: usize) -> bool {
        let used = self.use_order();
        let found = self.set_active(index);
        self.keep_use_order(used);
        found
    }

    /// The active document when another run is visiting it, so that it does not count as used: `None` when the
    /// active document counts. A run that starts then passes it to [`Self::return_from_visits`].
    pub fn visited_active(&self) -> Option<photocraft_doc::DocId> {
        self.active().map(|st| st.doc.id).filter(|id| self.used_order.last() != Some(id))
    }

    /// End a run of visits: make `previous` active again, or, once it has closed, the document used most
    /// recently. The document the run visited last does not count as used. `previous` was only being visited by
    /// another run when this one started when it is `visited` ([`Self::visited_active`]): it stays uncounted.
    pub fn return_from_visits(&mut self, previous: Option<photocraft_doc::DocId>, visited: Option<photocraft_doc::DocId>) {
        let position = |id: photocraft_doc::DocId| self.docs.iter().position(|st| st.doc.id == id);
        let back = previous.and_then(position).or_else(|| self.used_order.iter().rev().find_map(|&id| position(id)));
        if let Some(index) = back {
            let used = self.use_order();
            self.set_active(index);
            if visited.is_some_and(|id| self.docs[index].doc.id == id) {
                self.keep_use_order(used);
            } else {
                // Also when the run's last visit was to this document, which `set_active` then does not count.
                self.note_used();
            }
        }
    }

    /// For a caller that closed the document `closed` and is about to make `next` active right after: when that close
    /// picked the neighbouring tab of a floating window or pane ([`Self::set_neighbour_close_documents`]), the pick was
    /// a stop-gap, so it does not count as used. It counts when it is `next`. Does nothing for a pick made by the close
    /// of another document, or once anything else changed the active document or the order of use since the close. A
    /// caller that closed no document has no stop-gap to discard and does not call this.
    pub fn discard_provisional_use(&mut self, closed: photocraft_doc::DocId, next: photocraft_doc::DocId) {
        let Some((_, picked, order)) = self.provisional_use.take_if(|(by, ..)| *by == closed) else { return };
        if picked != next && self.active().map(|st| st.doc.id) == Some(picked) {
            self.used_order = order;
            self.used_order.retain(|&id| self.docs.iter().any(|st| st.doc.id == id));
        }
    }

    /// The documents whose close keeps the neighbouring-tab choice in place of the order of use.
    pub fn set_neighbour_close_documents(&mut self, documents: Vec<photocraft_doc::DocId>) {
        self.neighbour_close_documents = documents;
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
            // A mask target of the layer before goes, as with `select_layer`.
            channel_cmds::fix_view(st);
            st.bump_selection_revision();
        }
        self.note_layer_change(before);
        self.note_left_over_mask_target();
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
    pub fn set_sampler_map(&mut self, a: photocraft_geom::Affine) {
        self.set_canvas_map(a, a);
    }

    /// [`set_sampler_map`](Self::set_sampler_map) for an edit whose sampler map differs from its
    /// geometry map (a flip or rotation maps pixel centres): `geometry` moves the painting symmetry.
    pub(crate) fn set_canvas_map(&mut self, geometry: photocraft_geom::Affine, samplers: photocraft_geom::Affine) {
        self.sampler_map = Some(samplers);
        self.symmetry_map = Some(geometry);
    }

    /// The next [`Session::edit`] makes the canvas change `step`: the document's before image takes it along
    /// ([`crate::DocState::before_image`]). Cleared by the edit it is set for.
    pub(crate) fn set_canvas_step(&mut self, step: crate::before_image_cmds::CanvasStep) {
        self.canvas_step = Some(step);
    }

    pub fn sync_tools_mask_target(&mut self) {
        let mask = self.active().is_some_and(|st| st.channel_view.target == crate::channel_cmds::ChannelTarget::LayerMask);
        self.set_tools_mask_target(mask);
    }

    /// Synchronize the swatches with the mask target supplied by the canvas and the active document's targeted channels.
    pub fn set_tools_mask_target(&mut self, mask: bool) {
        self.tools.mask_target_left_over = false;
        self.sync_tools_swatches(mask);
    }

    fn sync_tools_swatches(&mut self, mask: bool) {
        let alpha = self.active().is_some_and(|st| st.channel_view.targets_alpha_swatches(&st.doc));
        let several = !mask && self.active().is_some_and(|st| st.channel_view.several_inks(&st.doc));
        self.tools.target_mask_with_alpha(mask, alpha);
        self.tools.several_channels(several);
    }

    /// Note a mask target ([`ToolState::mask_targeted`](crate::ToolState::mask_targeted)) that stayed on while the
    /// active layer has no mask: it was left by another layer or by a deleted or applied mask, and names no later mask
    /// until one is targeted again ([`Self::set_tools_mask_target`]). The swatches stay as they are.
    pub(crate) fn note_left_over_mask_target(&mut self) {
        if self.tools.mask_targeted && self.active().is_some_and(|st| st.active_layer.and_then(|id| st.doc.layer(id)).is_none_or(|l| l.mask.is_none())) {
            self.tools.mask_target_left_over = true;
        }
    }

    /// Whether the tools' mask target names the active layer's mask ([`Self::note_left_over_mask_target`]).
    pub(crate) fn tools_target_layer_mask(&self) -> bool {
        self.tools.mask_targeted && !self.tools.mask_target_left_over
    }

    /// Refresh the underlying alpha-channel swatches, then show the independent Quick Mask pair
    /// while Quick Mask is active ([`ToolState::quick_mask`](crate::ToolState::quick_mask)).
    pub fn sync_tools_quick_mask(&mut self) {
        self.sync_tools_swatches(self.tools.mask_targeted);
        self.note_left_over_mask_target();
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

    /// Move the open document `id` to position `to` (clamped to the last) of the opening order, for a document whose
    /// place is known better than by when its load finished: a file of a set opened together, or a replacement for
    /// another document. Tabs stay where they are, as [`Self::move_document`] leaves this order alone.
    pub fn move_in_opening_order(&mut self, id: photocraft_doc::DocId, to: usize) {
        let Some(from) = self.open_document_order.iter().position(|&open| open == id) else { return };
        // The Window menu numbers the documents in this order.
        if move_item(&mut self.open_document_order, from, to).is_some_and(|to| to != from) {
            self.documents_generation = self.documents_generation.wrapping_add(1);
        }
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
        self.next_document_instance = self.next_document_instance.wrapping_add(1);
        self.document_instances.insert(st.doc.id, DocInstance(self.next_document_instance));
        self.last_open_serial += 1;
        self.open_serials.insert(st.doc.id, self.last_open_serial);
        self.docs.push(craft_tracked::Tracked::new(st));
        self.documents_generation = self.documents_generation.wrapping_add(1);
        let i = self.docs.len() - 1;
        self.active = Some(i);
        // Its linked files that changed while it was closed make their layers out of date (#18180).
        crate::link_watch::note_opened(self, i);
        self.note_active_change();
        // A new document opens outside Quick Mask (#17490), and its own target decides the pair (#28469).
        self.sync_tools_mask_target();
        self.sync_tools_quick_mask();
        i
    }

    /// [`Self::add_document`] for a document a command made (a merge, a stack, a copy): no file holds it, so it counts
    /// as unsaved. Closing it asks, and crash recovery keeps it.
    pub(crate) fn add_unsaved_document(&mut self, doc: Document) -> usize {
        let i = self.add_document(doc, None);
        if let Some(st) = self.docs.get_mut(i) {
            st.saved_revision = 0;
        }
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

    /// Keeps the identity of the file an open's import decoded, until the shell takes it
    /// ([`Self::take_source_file`]); returns its id. The shell takes one for every open result that names it, so only
    /// the newest few are kept: an open result that is never handled cannot grow the list.
    pub(crate) fn keep_source_file(&mut self, identity: photocraft_io::FileIdentity) -> u64 {
        const KEPT: usize = 64;
        self.next_source_file = self.next_source_file.wrapping_add(1);
        if self.source_files.len() >= KEPT {
            self.source_files.remove(0);
        }
        self.source_files.push((self.next_source_file, identity));
        self.next_source_file
    }

    /// Takes the identity [`Self::keep_source_file`] kept under `id`; `None` when it is not there (already taken).
    pub fn take_source_file(&mut self, id: u64) -> Option<photocraft_io::FileIdentity> {
        let i = self.source_files.iter().position(|(kept, _)| *kept == id)?;
        Some(self.source_files.remove(i).1)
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

    /// Records the file the embedded `bytes` of `contents` in `doc` came from
    /// ([`Session::smart_origins`]). Entries whose bytes nothing holds any more can never match
    /// again and are dropped.
    pub(crate) fn note_smart_origin(
        &mut self,
        doc: photocraft_doc::DocId,
        contents: photocraft_doc::SmartContentsId,
        origin: String,
        bytes: &std::sync::Arc<Vec<u8>>,
    ) {
        let bytes = std::sync::Arc::downgrade(bytes);
        self.smart_origins.retain(|(d, c, _, b)| b.strong_count() > 0 && !((*d, *c) == (doc, contents) && b.ptr_eq(&bytes)));
        self.smart_origins.push((doc, contents, origin, bytes));
    }

    /// The file `contents` in `doc` came from, while it still holds the `bytes` that was recorded for.
    pub(crate) fn smart_origin(
        &self,
        doc: photocraft_doc::DocId,
        contents: photocraft_doc::SmartContentsId,
        bytes: &std::sync::Arc<Vec<u8>>,
    ) -> Option<String> {
        let held = std::sync::Arc::as_ptr(bytes);
        self.smart_origins.iter().find(|(d, c, _, b)| (*d, *c) == (doc, contents) && std::ptr::eq(b.as_ptr(), held)).map(|(_, _, origin, _)| origin.clone())
    }

    /// Takes `doc`'s smart object origins ([`Session::smart_origins`]), for a shell that holds the document back from
    /// opening: they are given back with [`Session::give_smart_origins`], or dropped with the document.
    pub fn take_smart_origins(&mut self, doc: photocraft_doc::DocId) -> Vec<crate::state::SmartOrigin> {
        let (taken, kept) = std::mem::take(&mut self.smart_origins).into_iter().partition(|(id, ..)| *id == doc);
        self.smart_origins = kept;
        taken
    }

    /// Gives origins taken with [`Session::take_smart_origins`] back to their document, admitted as `doc`.
    pub fn give_smart_origins(&mut self, doc: photocraft_doc::DocId, origins: Vec<crate::state::SmartOrigin>) {
        self.smart_origins.extend(origins.into_iter().map(|(_, contents, origin, bytes)| (doc, contents, origin, bytes)));
    }

    /// The document [`Self::close`] leaves active when it closes document `index`: the active one when another closes;
    /// when the active one closes, the one used most recently, or the tab that takes its place (the last tab when it
    /// was the last) for a document whose close keeps the neighbouring tab ([`Self::set_neighbour_close_documents`]) or
    /// when no other has been used. `None` when no other document is open or there is no document `index`.
    pub fn active_after_closing(&self, index: usize) -> Option<photocraft_doc::DocId> {
        let closed = self.docs.get(index)?.doc.id;
        let rest: Vec<photocraft_doc::DocId> = self.docs.iter().map(|st| st.doc.id).filter(|&id| id != closed).collect();
        if let Some(active) = self.active.filter(|&active| active != index) {
            return self.docs.get(active).map(|st| st.doc.id);
        }
        let recent = if self.neighbour_close_documents.contains(&closed) { None } else { self.used_order.iter().rev().copied().find(|id| rest.contains(id)) };
        recent.or_else(|| rest.get(index.min(rest.len().checked_sub(1)?)).copied())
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
            if self.link_out_of_date.iter().any(|(d, _)| *d == id.0) {
                self.link_out_of_date.retain(|(d, _)| *d != id.0);
            }
            self.link_scan = None;
            self.smart_origins.retain(|(doc, _, _, _)| *doc != id);
            // A file keeps the id of its document, so it would open locked again (#30832).
            if self.file_menu.slices_locked.contains(&id) {
                self.file_menu.slices_locked.retain(|locked| *locked != id);
            }
        }
        let next = self.active_after_closing(index);
        let d = self.docs.remove(index).into_inner();
        self.release_image_processor_raw_preview(d.doc.id);
        self.pcraft_caches.remove(&d.doc.id);
        self.document_instances.remove(&d.doc.id);
        self.open_serials.remove(&d.doc.id);
        self.documents_generation = self.documents_generation.wrapping_add(1);
        self.open_document_order.retain(|&id| id != d.doc.id);
        self.used_order.retain(|&id| id != d.doc.id);
        let neighbour = self.neighbour_close_documents.contains(&d.doc.id);
        let stop_gap = neighbour && self.active == Some(index);
        let order_before = stop_gap.then(|| self.used_order.clone());
        self.active = next.and_then(|id| self.docs.iter().position(|st| st.doc.id == id));
        self.note_active_change();
        self.provisional_use = order_before.zip(self.active().map(|st| st.doc.id)).map(|(order, picked)| (d.doc.id, picked, order));
        // The swatches follow the document now active, in or out of Quick Mask (#17490), and by its own target (#28469).
        self.sync_tools_mask_target();
        self.sync_tools_quick_mask();
        Some(d)
    }
}

/// Closed documents still being freed on the release thread ([`Session::close_and_release`]).
static RELEASING: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// One document counted in [`RELEASING`] until this is dropped.
#[cfg(not(target_arch = "wasm32"))]
struct Releasing;

#[cfg(not(target_arch = "wasm32"))]
impl Drop for Releasing {
    fn drop(&mut self) {
        RELEASING.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
    }
}

impl Session {
    /// How many closed documents are still being freed off the calling thread
    /// ([`Session::close_and_release`]): tests wait for none before checking the scratch pool.
    pub fn documents_being_released() -> usize {
        RELEASING.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// Close document `index` as [`Session::close`] does, and free it off the UI thread. A
    /// gigapixel document and its history are millions of tiles: dropping them where the command
    /// ran took over a second, long enough for a Wayland compositor to drop the window. Returns
    /// whether there was such a document.
    pub fn close_and_release(&mut self, index: usize) -> bool {
        let Some(closed) = self.close(index) else { return false };
        Self::release_off_thread(closed);
        true
    }

    /// Free `what` (a closed document, or what still holds one) on the release thread
    /// ([`Session::close_and_release`]), one after another with the documents closed before it.
    /// A command that closed a document hands it the snapshots it took of that document, so the
    /// release thread drops the last of them wherever it lands.
    pub(crate) fn release_off_thread<T: Send + 'static>(what: T) {
        #[cfg(not(target_arch = "wasm32"))]
        release_elsewhere(Box::new(what));
        #[cfg(target_arch = "wasm32")]
        drop(what);
    }
}

/// A closed document (or what still holds one) on its way to the release thread, counted in
/// [`RELEASING`] until freed.
#[cfg(not(target_arch = "wasm32"))]
type Closed = (Box<dyn Send>, Releasing);

/// Held by a test to keep the release thread from freeing anything until it lets go.
#[cfg(all(test, not(target_arch = "wasm32")))]
static RELEASE_GATE: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// How many release threads were started ([`release_elsewhere`]): one, unless one stopped.
#[cfg(not(target_arch = "wasm32"))]
static RELEASE_THREADS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Where closed documents go to be freed ([`release_elsewhere`]); `None` until the first close.
#[cfg(not(target_arch = "wasm32"))]
static RELEASER: std::sync::Mutex<Option<std::sync::mpsc::Sender<Closed>>> = std::sync::Mutex::new(None);

/// Free `closed` on the release thread: one thread frees closed documents one after another, so
/// closing many at once (Close All) starts no more threads than closing one. The thread starts
/// with the first close, and again if it stopped (a panic while freeing); if it can't start,
/// the document is freed here, as before.
#[cfg(not(target_arch = "wasm32"))]
fn release_elsewhere(closed: Box<dyn Send>) {
    RELEASING.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    // Counts the document back out however its release ends, a panic included.
    let item: Closed = (closed, Releasing);
    let mut releaser = RELEASER.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let item = match releaser.as_ref() {
        Some(tx) => match tx.send(item) {
            Ok(()) => return,
            // The thread stopped: its queue went with it, counted out as it dropped.
            Err(std::sync::mpsc::SendError(item)) => item,
        },
        None => item,
    };
    let (tx, rx) = std::sync::mpsc::channel::<Closed>();
    let spawned = std::thread::Builder::new().name("photocraft-close".into()).spawn(move || {
        for (closed, _releasing) in rx {
            #[cfg(test)]
            let _gate = RELEASE_GATE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            drop(closed);
            // Its tiles went back to the scratch pool as they dropped, after the command's own
            // release: give that memory back too.
            photocraft_raster::scratch::release();
        }
    });
    if spawned.is_ok() {
        RELEASE_THREADS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }
    let item = match spawned {
        Ok(_) => match tx.send(item) {
            Ok(()) => {
                *releaser = Some(tx);
                return;
            }
            Err(std::sync::mpsc::SendError(item)) => item,
        },
        Err(_) => item,
    };
    // No release thread: the document is freed here instead, as before, and counted out only
    // once its memory is back too.
    *releaser = None;
    let (closed, releasing) = item;
    drop(closed);
    photocraft_raster::scratch::release();
    drop(releasing);
}

pub(super) fn fix_active(st: &mut DocState) {
    if st.active_layer.is_none_or(|id| st.doc.layer(id).is_none()) {
        st.set_active_layer(st.doc.top_layer());
    }
    fix_selection(st);
    channel_cmds::fix_view(st);
}

#[cfg(test)]
#[path = "document_close_recent_tests.rs"]
mod document_close_recent_tests;

#[cfg(test)]
mod close_tests {
    use serde_json::json;

    /// Closing removes the document and says so; a document that isn't open is reported missing.
    #[test]
    fn closing_frees_the_document_and_reports_a_missing_one() {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 64, "height": 64})).unwrap();
        s.execute("file.new", json!({"width": 32, "height": 32})).unwrap();
        let first = std::sync::Arc::downgrade(&s.documents()[0].doc);
        assert!(s.close_and_release(0));
        assert_eq!(s.documents().len(), 1, "closed like Session::close");
        assert_eq!(s.documents()[0].doc.size.width, 32, "the other document stays");
        assert!(!s.close_and_release(5), "no such document");
        // Freed on its own thread: gone shortly after.
        let t = std::time::Instant::now();
        while first.upgrade().is_some() {
            assert!(t.elapsed() < std::time::Duration::from_secs(10), "the closed document was never freed");
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }

    /// File › Close of the active document: the command's own snapshots of it go to the release
    /// thread too, so the thread drops the last reference, not the command once it returns.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn closing_the_active_document_hands_the_commands_snapshots_to_the_release_thread() {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 64, "height": 64})).unwrap();
        let doc = std::sync::Arc::downgrade(&s.active().unwrap().doc);
        // References the open document holds itself (its state, its history).
        let held = doc.strong_count();
        let gate = super::RELEASE_GATE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        s.execute("file.close", json!({})).unwrap();
        assert!(s.documents().is_empty());
        // Nothing is freed while the gate is held: the document and the command's two snapshots
        // (the redraw's and the action recording's) all wait on the release thread.
        assert_eq!(doc.strong_count(), held + 2, "the command kept none of its snapshots");
        drop(gate);
        let t = std::time::Instant::now();
        while doc.upgrade().is_some() {
            assert!(t.elapsed() < std::time::Duration::from_secs(10), "the closed document was never freed");
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }

    /// Closing many documents at once (Close All) starts at most one release thread, however
    /// many documents it closes: they queue for the same thread.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn closing_many_documents_starts_at_most_one_release_thread() {
        let mut s = crate::session();
        let docs: Vec<_> = (0..24)
            .map(|_| {
                s.execute("file.new", json!({"width": 64, "height": 64})).unwrap();
                std::sync::Arc::downgrade(&s.documents().last().unwrap().doc)
            })
            .collect();
        let before = super::RELEASE_THREADS.load(std::sync::atomic::Ordering::SeqCst);
        s.execute("file.closeAll", json!({})).unwrap();
        assert!(s.documents().is_empty());
        let t = std::time::Instant::now();
        while docs.iter().any(|d| d.upgrade().is_some()) {
            assert!(t.elapsed() < std::time::Duration::from_secs(10), "the closed documents were never freed");
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        // Other tests close documents on the same thread meanwhile; none starts another.
        let started = super::RELEASE_THREADS.load(std::sync::atomic::Ordering::SeqCst) - before;
        assert!(started <= 1, "{started} release threads for one Close All");
    }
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
