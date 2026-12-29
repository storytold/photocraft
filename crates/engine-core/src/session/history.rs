use photocraft_ops::{DeletedRows, History, LegacyToggle};

use super::documents::fix_active;
use super::{Arc, DocState, Document, LayerId, LayerTarget, Session, channel_cmds};

/// A History call that moves to another state: given the current document, it returns the
/// document to make current and the layers it targeted ([`History::undo`] and its kin).
type HistoryMove = fn(&mut History, Arc<Document>) -> Option<(Arc<Document>, LayerTarget)>;

impl Session {
    /// Undo a document step or restore Clear History's rows and source without editing pixels.
    /// In a run started with Use Legacy Undo Shortcuts it is Step Backward, part of a run of
    /// steps the legacy ⌘Z takes back as one state change ([`Self::legacy_toggle`]).
    pub fn undo(&mut self) -> bool {
        let taken = self.step_back();
        self.note_undo_or_redo(taken);
        taken
    }

    /// The move [`Self::undo`] makes, for Step Backward, Toggle Last State and an app's own recovery that takes back a
    /// step it just made: Toggle Last State stays available after it (#29663).
    pub fn step_back(&mut self) -> bool {
        // Right after a History panel deletion, Undo takes it back (#30343).
        if self.active().is_some_and(|st| st.history.is_deleted()) {
            return self.history_move(Self::undo_delete);
        }
        let anchor = self.step_run_anchor();
        let taken = self.history_move(|s| s.undo_step(History::undo));
        self.continue_step_run(anchor, taken);
        taken
    }

    fn note_undo_or_redo(&mut self, taken: bool) {
        if taken && let Some(st) = self.active_mut() {
            st.history.note_undo_or_redo();
        }
    }

    /// Runs a history move with the layer and mask bookkeeping every move takes.
    fn history_move(&mut self, step: impl FnOnce(&mut Self) -> bool) -> bool {
        let before = self.active_layer_stamp();
        let channel_before = self.active().map(|st| st.channel_view.target);
        let taken = step(self);
        self.note_layer_change(before);
        self.sync_mask_overlays_after(taken);
        // A kept channel view brought back by the step can target or leave the layer mask: the tools' mask flag follows.
        // A step that targets the Quick Mask leaves it, as entering does: the app reads it to give up its own mask target.
        let target = self.active().map(|st| st.channel_view.target);
        let quick_mask = target == Some(channel_cmds::ChannelTarget::Composite) && self.active().is_some_and(|st| st.doc.quick_mask.is_some());
        if taken && !quick_mask && target != channel_before {
            self.sync_tools_mask_target();
        }
        taken
    }

    /// In a run started with Use Legacy Undo Shortcuts: the state a step about to be taken
    /// starts or continues a run from, the run's start or else the current state.
    fn step_run_anchor(&self) -> Option<u64> {
        if !self.prefs().legacy_undo_keys {
            return None;
        }
        let history = &self.active()?.history;
        if history.is_cleared() {
            return None;
        }
        Some(history.step_run().map_or(history.current_id(), |run| run.anchor))
    }

    /// After a step from [`Self::step_run_anchor`]: the run goes on from `anchor`.
    fn continue_step_run(&mut self, anchor: Option<u64>, taken: bool) {
        if taken
            && let Some(anchor) = anchor
            && let Some(st) = self.active_mut()
        {
            st.history.set_step_run(anchor, None);
        }
    }

