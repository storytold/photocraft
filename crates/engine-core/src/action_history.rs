//! Consolidate document history after commands finish their own atomic transactions.
use crate::symmetry_cmds::SavedHistory;
use crate::{DocState, EngineError, Result, Session};
use photocraft_doc::{DocId, Document};
use photocraft_ops::{ColorSamplerChange, Deleted, DeletedRows, History, LayerTarget};
use std::collections::HashSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone, Debug)]
struct BeforeDocument {
    id: DocId,
    doc: Arc<Document>,
    /// The history before the action, with the symmetry its states keep, which come back with them.
    saved: SavedHistory,
    layers: LayerTarget,
    color_samplers: Vec<[f64; 2]>,
    sampler_ids: Vec<u32>,
    coalesce: Option<String>,
    saved_revision: u64,
    clean: bool,
    /// The painting symmetry in force before the action, which Undo of its one state brings back.
    symmetry: Option<crate::symmetry_cmds::PaintingSymmetry>,
    /// The channel view before the action, which Undo brings back when a step changed the colour mode.
    channel_view: crate::channel_cmds::ChannelView,
    /// The channel views kept for Undo of the states before the action. A step that runs past the history limit drops
    /// those of the states it drops, and both come back when the action becomes one state.
    undo_channel_views: Vec<(u64, u64, Option<crate::channel_cmds::ChannelView>, Vec<crate::channel_cmds::RedoView>)>,
}