    /// Edit › Undo/Redo, ⌘Z in a run started with Use Legacy Undo Shortcuts (#18435). After a
    /// step it undoes that one step and takes it off the History list, and pressed again it
    /// redoes it; it never goes further back. After a run of Step Backward / Step Forward moves
    /// it returns to the state current before the run, and pressed again to where the run stood.
    /// Undo Clear History, and a later state left by a click in the History panel, step as
    /// Toggle Last State does. No History state is recorded. Returns whether the state changed.
    pub(crate) fn legacy_toggle(&mut self) -> bool {
        let Some(st) = self.active() else { return false };
        let deleted = st.history.is_deleted();
        match st.history.legacy_toggle() {
            LegacyToggle::UndoClear if deleted => self.history_move(Self::undo_delete),
            LegacyToggle::UndoClear => self.history_move(|s| s.undo_step(History::undo)),
            LegacyToggle::Restore => self.history_move(|s| s.redo_step(History::restore_held)),
            LegacyToggle::Revert { anchor } => {
                let stood = st.history.current_id();
                self.state_change(anchor, anchor, Some(stood))
            }
            LegacyToggle::Resume { anchor, stood } => self.state_change(anchor, stood, None),
            LegacyToggle::Redo => self.history_move(|s| s.redo_step(History::redo)),
            LegacyToggle::Hold => self.history_move(|s| s.undo_step(History::hold_current)),
            LegacyToggle::Nothing => false,
        }
    }

    /// Step along the History list to the state with id `target`, then note the run of steps
    /// begun at `anchor` again, with `stood` when it reached `target` (a toggle within a run
    /// starts no new one). Returns whether the state changed.
    fn state_change(&mut self, anchor: u64, target: u64, stood: Option<u64>) -> bool {
        self.history_move(|s| {
            let mut moved = false;
            let rows = s.active().map_or(0, |st| st.history.row_ids().count());
            for _ in 0..rows {
                let Some((at, to)) = s.active().map(|st| (st.history.past_len(), st.history.row_of(target))) else { break };
                let stepped = match to.map(|to| to.cmp(&at)) {
                    Some(std::cmp::Ordering::Less) => s.undo_step(History::undo),
                    Some(std::cmp::Ordering::Greater) => s.redo_step(History::redo),
                    Some(std::cmp::Ordering::Equal) | None => break,
                };
                if !stepped {
                    break;
                }
                moved = true;
            }
            if moved && let Some(st) = s.active_mut() {
                let reached = st.history.current_id() == target;
                st.history.set_step_run(anchor, if reached { stood } else { None });
            }
            moved
        })
    }

    /// Undo of a History panel deletion (#30343): a deleted snapshot comes back where it stood, with
    /// its name and content; deleted states come back with the deleted state current (the first of
    /// them when several went), the states after it as later states.
    fn undo_delete(&mut self) -> bool {
        // A background job is computing from the current state: it must not move under it.
        if self.active_job().is_some() {
            return false;
        }
        let Some(st) = self.active_mut() else { return false };
        let Some(deleted) = st.history.take_deleted() else { return false };
        match deleted.rows {
            DeletedRows::Snapshot { index, id, name, doc, layers } => {
                let snapshots = st.snapshots_mut();
                let at = index.min(snapshots.len());
                snapshots.insert(at, crate::history_cmds::Snapshot { id, name, doc, layers });
                // The document is unchanged: a view-only change that keeps a clean document clean.
                st.bump_view_revision(st.at_saved_revision());
                // The snapshot's pixels count against the History & Cache memory budget again, which may have been
                // lowered while it was deleted.
                st.trim_history();
                true
            }
            DeletedRows::States { history, state } => {
                st.coalesce = None;
                // The held history has the same current document, with the deleted states in the list again.
                st.history.restore_deleted(*history);
                // The channel views the deleted steps kept, which the deletion joined or dropped, come back with them.
                if let Some(views) = st.deleted_channel_views.take() {
                    st.undo_channel_views = views;
                }
                st.bump_view_revision(st.at_saved_revision());
                let rows = st.history.row_ids().count();
                for _ in 0..rows {
                    let Some((at, to)) = self.active().map(|st| (st.history.past_len(), st.history.row_of(state))) else { break };
                    let stepped = match to.map(|to| to.cmp(&at)) {
                        Some(std::cmp::Ordering::Less) => self.undo_step(History::undo),
                        Some(std::cmp::Ordering::Greater) => self.redo_step(History::redo),
                        Some(std::cmp::Ordering::Equal) | None => break,
                    };
                    if !stepped {
                        break;
                    }
                }
                // A playing action's boundary has the rows back too, so its one state keeps them.
                crate::action_history::undo_history_removal(self);
                // The list holds more again: the History & Cache memory budget applies to it as it is now.
                if let Some(st) = self.active_mut() {
                    st.trim_history();
                }
                true
            }
        }
    }

    /// A history step taken outside `dispatch` brings back the Layer Mask Display Options the state
    /// had; the live ones go back into the document, so a direct save keeps them (no history step).
    fn sync_mask_overlays_after(&mut self, taken: bool) {
        if taken {
            self.sync_mask_overlays();
        }
    }

    /// Step back with `step` ([`History::undo`], or [`History::hold_current`] for legacy ⌘Z).
    fn undo_step(&mut self, step: HistoryMove) -> bool {
        // A background job is computing from the current state: it must not move under it.
        if self.active_job().is_some() {
            return false;
        }
        // Undo Clear History only restores metadata. It must not establish the new document
        // baseline that an actual edit after Clear History would create.
        if !self.active().is_some_and(|st| st.history.is_cleared()) {
            crate::actions_cmds::before_action_edit(self);
        }
        let keep_visibility = !self.visibility_undoable();
        let Some(st) = self.active_mut() else { return false };
        st.coalesce = None;
        // The step being undone: the layers whose visibility it changed get it back.
        let changed = st.history.current_visibility().to_vec();
        let left = st.history.row_id(st.history.past_len());
        let doc = st.doc.clone();
        let cleared = st.history.is_cleared();
        let samplers = if cleared { None } else { st.history.current_color_sampler_change().cloned() };
        match step(&mut st.history, doc) {
            // Undo Clear History: the list comes back, the document is the same one. Not an
            // edit: keep a clean document clean (the revision still moves for the panels).
            Some((_, layers)) if cleared => {
                restore_target(st, layers);
                st.bump_view_revision(st.at_saved_revision());
                true
            }
            Some((mut d, layers)) => {
                if let Some(change) = samplers {
                    st.step_samplers(&change, false);
                }
                // Save As changes file identity outside history, just like the saved path.
                st.keep_file_identity(&mut d);
                if keep_visibility {
                    carry_visibility(&st.doc, &mut d, &changed);
                    crate::extra_cmds::carry_renamed_visibility(st, &mut d, left, true);
                }
                // Pixels this step can have touched, so the canvas recomposites only that
                // (it recomposited everything before).
                let damage = crate::damage::step_damage(&d, &st.doc);
                let view_only = Arc::ptr_eq(&d, &st.doc);
                let before = std::mem::replace(st.doc_mut(), d);
                let keep_clean = st.keeps_clean(&before);
                restore_target(st, layers);
                channel_cmds::restore_view_after_undo(st, left);
                crate::symmetry_cmds::restore_state_symmetry(st);
                crate::extra_cmds::restore_show_only_after_undo(st, left);
                st.finish_history_move(view_only, keep_clean, damage);
                true
            }
            None => false,
        }
    }

    /// Restore the next document state and its selection/visibility bookkeeping through the ordinary history path.
    /// In a run started with Use Legacy Undo Shortcuts it is Step Forward, part of a run of steps
    /// (see [`Self::undo`]).
    pub fn redo(&mut self) -> bool {
        let taken = self.step_forward();
        self.note_undo_or_redo(taken);
        taken
    }

    /// The move [`Self::redo`] makes, for Step Forward and Toggle Last State ([`Self::step_back`]).
    pub(crate) fn step_forward(&mut self) -> bool {
        let anchor = self.step_run_anchor();
        let taken = self.history_move(|s| s.redo_step(History::redo));
        self.continue_step_run(anchor, taken);
        taken
    }