impl BeforeDocument {
    /// Capture the complete document boundary, including clean state and targeted layers.
    fn capture(st: &crate::DocState) -> Self {
        Self {
            id: st.doc.id,
            doc: st.doc.clone(),
            saved: SavedHistory::of(st),
            layers: st.layer_target(),
            color_samplers: st.color_samplers.clone(),
            sampler_ids: st.sampler_ids_held(),
            coalesce: st.coalesce.clone(),
            saved_revision: st.saved_revision,
            clean: st.at_saved_revision(),
            symmetry: st.symmetry.clone(),
            channel_view: st.channel_view.clone(),
            undo_channel_views: st.undo_channel_views.clone(),
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct ActionHistory {
    pub name: String,
    external: bool,
    before: Vec<BeforeDocument>,
    /// The documents where a step of the action changed the symmetry as a history state of its
    /// own (Symmetry Off), which the action's one state then stands for even when the document
    /// stays as it was.
    symmetry_steps: Vec<DocId>,
    /// The documents whose colour mode a step of the action changed, also when a later one changed
    /// it back.
    mode_steps: Vec<DocId>,
    /// The boundaries a History panel deletion during the action changed ([`reconcile_history_removal`]), as they
    /// were before it: Undo of that deletion puts its document's back with its rows ([`undo_history_removal`], #30343).
    deleted: Vec<BeforeDocument>,
}

/// Active playback and retained dialog continuations keep their chosen history policy.
pub(crate) fn history_policy_in_use(s: &Session) -> bool {
    s.recording.playing != 0 || s.action_history.is_some() || s.paused_action_history.iter().any(|lease| lease.strong_count() != 0)
}

/// The outer play owns one lazy scope; nested plays share its document snapshots.
pub(crate) fn begin(s: &mut Session, name: &str) {
    if s.action_history.is_none() && s.prefs().actions.create_single_history_state {
        s.action_history = Some(ActionHistory {
            name: name.into(),
            external: false,
            before: Vec::new(),
            symmetry_steps: Vec::new(),
            mode_steps: Vec::new(),
            deleted: Vec::new(),
        });
    }
}

/// A step of the playing action recorded a symmetry change of the active document as a history
/// state.
pub(crate) fn note_symmetry_step(s: &mut Session) {
    let Some(id) = s.active().map(|st| st.doc.id) else { return };
    if let Some(group) = &mut s.action_history
        && !group.symmetry_steps.contains(&id)
    {
        group.symmetry_steps.push(id);
    }
}

/// A step of the playing action changed the active document's colour mode.
pub(crate) fn note_mode_step(s: &mut Session) {
    let Some(id) = s.active().map(|st| st.doc.id) else { return };
    if let Some(group) = &mut s.action_history
        && !group.mode_steps.contains(&id)
    {
        group.mode_steps.push(id);
    }
}

/// Capture each document lazily, before its first ordinary or compound edit. Commands retain
/// their own records, purge and rollback semantics until the outer action finishes.
pub(crate) fn before_edit(s: &mut Session) {
    let Some(group) = &s.action_history else { return };
    let Some(st) = s.active() else { return };
    let previous = group.before.iter().position(|before| before.id == st.doc.id);
    if previous.is_some_and(|i| !st.history.is_cleared() && !st.history.was_purged_since(&group.before[i].saved.history)) {
        return;
    }
    let before = BeforeDocument::capture(st);
    if let Some(group) = &mut s.action_history {
        // A new boundary: Undo of an earlier deletion must not put an older one back.
        group.deleted.retain(|held| held.id != before.id);
        match previous {
            Some(i) => group.before[i] = before,
            None => group.before.push(before),
        }
    }
    if let Some(st) = s.active_mut() {
        st.coalesce = None;
        st.history.begin_visibility_capture(&[]);
    }
}

/// Every document the playing action's boundary of document `id` holds: the document before the action and the
/// states of the history saved with it, and those of the boundaries kept for Undo of a History panel deletion.
/// Consolidation puts these back, so a change that is no step must be in them.
pub(crate) fn documents(s: &Session, id: DocId) -> impl Iterator<Item = &Arc<Document>> {
    s.action_history
        .iter()
        .flat_map(|group| group.before.iter().chain(&group.deleted))
        .filter(move |before| before.id == id)
        .flat_map(|before| std::iter::once(&before.doc).chain(before.saved.history.documents()))
}

/// Swaps each document of [`documents`] that `replacement` gives another for, as
/// [`photocraft_ops::History::replace_documents`] does for the history itself. A replaced boundary document no longer
/// counts as the saved one.
pub(crate) fn replace_documents(s: &mut Session, id: DocId, replacement: impl Fn(&Arc<Document>) -> Option<Arc<Document>>) {
    let Some(group) = &mut s.action_history else { return };
    // The boundaries kept for Undo of a deletion hold documents of their own.
    for before in group.before.iter_mut().chain(&mut group.deleted).filter(|before| before.id == id) {
        if let Some(new) = replacement(&before.doc) {
            before.doc = new;
            // The file on disk still has the document as it was, so the rewritten boundary is not what was saved: the
            // action finishing with a document equal to it must not mark the document saved.
            before.clean = false;
        }
        before.saved.history.replace_documents(&replacement);
    }
}

/// Rows visible just before the user deletes history, distinct from internal compound purges.
pub(crate) fn history_rows(s: &Session) -> Vec<u64> {
    if s.action_history.is_none() {
        return Vec::new();
    }
    let Some(st) = s.active() else { return Vec::new() };
    st.history.row_ids().collect()
}

/// Apply only the user's actual row removals to the existing action boundary immediately.
pub(crate) fn reconcile_history_removal(s: &mut Session, rows: &[u64]) {
    let Some(id) = s.active().map(|st| st.doc.id) else { return };
    let Some(group) = &mut s.action_history else { return };
    // Only the latest deletion of a document can be undone.
    group.deleted.retain(|held| held.id != id);
    let Some(st) = s.active() else { return };
    let Some(group) = &s.action_history else { return };
    let Some(index) = group.before.iter().position(|before| before.id == st.doc.id) else { return };
    let prior = &group.before[index].saved.history;
    let after: HashSet<_> = st.history.row_ids().collect();
    let baseline: HashSet<_> = prior.row_ids().collect();
    let removed: Vec<_> = rows.iter().copied().filter(|id| !after.contains(id) && baseline.contains(id)).collect();
    if removed.is_empty() {
        return;
    }
    // Undo of this deletion puts the boundary back as it is now.
    let held = group.before[index].clone();
    if let Some(group) = &mut s.action_history {
        group.deleted.push(held);
    }
    let Some(st) = s.active() else { return };
    let non_linear = st.history.non_linear;
    let Some(group) = &s.action_history else { return };
    let prior = &group.before[index].saved.history;
    if prior.row_id(prior.past_len()).is_some_and(|id| removed.contains(&id)) {
        // The original pixels themselves were deleted. Only the post-delete document may
        // start a later grouped suffix; its accumulator excludes edits before that boundary.
        let mut before = BeforeDocument::capture(st);
        before.saved.history.end_visibility_capture();
        if let Some(group) = &mut s.action_history {
            group.before[index] = before;
        }
        if let Some(st) = s.active_mut() {
            st.coalesce = None;
            st.history.begin_visibility_capture(&[]);
        }
    } else if let Some(group) = &mut s.action_history {
        let before = &mut group.before[index];
        let history = &mut before.saved.history;
        for id in removed {
            let Some(row) = history.row_of(id) else { continue };
            if non_linear {
                // The deletion joined the channel views of the steps beside the state in the document's own list; the
                // boundary's list, which the action puts back when it finishes, gets the same join.
                let [above, below] = [row.checked_sub(1), row.checked_add(1)].map(|beside| beside.and_then(|beside| history.row_id(beside)));
                crate::channel_cmds::join_kept_views(&mut before.undo_channel_views, |made| made == id, (above, below));
            }
            let current = history.past_len();
            if row < current {
                history.remove(row);
            } else if row > current {
                history.remove_later(row - current - 1);
            }
        }
    }
}

/// Undo of a History panel deletion during the action ([`crate::Session::step_back`], #30343) put the deleted rows back:
/// the boundary of the active document is again the one before that deletion.
pub(crate) fn undo_history_removal(s: &mut Session) {
    let Some(id) = s.active().map(|st| st.doc.id) else { return };
    let Some(group) = &mut s.action_history else { return };
    let Some(at) = group.deleted.iter().position(|held| held.id == id) else { return };
    let held = group.deleted.remove(at);
    if let Some(before) = group.before.iter_mut().find(|before| before.id == id) {
        *before = held;
    }
}

/// Drops the boundaries kept for Undo of a History panel deletion ([`reconcile_history_removal`]) whose document no
/// longer holds that deletion: Edit › Purge › Undo, or another change to the list, forgot it, so Undo can't use them.
pub(crate) fn forget_released_deletions(s: &mut Session) {
    let Some(group) = &s.action_history else { return };
    if group.deleted.is_empty() {
        return;
    }
    let held: Vec<DocId> = s
        .docs
        .iter()
        .filter(|st| matches!(st.history.deleted().map(|d| &d.rows), Some(photocraft_ops::DeletedRows::States { .. })))
        .map(|st| st.doc.id)
        .collect();
    if let Some(group) = &mut s.action_history {
        group.deleted.retain(|before| held.contains(&before.id));
    }
}

/// Both lists hold the same History panel deletion: the same deleted states, or the same deleted snapshot as it was when
/// deleted (a snapshot deleted, brought back, renamed and deleted again is another deletion, with its new name).
fn same_deletion(a: Option<&photocraft_ops::Deleted>, b: Option<&photocraft_ops::Deleted>) -> bool {
    use photocraft_ops::DeletedRows::{Snapshot, States};
    match (a.map(|d| &d.rows), b.map(|d| &d.rows)) {
        (Some(States { state: a, .. }), Some(States { state: b, .. })) => a == b,
        (
            Some(Snapshot { index, id, name, doc, layers }),
            Some(Snapshot { index: other_index, id: other_id, name: other_name, doc: other_doc, layers: other_layers }),
        ) => index == other_index && id == other_id && name == other_name && layers == other_layers && (Arc::ptr_eq(doc, other_doc) || doc == other_doc),
        _ => false,
    }
}

/// The history Undo of the deletion of the state `state` puts back, for a boundary `now` that the deletion left: `held`
/// is the boundary from before it, with the deleted rows in it, which goes back to the state before the deleted one as
/// the deletion went (in non-linear history only when the current state was deleted). The rows the action made itself
/// are in none of them. `None` when `now` is not the document and state that history would be left at.
fn deletion_payload(held: &BeforeDocument, now: &BeforeDocument, state: u64) -> Option<History> {
    let mut history = held.saved.history.clone();
    let mut doc = held.doc.clone();
    let at = history.row_of(state)?;
    while if history.non_linear { history.past_len() == at } else { history.past_len() >= at } {
        doc = history.undo(doc)?.0;
    }
    (history.current_id() == now.saved.history.current_id() && (Arc::ptr_eq(&doc, &now.doc) || doc == now.doc)).then_some(history)
}

/// Fold ordinary edits while retaining real Clear History and irreversible purge boundaries.
fn consolidate(s: &mut Session, group: &ActionHistory) {
    for before in &group.before {
        let Some(st) = s.docs.iter_mut().find(|st| st.doc.id == before.id) else { continue };
        if st.history.was_purged_since(&before.saved.history) {
            st.history.end_visibility_capture();
            continue;
        }
        let mut history = before.saved.history.clone();
        // The view the action's one state brings back and makes again, joined from those of its steps.
        let mut joined_view = None;
        // The History panel deletion the list holds after the action, put on it once the list is final.
        let mut deletion = None;
        // Discarded command-local rows may have been visible while a dialog was open. Their
        // identifiers must not be allocated to a different state after consolidation.
        history.reserve_ids_from(&st.history);
        history.keep_watch_from(&st.history);
        history.max_states = st.history.max_states;
        history.max_bytes = st.history.max_bytes;
        history.non_linear = st.history.non_linear;
        // A step that changed only the symmetry (Symmetry Off from the work path) made a state of
        // its own, which Undo takes back: the action keeps one too. A symmetry set as a tool
        // setting made no state, and the action makes none for it.
        let symmetry_step = group.symmetry_steps.contains(&before.id) && st.symmetry != before.symmetry;
        // A sampler replaced by a new one at the same place is a change too.
        let samplers_changed = st.history.color_sampler_history_revision() != before.saved.history.color_sampler_history_revision()
            && (st.color_samplers != before.color_samplers || st.sampler_ids_held() != before.sampler_ids);
        // `first_ids` is unsaved bookkeeping, not content: a Background converted to a layer and back is no change.
        // A video layer's own equality is only its stack shape: frames changed behind an
        // unchanged display (Reload Frame keeping the edits) are still a change.
        let unchanged = *st.doc == Document { first_ids: st.doc.first_ids.clone(), ..before.doc.as_ref().clone() }
            && crate::damage::same_video_frames(&st.doc, &before.doc);
        if unchanged && !symmetry_step && !samplers_changed {
            // Equal content can still have had its canvas turned (a blank one), which the before image follows.
            let canvas_state = st.doc.canvas_state;
            let mut doc = before.doc.clone();
            if doc.canvas_state.0 != canvas_state.0 {
                Arc::make_mut(&mut doc).canvas_state = canvas_state;
            }
            *st.doc_mut() = doc;
            // The list goes back to the boundary's. A History panel deletion it held that the live list no longer holds
            // (a later step of the action forgot it, or another deletion replaced it) stays forgotten: Undo must not take
            // it back after the action.
            // Held again below, after the list's last change: Clear History ends a held deletion.
            deletion = history.take_deleted();
            if !same_deletion(deletion.as_ref(), st.history.deleted()) {
                deletion = match st.history.deleted() {
                    // A snapshot deletion the action made stands apart from the list's rows: Undo still takes it back.
                    Some(live) if matches!(live.rows, DeletedRows::Snapshot { .. }) => Some(live.clone()),
                    // A state deletion: its rows come back with the boundary the action saved from before it, without the
                    // steps the action made itself.
                    Some(Deleted { label, rows: DeletedRows::States { state, .. } }) => group
                        .deleted
                        .iter()
                        .find(|held| held.id == before.id)
                        .and_then(|held| deletion_payload(held, before, *state))
                        .map(|history| Deleted { label, rows: DeletedRows::States { history: Box::new(history), state: *state } }),
                    _ => None,
                };
            }
            // A channel the action made again is the earlier one now, at the same place.
            st.channel_view.channels.iter_mut().zip(before.doc.channel_ids()).for_each(|(channel, earlier)| *channel = earlier);
            // A deletion held after the action keeps the next edit from merging into the state before it, as Delete does.
            st.coalesce = if deletion.is_some() { None } else { before.coalesce.clone() };
            if before.clean && st.saved_revision == before.saved_revision {
                st.saved_revision = st.revision;
            }
        } else {
            let visibility = st.history.captured_visibility().unwrap_or(st.history.current_visibility()).to_vec();
            history.set_current_layers(before.layers.clone());
            let sampler_ids = st.sampler_ids();
            let change =
                samplers_changed.then(|| ColorSamplerChange::new(&before.color_samplers, &st.color_samplers).with_ids(&before.sampler_ids, &sampler_ids));
            history.record_with_color_samplers(format!("Action: {}", group.name), before.doc.clone(), st.layer_target(), change);
            history.add_current_visibility(&visibility);
            st.coalesce = None;
            // Undo and Redo of the one state bring the channel view back as those of the steps would, the first ones included
            // that have fallen off the list. A later state has a higher id.
            let start = &before.saved.history;
            let steps: Vec<_> = st.history.row_ids().take(st.history.past_len() + 1).filter(|id| start.row_of(*id).is_none()).collect();
            let (earlier, first) = (start.row_ids().max(), steps.iter().min().copied());
            let gone = |id| steps.contains(&id) || (Some(id) > earlier && Some(id) < first);
            crate::channel_cmds::join_views(st, gone, (Some(start.current_id()), Some(history.current_id())));
            joined_view = st.undo_channel_views.iter().find(|(_, to, ..)| *to == history.current_id()).cloned();
        }
        history.set_stroke_ends(st.history.stroke_ends());
        history.preserve_action_clear(&st.history);
        if let Some(source) = history.preserve_action_brush_source(&st.history) {
            let (source, restore_on_clear_undo) = match source {
                photocraft_ops::ActionBrushSource::Current(source) => (source, false),
                photocraft_ops::ActionBrushSource::Cleared(source) => (source, true),
            };
            // The selected row will no longer exist, but the History Brush must still paint its
            // exact pixels. Snapshots already retain source pixels without adding an Undo row.
            let id = st.next_snapshot;
            st.next_snapshot = id.saturating_add(1);
            st.snapshots_mut().push(crate::history_cmds::Snapshot {
                id,
                name: format!("{}: {}", group.name, source.label),
                doc: source.doc,
                layers: source.layers,
            });
            if restore_on_clear_undo {
                history.set_cleared_brush_snapshot(id);
            } else {
                history.set_action_brush_snapshot(id);
            }
        }
        // After the action's Clear History and History Brush source, which forget a held deletion: the deletion was made
        // after them, so Undo takes it back first.
        if let Some(deleted) = deletion
            && !(history.is_cleared() && matches!(deleted.rows, DeletedRows::States { .. }))
        {
            if let DeletedRows::States { history: held, .. } = &deleted.rows {
                // The channel views of the rows the action made itself are not kept for Undo.
                let rows: HashSet<u64> = held.row_ids().collect();
                if let Some(views) = &mut st.deleted_channel_views {
                    views.retain(|(from, to, ..)| rows.contains(from) && rows.contains(to));
                }
            }
            history.hold_deleted(deleted);
        }
        before.saved.restore_rebuilt(st, history);
        st.trim_history();
        // The action's steps are gone: its one state keeps the symmetry they left, the state it
        // started from the one before them, and the states the history kept their own.
        let from = before.saved.history.row_id(before.saved.history.past_len());
        crate::symmetry_cmds::state_made(st, from, before.symmetry.clone());
        // So are the channel views its steps kept, and the states before it have theirs again. When a step
        // changed the colour mode, the one state goes back to the view from before the action and forward
        // to the one the action left (#29067).
        st.undo_channel_views = before.undo_channel_views.clone();
        st.undo_channel_views.extend(joined_view);
        if group.mode_steps.contains(&before.id)
            && from != st.history.row_id(st.history.past_len())
            && let Some(from) = from
        {
            let after = crate::channel_cmds::RedoView::Whole(Box::new(st.channel_view.clone()));
            crate::channel_cmds::keep_step_view(st, from, Some(before.channel_view.clone()), Some(after));
        }
    }
}

/// Publish all edited documents once the outer play, including its failure prefix, ends.
pub(crate) fn finish(s: &mut Session) {
    if let Some(group) = s.action_history.take() {
        consolidate(s, &group);
    }
}

/// Batch owns its scope across nested plays without adding an artificial playback depth.
pub(crate) fn begin_document_history(s: &mut Session, name: &str) {
    begin(s, name);
    if let Some(group) = &mut s.action_history {
        group.external = true;
    }
}

/// Finalize the per-document scope explicitly owned by Batch, including a completed prefix on failure.
pub(crate) fn finish_document_history(s: &mut Session) {
    finish(s);
}

/// Finish an ordinary outer playback without closing a scope owned by the surrounding Batch.
pub(crate) fn finish_playback(s: &mut Session) {
    if s.action_history.as_ref().is_none_or(|group| !group.external) {
        finish(s);
    }
}

/// A held History panel deletion as a paused action binds to it: its label, the deleted state's or snapshot's id and, for
/// a snapshot, its place and name.
type HeldDeletion = (&'static str, u64, Option<(usize, String)>);

#[derive(Clone, Debug, PartialEq)]
struct HistoryBinding {
    past: usize,
    rows: Vec<(Option<u64>, String)>,
    source: Option<usize>,
    source_snapshot: Option<u64>,
    cleared: bool,
    /// The History panel deletion the next Undo takes back: its label, the deleted state's or snapshot's id and, for a
    /// snapshot, its place and name, which tell a snapshot deleted again after it was brought back and renamed from the
    /// deletion the paused action made.
    deleted: Option<HeldDeletion>,
}

impl HistoryBinding {
    /// Rows, source identity and the held deletion detect history changes that leave document pixels untouched.
    fn of(history: &History) -> Self {
        let labels = history.entries().into_iter().chain(history.redo_labels().map(str::to_string));
        Self {
            past: history.past_len(),
            rows: labels.enumerate().map(|(i, label)| (history.row_id(i), label)).collect(),
            source: history.brush_source(),
            source_snapshot: history.brush_source_snapshot(),
            cleared: history.is_cleared(),
            deleted: history.deleted().map(|deleted| match &deleted.rows {
                DeletedRows::States { state, .. } => (deleted.label, *state, None),
                DeletedRows::Snapshot { index, id, name, .. } => (deleted.label, *id, Some((*index, name.clone()))),
            }),
        }
    }
}

#[derive(Clone, Debug)]
struct PausedDocument {
    id: DocId,
    doc: Arc<Document>,
    history: HistoryBinding,
    source_snapshot: Option<u64>,
}

impl PausedDocument {
    fn of(st: &DocState) -> Self {
        Self { id: st.doc.id, doc: st.doc.clone(), history: HistoryBinding::of(&st.history), source_snapshot: st.source_snapshot }
    }

    /// Whether `st` still holds the document and history this was taken from.
    fn matches(&self, st: &DocState) -> bool {
        Arc::ptr_eq(&st.doc, &self.doc) && HistoryBinding::of(&st.history) == self.history && st.source_snapshot == self.source_snapshot
    }
}

/// Exact document/history binding of a dialog continuation. Never stored in dialog JSON.
#[derive(Clone, Debug)]
pub struct ActionHistoryContinuation {
    _policy_lease: Arc<()>,
    /// Set by the first successful `resume`, shared by every clone: a kept clone can't reopen a
    /// scope that already ran (and may have finished).
    resumed: Arc<AtomicBool>,
    group: Option<ActionHistory>,
    active: Option<DocId>,
    documents: Vec<PausedDocument>,
}

impl ActionHistoryContinuation {
    /// Whether the paused documents and their histories are still as this left them.
    fn check(&self, s: &Session) -> Result<()> {
        if s.action_history.is_some() || s.active().map(|st| st.doc.id) != self.active {
            return Err(EngineError::Other("the paused action's document is no longer current".into()));
        }
        for before in &self.documents {
            let Some(st) = s.docs.iter().find(|st| st.doc.id == before.id) else {
                return Err(EngineError::Other("a paused action's document was closed".into()));
            };
            if !before.matches(st) {
                return Err(EngineError::Other("the paused action's document or history changed".into()));
            }
        }
        Ok(())
    }

    /// Whether nothing changed since this was taken, so [`Self::resume`] would find its documents as it left them.
    pub fn is_current(&self, s: &Session) -> bool {
        self.check(s).is_ok()
    }

    /// The continuation after an edit of the paused action's document that is no step of the action and must not join
    /// its history: the Remove tool's waiting strokes applied between two paced steps. The edit stays a History state of
    /// its own, and the action's later steps start a new scope on top of it. Ask [`Self::is_current`] just before the
    /// edit: this takes the paused action's document as it is now. `None` when another paused document changed or closed.
    pub fn after_outside_edit(&self, s: &Session) -> Option<Self> {
        let edited = self.active?;
        let mut next = self.clone();
        for paused in &mut next.documents {
            let st = s.docs.iter().find(|st| st.doc.id == paused.id)?;
            if paused.id == edited {
                *paused = PausedDocument::of(st);
            } else if !paused.matches(st) {
                return None;
            }
        }
        if let Some(group) = &mut next.group {
            // Captured again at the action's next edit, from the document as the outside edit left it.
            group.before.retain(|before| before.id != edited);
            group.deleted.retain(|held| held.id != edited);
            group.symmetry_steps.retain(|id| *id != edited);
            group.mode_steps.retain(|id| *id != edited);
        }
        Some(next)
    }

    /// Resume before the dialog's edit; intervening edits must never join the original play.
    pub fn resume(&self, s: &mut Session) -> Result<()> {
        self.check(s)?;
        if self.resumed.swap(true, Ordering::SeqCst) {
            return Err(EngineError::Other("the paused action was already resumed".into()));
        }
        if let Some(group) = &self.group {
            for before in &group.before {
                if let Some(st) = s.docs.iter_mut().find(|st| st.doc.id == before.id) {
                    let prefix = st.history.current_visibility().to_vec();
                    st.history.begin_visibility_capture(&prefix);
                }
            }
        }
        s.action_history = self.group.clone();
        Ok(())
    }

    /// Rebind a completed nonmodal dialog edit, leaving open-dialog time outside its scope.
    /// Only the scope resumed from this continuation may be taken; a parent remains untouched.
    pub fn suspend_after_edit(&self, s: &mut Session) -> Result<Self> {
        if s.recording.playing != 0 || s.active().map(|st| st.doc.id) != self.active {
            return Err(EngineError::Other("the dialog's action scope is no longer current".into()));
        }
        let active = self.documents.iter().find(|doc| Some(doc.id) == self.active);
        let at_dialog_boundary = |before: &BeforeDocument| active.is_some_and(|doc| before.id == doc.id && Arc::ptr_eq(&before.doc, &doc.doc));
        let owned = match (&self.group, &s.action_history) {
            (None, None) => true,
            (Some(expected), Some(current)) => {
                expected.name == current.name
                    && expected.external == current.external
                    && current.before.len() >= expected.before.len()
                    && current.before.len() <= expected.before.len().saturating_add(1)
                    && expected
                        .before
                        .iter()
                        .zip(&current.before)
                        .all(|(before, now)| before.id == now.id && (Arc::ptr_eq(&before.doc, &now.doc) || at_dialog_boundary(now)))
                    && current.before.iter().skip(expected.before.len()).all(at_dialog_boundary)
            }
            _ => false,
        };
        if !owned {
            return Err(EngineError::Other("the dialog no longer owns the active action scope".into()));
        }
        Ok(Self::capture(s))
    }

    /// Publish the prefix and capture the same document/history/source binding for both callers.
    fn capture(s: &mut Session) -> Self {
        s.paused_action_history.retain(|lease| lease.strong_count() != 0);
        let policy_lease = Arc::new(());
        s.paused_action_history.push(Arc::downgrade(&policy_lease));
        let group = s.action_history.take();
        if let Some(group) = &group {
            consolidate(s, group);
        }
        let active = s.active().map(|st| st.doc.id);
        let documents = s
            .docs
            .iter()
            .filter(|st| Some(st.doc.id) == active || group.as_ref().is_some_and(|g| g.before.iter().any(|b| b.id == st.doc.id)))
            .map(|st| PausedDocument::of(st))
            .collect();
        Self { _policy_lease: policy_lease, resumed: Arc::new(AtomicBool::new(false)), group, active, documents }
    }
}

/// Publish the completed prefix of a live-document Batch while its desktop prompt waits.
pub(crate) fn suspend_document_history(s: &mut Session) -> Option<ActionHistoryContinuation> {
    s.action_history.as_ref().is_some_and(|group| group.external).then(|| ActionHistoryContinuation::capture(s))
}

/// Publish the completed prefix, then release the active scope while a dialog is open.
pub fn suspend_history(s: &mut Session) -> Option<ActionHistoryContinuation> {
    if s.recording.playing != 1 {
        return None;
    }
    Some(ActionHistoryContinuation::capture(s))
}

/// End a dialog scope if its command or continuation fails before playback starts.
pub fn finish_pending_history(s: &mut Session) {
    if s.recording.playing == 0 {
        finish_playback(s);
    }
}

#[cfg(test)]
mod tests {
    use crate::color_cmds::ColorExt;
    /// Batch 16 review: a kept clone can't reopen a scope its continuation already resumed and
    /// finished, even with the document and history unchanged.
    #[test]
    fn a_continuation_resumes_once() {
        let mut s = crate::session();
        s.execute("file.new", json!({"width":4,"height":4})).unwrap();
        s.execute("actions.setHistory", json!({"singleState":true})).unwrap();
        begin_document_history(&mut s, "Spell");
        let continuation = ActionHistoryContinuation::capture(&mut s);
        let kept = continuation.clone();
        continuation.resume(&mut s).unwrap();
        finish_document_history(&mut s);
        assert!(kept.resume(&mut s).is_err(), "the clone shares the resumed mark");
        assert!(s.action_history.is_none());
    }

    use super::*;
    use serde_json::json;

    #[test]
    /// Keep the policy fixed until every clone of a paused continuation releases its lease, in either history mode.
    fn history_policy_stays_fixed_until_all_paused_continuations_are_released() {
        for single in [false, true] {
            let mut s = crate::session();
            s.execute("actions.setHistory", json!({"singleState":single})).unwrap();
            begin_document_history(&mut s, "Paused");
            let continuation = ActionHistoryContinuation::capture(&mut s);
            let copy = continuation.clone();
            assert!(s.execute("actions.setHistory", json!({"singleState":!single})).is_err());
            assert_eq!(s.prefs().actions.create_single_history_state, single);
            continuation.resume(&mut s).unwrap();
            finish_document_history(&mut s);
            drop(continuation);
            assert!(s.execute("actions.setHistory", json!({"singleState":!single})).is_err());
            drop(copy);
            s.execute("actions.setHistory", json!({"singleState":!single})).unwrap();
            assert_eq!(s.prefs().actions.create_single_history_state, !single);
        }
    }

    #[test]
    /// Generic preference set/reset routes must preserve the same paused-policy guard as actions.setHistory.
    fn generic_preference_updates_cannot_change_a_paused_history_policy() {
        for single in [false, true] {
            let mut s = crate::session();
            s.execute("actions.setHistory", json!({"singleState":single})).unwrap();
            begin_document_history(&mut s, "Paused");
            let continuation = ActionHistoryContinuation::capture(&mut s);
            for params in [
                json!({"path":"actions.createSingleHistoryState","value":!single}),
                json!({"path":"actions","value":{"createSingleHistoryState":!single}}),
                json!({"path":"","value":{"actions":{"createSingleHistoryState":!single}}}),
                json!({"path":"colorSettings.intent","value":"perceptual","values":{"actions.createSingleHistoryState":!single}}),
            ] {
                let before = s.prefs().clone();
                let color = s.color().settings.clone();
                assert!(s.execute("prefs.set", params).is_err());
                assert_eq!(s.prefs(), &before);
                assert_eq!(s.color().settings, color);
            }
            for params in [json!({"path":"actions.createSingleHistoryState"}), json!({"path":"actions"}), json!({})] {
                assert_eq!(s.execute("prefs.reset", params).is_err(), !single);
                assert_eq!(s.prefs().actions.create_single_history_state, single);
            }
            s.execute("prefs.set", json!({"path":"actions.createSingleHistoryState","value":single})).unwrap();
            s.execute("prefs.set", json!({"path":"performance.historyStates","value":17})).unwrap();
            s.execute("prefs.reset", json!({"path":"cursors"})).unwrap();
            drop(continuation);
            s.execute("prefs.set", json!({"path":"actions.createSingleHistoryState","value":!single})).unwrap();
        }
    }

    #[test]
    /// Rebinding a dialog retains its first edit while respecting an accepted Clear History boundary.
    fn idle_dialog_rebind_keeps_first_edit_and_clear_boundaries() {
        for single in [false, true] {
            for clear in [false, true] {
                let mut s = crate::session();
                s.execute("file.new", json!({"width":4,"height":4})).unwrap();
                s.execute("actions.setHistory", json!({"singleState":single})).unwrap();
                begin_document_history(&mut s, "Spell");
                if clear {
                    s.execute("layer.renameLayer", json!({"name":"Prefix"})).unwrap();
                    s.execute("history.clear", json!({})).unwrap();
                }
                let before = s.active().unwrap().doc.clone();
                let mut continuation = ActionHistoryContinuation::capture(&mut s);
                for name in ["First correction", "Second correction"] {
                    continuation.resume(&mut s).unwrap();
                    s.execute("layer.renameLayer", json!({"name":name})).unwrap();
                    continuation = continuation.suspend_after_edit(&mut s).unwrap();
                    assert!(s.action_history.is_none(), "idle time must not own a history scope");
                    assert_eq!(s.recording.playing, 0);
                }
                continuation.resume(&mut s).unwrap();
                finish_document_history(&mut s);
                let after = s.active().unwrap().doc.clone();
                assert!(s.undo());
                if single {
                    assert_eq!(s.active().unwrap().doc.as_ref(), before.as_ref());
                } else {
                    assert_ne!(s.active().unwrap().doc.as_ref(), before.as_ref());
                }
                assert!(s.redo());
                assert_eq!(s.active().unwrap().doc.as_ref(), after.as_ref());
            }
        }
    }

    #[test]
    /// The remembered first ids (#32202) alone are no change: no history state for an action that puts everything back.
    fn an_action_that_converts_the_background_and_back_adds_no_state() {
        let mut s = crate::session();
        s.execute("file.new", json!({"width":4,"height":4,"background":"white"})).unwrap();
        s.execute("actions.setHistory", json!({"singleState":true})).unwrap();
        let states = s.active().unwrap().history.past_len();
        begin_document_history(&mut s, "Round trip");
        s.execute("layer.new.layerFromBackground", json!({})).unwrap();
        s.execute("layer.new.backgroundFromLayer", json!({})).unwrap();
        finish_document_history(&mut s);
        assert_eq!(s.active().unwrap().history.past_len(), states);
    }

    #[test]
    /// A dialog continuation cannot adopt another caller's active grouping scope.
    fn idle_dialog_rebind_never_takes_an_unrelated_parent_scope() {
        for single in [false, true] {
            let mut s = crate::session();
            s.execute("file.new", json!({"width":4,"height":4})).unwrap();
            s.execute("actions.setHistory", json!({"singleState":single})).unwrap();
            begin_document_history(&mut s, "Spell");
            let continuation = ActionHistoryContinuation::capture(&mut s);
            // An independently owned parent scope must never be taken, even for a paused
            // per-step action whose policy is now protected from changes.
            s.action_history = Some(ActionHistory {
                name: "Parent".into(),
                external: true,
                before: Vec::new(),
                symmetry_steps: Vec::new(),
                mode_steps: Vec::new(),
                deleted: Vec::new(),
            });
            let before = s.active().unwrap().doc.clone();
            let rows = s.active().unwrap().history.entries();
            assert!(continuation.suspend_after_edit(&mut s).is_err());
            assert!(suspend_history(&mut s).is_none(), "ordinary suspension still requires playing == 1");
            assert_eq!(s.action_history.as_ref().unwrap().name, "Parent");
            assert!(Arc::ptr_eq(&s.active().unwrap().doc, &before));
            assert_eq!(s.active().unwrap().history.entries(), rows);
            finish_document_history(&mut s);
        }
    }

    /// New and three New Layers, with Create Single History State on and an action scope open.
    fn scope_with_states() -> Session {
        let mut s = crate::session();
        s.execute("file.new", json!({"width":4,"height":4})).unwrap();
        for k in 1..=3 {
            s.execute("layer.new.layer", json!({"name": format!("L{k}")})).unwrap();
        }
        s.execute("actions.setHistory", json!({"singleState":true})).unwrap();
        begin_document_history(&mut s, "Spell");
        s
    }

    /// Review of #34317: Purge › Undo during an action forgets the held deletion of the action's start state, and the
    /// action lets go of the boundary it kept for Undo of that deletion too.
    #[test]
    fn purge_undo_releases_the_actions_copy_of_a_held_deletion() {
        let mut s = scope_with_states();
        s.execute("history.deleteState", json!({})).unwrap();
        assert_eq!(s.action_history.as_ref().unwrap().deleted.len(), 1, "the action keeps its boundary for Undo");
        s.execute("edit.purge.undo", json!({})).unwrap();
        assert!(!s.active().unwrap().history.is_deleted());
        assert!(s.action_history.as_ref().unwrap().deleted.is_empty(), "nothing left for Undo to put back");
        finish_document_history(&mut s);
    }

    /// Review of #34317: a paused action that deleted a state does not resume once another deletion (a snapshot)
    /// replaced the one its Undo would take back.
    #[test]
    fn a_paused_action_does_not_resume_after_another_deletion() {
        let mut s = scope_with_states();
        s.execute("history.deleteState", json!({})).unwrap();
        let continuation = ActionHistoryContinuation::capture(&mut s);
        assert!(continuation.is_current(&s));
        let snapshot = s.active().unwrap().snapshots()[0].id;
        s.execute("history.deleteSnapshot", json!({"snapshot": snapshot})).unwrap();
        assert!(!continuation.is_current(&s), "the held deletion is another one now");
        assert!(continuation.resume(&mut s).is_err());
    }

    /// Review of #34317: a paused action that deleted its starting state keeps the deletion when its prefix is published,
    /// so the action's next step can still take it back, and so can the user who stops at the pause.
    #[test]
    fn a_paused_action_that_deleted_its_starting_state_can_still_undo_it() {
        for resume in [false, true] {
            let mut s = scope_with_states();
            let before: Vec<u64> = s.active().unwrap().history.row_ids().collect();
            s.execute("history.deleteState", json!({})).unwrap();
            let continuation = ActionHistoryContinuation::capture(&mut s);
            assert!(s.active().unwrap().history.is_deleted(), "the deletion is held after the prefix is published");
            if resume {
                continuation.resume(&mut s).unwrap();
            }
            s.execute("history.undo", json!({})).unwrap();
            finish_document_history(&mut s);
            let after: Vec<u64> = s.active().unwrap().history.row_ids().collect();
            assert_eq!(after, before, "resume {resume}: the deleted row is back, and the action made no state");
        }
    }

    /// Review of #34317: a paused action does not resume once its snapshot was brought back, renamed and deleted again:
    /// its Undo would take back that deletion, not the one it made.
    #[test]
    fn a_paused_action_does_not_resume_after_the_same_snapshot_is_deleted_again() {
        let mut s = scope_with_states();
        let snapshot = s.active().unwrap().snapshots()[0].id;
        s.execute("history.deleteSnapshot", json!({"snapshot": snapshot})).unwrap();
        let continuation = ActionHistoryContinuation::capture(&mut s);
        assert!(continuation.is_current(&s));
        s.execute("history.undo", json!({})).unwrap();
        s.execute("history.renameSnapshot", json!({"snapshot": snapshot, "name": "Renamed"})).unwrap();
        s.execute("history.deleteSnapshot", json!({"snapshot": snapshot})).unwrap();
        assert!(!continuation.is_current(&s), "the held deletion is another one now");
        assert!(continuation.resume(&mut s).is_err());
    }
}