    /// Step forward with `step` ([`History::redo`], or [`History::restore_held`] for legacy ⌘Z).
    fn redo_step(&mut self, step: HistoryMove) -> bool {
        if self.active_job().is_some() {
            return false;
        }
        crate::actions_cmds::before_action_edit(self);
        let keep_visibility = !self.visibility_undoable();
        let Some(st) = self.active_mut() else { return false };
        st.coalesce = None;
        let left = st.history.row_id(st.history.past_len());
        let doc = st.doc.clone();
        match step(&mut st.history, doc) {
            Some((mut d, layers)) => {
                if let Some(change) = st.history.current_color_sampler_change().cloned() {
                    st.step_samplers(&change, true);
                }
                st.keep_file_identity(&mut d);
                if keep_visibility {
                    // The step being redone sets the visibility it changed again.
                    let changed = st.history.current_visibility().to_vec();
                    carry_visibility(&st.doc, &mut d, &changed);
                    crate::extra_cmds::carry_renamed_visibility(st, &mut d, left, false);
                }
                let damage = crate::damage::step_damage(&st.doc, &d);
                let view_only = Arc::ptr_eq(&d, &st.doc);
                let before = std::mem::replace(st.doc_mut(), d);
                let keep_clean = st.keeps_clean(&before);
                // Before `restore_target` checks the view against the redone channels.
                channel_cmds::restore_view_after_redo(st, left);
                restore_target(st, layers);
                crate::symmetry_cmds::restore_state_symmetry(st);
                crate::extra_cmds::restore_show_only_after_redo(st, left);
                st.finish_history_move(view_only, keep_clean, damage);
                true
            }
            None => false,
        }
    }
}

impl DocState {
    /// The edit that made the current state also moved Color Sampler points, `before` it, and kept every one of them: its
    /// step keeps the lists on both sides, so Undo and Redo match the canvas they restore. An edit that may drop some
    /// calls [`Self::note_dropped_samplers`].
    pub(crate) fn note_moved_samplers(&mut self, before: &[[f64; 2]]) {
        let ids = self.sampler_ids();
        self.note_dropped_samplers(before, &ids);
    }

    /// [`Self::note_moved_samplers`] for an edit that may have dropped some of the samplers `before_ids`.
    pub(crate) fn note_dropped_samplers(&mut self, before: &[[f64; 2]], before_ids: &[u32]) {
        let ids = self.sampler_ids();
        // Another sampler can stand where a dropped one stood.
        if before != self.color_samplers || before_ids != ids {
            self.history.add_current_color_samplers(photocraft_ops::ColorSamplerChange::new(before, &self.color_samplers).with_ids(before_ids, &ids));
        }
    }
}

impl Session {
    /// Replaces the active document's Color Sampler points with `points` as one history step
    /// `label`. The step keeps the lists on both sides, for Undo and Redo; no pixels change and a
    /// clean document stays clean. The points are the samplers there were, in their order, without the
    /// one at index `dropped`, and any new ones after them.
    pub fn edit_color_samplers(&mut self, label: &str, points: Vec<[f64; 2]>, dropped: Option<usize>) -> crate::Result<()> {
        crate::actions_cmds::before_action_edit(self);
        let st = self.active_mut().ok_or(crate::EngineError::NoDocument)?;
        let (before, before_ids) = (st.color_samplers.clone(), st.sampler_ids());
        let mut ids = before_ids.clone();
        if let Some(i) = dropped.filter(|i| *i < ids.len()) {
            ids.remove(i);
        }
        st.set_samplers(points, ids);
        let ids = st.sampler_ids();
        let change = photocraft_ops::ColorSamplerChange::new(&before, &st.color_samplers).with_ids(&before_ids, &ids);
        let layers = st.layer_target();
        let from = st.history.row_id(st.history.past_len());
        st.history.set_current_layers(layers.clone());
        st.history.record_with_color_samplers(label, st.doc.clone(), layers, Some(change));
        st.trim_history();
        st.coalesce = None;
        crate::symmetry_cmds::state_made(st, from, st.symmetry.clone());
        st.bump_view_revision(st.at_saved_revision());
        Ok(())
    }

    /// Take back the step a compound command just recorded, after its later part failed: the
    /// document before the command is current again, nothing is left to redo, and in non-linear
    /// history the later states that step moved stay where they were (an undo would land on the
    /// last of them). Falls back to Undo plus forgetting the redo states when the history
    /// changed since that step. Returns whether a step was taken back.
    pub fn rollback(&mut self) -> bool {
        let before = self.active_layer_stamp();
        let taken = self.rollback_step();
        self.note_layer_change(before);
        self.sync_mask_overlays_after(taken);
        taken
    }

    fn rollback_step(&mut self) -> bool {
        if self.active_job().is_some() {
            return false;
        }
        let keep_visibility = !self.visibility_undoable();
        let Some(st) = self.active_mut() else { return false };
        st.coalesce = None;
        // The step taken back (and the later states it moved, in non-linear history): the layers
        // whose visibility it changed get it back, the unrecorded changes stay, as for Undo.
        let changed = st.history.current_visibility().to_vec();
        let samplers = st.history.recorded_color_sampler_change().cloned();
        let Some((mut d, layers)) = st.history.rollback() else {
            let undone = self.undo();
            if undone && let Some(st) = self.active_mut() {
                st.history.clear_redo();
            }
            return undone;
        };
        if let Some(change) = samplers {
            st.step_samplers(&change, false);
        }
        st.keep_file_identity(&mut d);
        if keep_visibility {
            carry_visibility(&st.doc, &mut d, &changed);
        }
        let damage = crate::damage::step_damage(&d, &st.doc);
        let view_only = Arc::ptr_eq(&d, &st.doc);
        let before = std::mem::replace(st.doc_mut(), d);
        // Taking back a selection-only step keeps a clean document clean, as Undo does (#6865).
        let keep_clean = st.keeps_clean(&before);
        restore_target(st, layers);
        crate::symmetry_cmds::restore_state_symmetry(st);
        st.finish_history_move(view_only, keep_clean, damage);
        true
    }
}

/// History Options › Make Layer Visibility Changes Undoable off: showing or hiding a layer is not
/// a history state, so stepping through history must not bring the old visibility back either
/// (history states hold whole documents). Gives every layer of `to` that `from` also has the
/// visibility it has in `from`, except the `stepped` layers: a recorded step between the two
/// states changed their visibility (Apply Layer Comp, a snapshot, a visibility change recorded
/// while the option was on), so they keep the visibility `to` holds. Layers only one of them has
/// keep theirs. Copies `to` only when something differs.
pub(crate) fn carry_visibility(from: &Document, to: &mut Arc<Document>, stepped: &[LayerId]) {
    let visible: std::collections::HashMap<LayerId, bool> = from.walk().into_iter().map(|(_, _, l)| (l.id, l.visible)).collect();
    let changes: Vec<(LayerId, bool)> = to
        .walk()
        .into_iter()
        .filter(|(_, _, l)| !stepped.contains(&l.id))
        .filter_map(|(_, _, l)| visible.get(&l.id).filter(|v| **v != l.visible).map(|v| (l.id, *v)))
        .collect();
    if changes.is_empty() {
        return;
    }
    let d = Arc::make_mut(to);
    for (id, v) in changes {
        if let Some(l) = d.layer_mut(id) {
            l.visible = v;
        }
    }
}

/// The layers (in both documents) whose visibility differs between `before` and `after`: what a
/// recorded step changed, for [`photocraft_ops::History::add_current_visibility`].
pub(crate) fn visibility_changes(before: &Document, after: &Document) -> Vec<LayerId> {
    let visible: std::collections::HashMap<LayerId, bool> = before.walk().into_iter().map(|(_, _, l)| (l.id, l.visible)).collect();
    after.walk().into_iter().filter(|(_, _, l)| visible.get(&l.id).is_some_and(|v| *v != l.visible)).map(|(_, _, l)| l.id).collect()
}

/// Undo / redo: target the layers the restored state targeted, as far as they still exist.
pub(crate) fn restore_target(st: &mut DocState, layers: LayerTarget) {
    // Deselect Layers is a valid history target, not a missing layer to replace with the top
    // layer. An edit after deselection must undo back to no active or selected layers (#3042).
    if layers.active.is_none() && layers.selected.is_empty() {
        st.set_active_layer(None);
        st.layer_anchor = None;
        // Clears the selection, and drops removed layers from the isolation too (#23516).
        fix_selection(st);
        channel_cmds::fix_view(st);
        return;
    }
    if layers.active.is_some_and(|id| st.doc.layer(id).is_some()) {
        st.set_active_layer(layers.active);
        *st.selection_mut() = layers.selected;
    }
    fix_active(st);
}

/// Keep the layer selection valid after the document or the active layer changed: drop deleted
/// layers, and collapse to the active layer when a command made a non-member active. The Layers
/// panel's isolation drops removed layers' ids the same way, so it ends when its last isolated
/// layer was removed (#23516).
pub fn fix_selection(st: &mut DocState) {
    crate::select_extra_cmds::prune_isolation(st);
    let Some(active) = st.active_layer else {
        st.selection_mut().clear();
        return;
    };
    if !st.selected_layers.contains(&active) {
        *st.selection_mut() = vec![active];
    } else {
        let live: std::collections::HashSet<LayerId> = st.doc.walk().into_iter().map(|(_, _, l)| l.id).collect();
        st.selection_mut().retain(|id| live.contains(id));
        let mut seen = std::collections::HashSet::new();
        st.selection_mut().retain(|id| seen.insert(*id));
    }
    if st.layer_anchor.is_some_and(|a| !st.selected_layers.contains(&a)) {
        st.layer_anchor = Some(active);
    }
}

#[cfg(test)]
mod held_selection_tests {
    use super::{DocState, LayerTarget, restore_target};
    use photocraft_doc::{ColorMode, Document, Layer, PixelFormat, SampleType, Size};

    #[test]
    fn history_target_restoration_invalidates_held_selection() {
        let mut doc = Document::new("history", Size::new(4, 4), ColorMode::Rgb, SampleType::U8);
        let a = Layer::raster("a", PixelFormat::RGBA8);
        let b = Layer::raster("b", PixelFormat::RGBA8);
        let (a_id, b_id) = (a.id, b.id);
        doc.layers = vec![a, b].into();
        let (a, b) = (a_id, b_id);
        let mut st = DocState::new(doc, None);
        assert_eq!(st.selected_layers(), &[b]);
        restore_target(&mut st, LayerTarget { active: Some(a), selected: vec![b, a, b] });
        assert_eq!(st.selected_layers(), &[a, b]);
        restore_target(&mut st, LayerTarget::default());
        assert!(st.selected_layers().is_empty());
    }
}

#[cfg(test)]
mod color_sampler_step_tests {
    use serde_json::json;

    fn session() -> crate::Session {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 40, "height": 30})).unwrap();
        s
    }

    fn samplers(s: &crate::Session) -> Vec<[f64; 2]> {
        s.active().unwrap().color_samplers.clone()
    }

    #[test]
    fn a_grouped_action_keeps_undo_for_sampler_only_edits() {
        let mut s = session();
        s.edit_prefs(|prefs| prefs.actions.create_single_history_state = true);
        let pinned = vec![[3.5, 4.5], [8.5, 9.5]];
        crate::action_history::begin(&mut s, "Pin colors");
        s.edit_color_samplers("New Color Sampler", pinned[..1].to_vec(), None).unwrap();
        s.edit_color_samplers("New Color Sampler", pinned.clone(), None).unwrap();
        crate::action_history::finish(&mut s);

        assert_eq!(s.active().unwrap().history.undo_label(), Some("Action: Pin colors"));
        assert!(s.undo());
        assert!(samplers(&s).is_empty());
        assert!(s.redo());
        assert_eq!(samplers(&s), pinned);
    }

    /// Use Legacy Undo Shortcuts takes the step off the list and brings it back, with its samplers.
    #[test]
    fn the_legacy_toggle_takes_a_sampler_step_back_and_forth() {
        let mut s = session();
        s.edit_prefs(|prefs| prefs.legacy_undo_keys = true);
        s.edit_color_samplers("New Color Sampler", vec![[3.5, 4.5]], None).unwrap();
        assert!(s.legacy_toggle());
        assert!(samplers(&s).is_empty());
        assert!(s.legacy_toggle());
        assert_eq!(samplers(&s), [[3.5, 4.5]]);
        assert!(!s.active().unwrap().is_dirty(), "no sampler step dirties a clean document");
    }

    /// Saving changes what the file holds outside History (one image, whatever it was opened from): stepping to a state
    /// from before the save keeps that, and the saved document stays clean.
    #[test]
    fn stepping_over_a_sampler_step_after_a_save_keeps_the_document_clean() {
        let mut s = session();
        std::sync::Arc::make_mut(s.active_mut().unwrap().doc_mut()).file_encoding.source_images = Some(4);
        s.edit_color_samplers("New Color Sampler", vec![[3.5, 4.5]], None).unwrap();
        s.active_mut().unwrap().saved_to("saved.gif".into());
        for step in [crate::Session::undo, crate::Session::redo] {
            assert!(step(&mut s));
            let st = s.active().unwrap();
            assert!(!st.is_dirty());
            assert_eq!(st.doc.file_encoding.source_images, None);
        }
    }

    /// A click on a History row goes to that state's samplers, over any number of steps, and leaves a saved document clean
    /// when it crosses only sampler steps.
    #[test]
    fn selecting_a_state_brings_its_samplers_back() {
        let mut s = session();
        std::sync::Arc::make_mut(s.active_mut().unwrap().doc_mut()).file_encoding.source_images = Some(4);
        let first = s.active().unwrap().history.past_len();
        s.edit_color_samplers("New Color Sampler", vec![[3.5, 4.5]], None).unwrap();
        s.edit_color_samplers("New Color Sampler", vec![[3.5, 4.5], [8.5, 9.5]], None).unwrap();
        s.active_mut().unwrap().saved_to("saved.gif".into());
        for (state, count) in [(first, 0), (first + 2, 2), (first + 1, 1)] {
            s.execute("history.selectState", json!({"state": state})).unwrap();
            assert_eq!(samplers(&s).len(), count);
            let st = s.active().unwrap();
            assert!(!st.is_dirty());
            assert_eq!(st.doc.file_encoding.source_images, None, "one image since the save");
        }
        s.execute("image.canvasSize", json!({"width": 50, "height": 40, "anchor": "bottomRight"})).unwrap();
        let moved = samplers(&s);
        s.execute("history.selectState", json!({"state": first})).unwrap();
        s.execute("history.selectState", json!({"state": first + 2})).unwrap();
        assert_eq!(samplers(&s), moved, "the canvas-size step moved the point");
    }

    #[test]
    fn deleting_a_sampler_step_after_a_save_keeps_the_document_clean() {
        let mut s = session();
        s.execute("history.options", json!({"allowNonLinearHistory": true})).unwrap();
        std::sync::Arc::make_mut(s.active_mut().unwrap().doc_mut()).file_encoding.source_images = Some(4);
        s.edit_color_samplers("New Color Sampler", vec![[3.5, 4.5]], None).unwrap();
        s.active_mut().unwrap().saved_to("saved.gif".into());
        let current = s.active().unwrap().history.past_len();
        s.execute("history.deleteState", json!({"state": current})).unwrap();
        assert!(samplers(&s).is_empty());
        assert!(!s.active().unwrap().is_dirty());
    }

    /// Deleting the current state in non-linear history steps back to the one before it, with the painting symmetry
    /// that state keeps, as Undo does: for a sampler step (one shared document) and for an edit of the document.
    #[test]
    fn deleting_the_current_state_brings_the_symmetry_before_it_back() {
        for sampler_step in [true, false] {
            let mut s = session();
            s.execute("history.options", json!({"allowNonLinearHistory": true})).unwrap();
            s.execute("paint.setSymmetry", json!({"mode": "vertical"})).unwrap();
            let vertical = s.active().unwrap().symmetry.clone();
            if sampler_step {
                s.edit_color_samplers("New Color Sampler", vec![[3.5, 4.5]], None).unwrap();
            } else {
                s.execute("layer.new.layer", json!({})).unwrap();
            }
            s.execute("paint.setSymmetry", json!({"mode": "horizontal"})).unwrap();
            assert_ne!(s.active().unwrap().symmetry, vertical);
            let current = s.active().unwrap().history.past_len();
            s.execute("history.deleteState", json!({"state": current})).unwrap();
            assert!(samplers(&s).is_empty());
            assert_eq!(s.active().unwrap().symmetry, vertical, "sampler step: {sampler_step}");
        }
    }
}
