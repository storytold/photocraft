//! Undo back to where a Pen path was finished gives the path back to the Pen; Redo finishes it
//! again, as in Photoshop.

use std::sync::{Arc, Weak};

use serde_json::json;

use super::{DocId, Document, PenPath, PhotocraftApp, Tool};

/// A Pen or Curvature Pen path finished: closed on its first anchor, ended with ↩/Esc or by
/// another tool. It keeps the path being drawn as it was just before, and the document the finish
/// made. Undo back to that document takes back only the finish and the Pen carries on drawing the
/// path, as in Photoshop; Redo finishes it again. `PhotocraftApp::finished_pens` keeps one per
/// path, so this holds for every path drawn, not just the last.
#[derive(Clone, Debug)]
pub(crate) struct FinishedPen {
    draft: PenPath,
    /// The document the finish made, or once resumed the one Undo went back to. A `Weak` keeps
    /// the allocation, so a later document can't reuse its address and match by mistake, and
    /// dies once nothing holds that document.
    doc: Weak<Document>,
    /// The History state `doc` is. Undo and Redo hand a state back as a copy once a save has
    /// renamed the document, which leaves `doc` dead: the state's id then names it (#33131).
    at: Option<u64>,
    /// The document the path was finished in: a new step there clears only its own Redo.
    document: DocId,
    /// The admission serial of that open document: a document closed and opened again can get the same id and History
    /// state ids again, which must not take its finishes for this one's.
    serial: Option<u64>,
    /// The History state the finish made. Redo must bring back this state, not just a document
    /// (`Session::redo` may hand back a copy of it).
    state: Option<u64>,
    /// Undo has given the Pen the path back: Redo can finish it again.
    resumed: bool,
}

/// Is `doc` still the active document's current state (no step since)?
fn is_current(app: &PhotocraftApp, doc: &Weak<Document>) -> bool {
    app.session.active().is_some_and(|st| std::ptr::eq(Arc::as_ptr(&st.doc), doc.as_ptr()))
}

/// Is the active document the one `f.doc` names: that allocation, or the same History state handed back as a copy? A
/// History state's id is never used again, so it names the state whatever changed beside History (the file's name, the
/// mask display options, a layer's visibility when that is not undoable).
fn is_on_doc(app: &PhotocraftApp, f: &FinishedPen) -> bool {
    is_current(app, &f.doc)
        || (f.at.is_some()
            && f.at == history_state(app, false)
            && app.session.active().is_some_and(|st| st.doc.id == f.document && app.session.document_serial(st.doc.id) == f.serial))
}

/// Does History still hold the state the finish `f` made, in the list or ahead of it for Redo?
fn history_holds(session: &photocraft_engine::Session, f: &FinishedPen) -> bool {
    session.document_serial(f.document) == f.serial
        && session.documents().iter().find(|st| st.doc.id == f.document).is_some_and(|st| st.history.row_ids().any(|id| Some(id) == f.state))
}

/// The id of the active document's current History state (`History::row_id`); `next` for the
/// state Redo would bring back.
fn history_state(app: &PhotocraftApp, next: bool) -> Option<u64> {
    let history = &app.session.active()?.history;
    history.row_id(history.past_len().checked_add(usize::from(next))?)
}

pub(super) fn current_doc(app: &PhotocraftApp) -> Weak<Document> {
    app.session.active().map(|st| Arc::downgrade(&st.doc)).unwrap_or_default()
}

/// The path being finished as it was being drawn: open, whatever closed it, and not marked failed.
pub(super) fn draft_before_finish(pen: &PenPath) -> PenPath {
    let mut draft = pen.clone();
    if let Some(open) = draft.before_close.take() {
        draft.draft = open;
    }
    draft.draft.closed = false;
    draft.commit_failed = false;
    draft
}

/// After a commit of `draft` that left the document `before`: when the commit made a History
/// step, remember the finish so Undo can give the path back. Forgets the finishes whose states
/// History no longer holds and this document's resumed ones, whose Redo the new step has cleared
/// (another document's Redo is untouched).
pub(super) fn remember_finish(app: &mut PhotocraftApp, draft: PenPath, before: &Weak<Document>) {
    if is_current(app, before) {
        return;
    }
    let Some(document) = app.session.active().map(|st| st.doc.id) else { return };
    let (doc, state) = (current_doc(app), history_state(app, false));
    let session = &app.session;
    // A History panel snapshot can still hold a document whose state left the list.
    app.finished_pens.retain(|f| !(f.resumed && f.document == document) && (f.doc.strong_count() > 0 || history_holds(session, f)));
    let serial = app.session.document_serial(document);
    app.finished_pens.push(FinishedPen { draft, doc, at: state, document, serial, state, resumed: false });
}

/// The draft given back belongs to the document state Undo went back to: its owner moves to that
/// state (same target, options and colours), or `cancel_stale_pen` would take it for another
/// document's and finish it on the next frame.
pub(super) fn rebind_owner(app: &PhotocraftApp, draft: &mut PenPath) {
    let Some(st) = app.session.active() else { return };
    match draft.owner.as_mut() {
        Some(owner) if owner.document == st.doc.id => {
            owner.revision = st.revision;
            owner.source = Arc::downgrade(&st.doc);
            owner.serial = app.session.document_serial(st.doc.id);
        }
        _ => draft.owner = super::capture_pen_owner(app),
    }
}

/// Runs `f`, a save's change to the document that is no edit (its name, its display options). It leaves the document
/// another allocation: a path being drawn on it, and the finishes that made it, follow it there instead of going stale
/// (#33131).
pub(crate) fn keeping_draft(app: &mut PhotocraftApp, f: impl FnOnce(&mut PhotocraftApp)) {
    let drawing = app.ui.pen.as_ref().and_then(|p| p.owner.as_ref()).is_some_and(|o| o.valid(app));
    let finished: Vec<usize> = app.finished_pens.iter().enumerate().filter(|(_, f)| is_current(app, &f.doc)).map(|(i, _)| i).collect();
    f(app);
    if drawing && let Some(mut pen) = app.ui.pen.take() {
        rebind_owner(app, &mut pen);
        app.ui.pen = Some(pen);
    }
    let (doc, at) = (current_doc(app), history_state(app, false));
    for i in finished {
        if let Some(finished) = app.finished_pens.get_mut(i) {
            (finished.doc, finished.at) = (doc.clone(), at);
        }
    }
}

/// Edit › Undo back to the moment a Pen path was finished: undo the finish and give the Pen back
/// the path being drawn, rather than deleting the whole path. Also when another tool finished it
/// (the Pen that drew it comes back) and after undoing what came next, such as the selection
/// Make Selection made from it, or later paths. A path carried on from an endpoint (#6593) comes
/// back still carrying it on: Undo then takes back the anchors added to it, then drops the draft
/// and leaves the path as it was before (`host::remove_last`). False for a plain Undo.
pub(crate) fn pen_resume_on_undo(app: &mut PhotocraftApp) -> Result<bool, String> {
    pen_resume_on_step(app, "edit.undo")
}

/// [`pen_resume_on_undo`] for `cmd` (`"edit.undo"` or `"history.stepBackward"`): Step Backward
/// runs the single-row command even when a History click is pending, while Edit › Undo bypasses
/// finish resumption so Undo State Change returns to the pre-click row without reopening the draft.
fn pen_resume_on_step(app: &mut PhotocraftApp, cmd: &str) -> Result<bool, String> {
    if app.ui.pen.is_some() || box_steps(app, cmd) {
        return Ok(false);
    }
    if cmd == "edit.undo" && app.session.active().is_some_and(|st| st.history.selected_from().is_some()) {
        return Ok(false);
    }
    let Some(i) = app.finished_pens.iter().rposition(|f| !f.resumed && is_on_doc(app, f)) else { return Ok(false) };
    let before = current_doc(app);
    app.run(cmd, json!({}))?;
    // The finish wasn't taken back: the path stays finished.
    if is_current(app, &before) {
        return Ok(true);
    }
    let (doc, at) = (current_doc(app), history_state(app, false));
    let Some(finished) = app.finished_pens.get_mut(i) else { return Ok(true) };
    (finished.doc, finished.at) = (doc, at);
    finished.resumed = true;
    let mut draft = finished.draft.clone();
    rebind_owner(app, &mut draft);
    if !draft.drawn_with(app.ui.tool) {
        // Otherwise the next pass ends it again (`tool_changed` cancels the Pen with `PenEnd::Interrupted`).
        crate::tool_memory::select(app, if draft.curvature { Tool::CurvaturePen } else { Tool::Pen });
    }
    app.ui.pen_doc = app.session.active().map(|st| st.doc.id);
    app.ui.pen = Some(draft);
    Ok(true)
}

/// A Curvature Pen path that switching to another document ended: the switch commits what is drawn into its own
/// document, and the next press there carries the path on (#33419).
#[derive(Clone, Debug)]
pub(crate) struct InterruptedPen {
    draft: PenPath,
    document: DocId,
    /// The opening of the document the path was drawn in (`Tracked::source`): a document closed and reopened under its
    /// id is another opening, whose History the draft doesn't belong to.
    source: u64,
    /// The History state the switch left. In another one the draft no longer stands for the path in the document.
    state: Option<u64>,
    /// The commit made a History step, which carrying the path on takes back. One anchor, or a path the document
    /// already holds, makes none.
    committed: bool,
    /// The draft was drawing live into its document (#12752): its anchors are in the path already, so the switch had
    /// nothing to commit, yet the path waits for a press in the document as one the switch committed does.
    live: bool,
}

impl InterruptedPen {
    /// The document the path was drawn in.
    pub(crate) fn document(&self) -> DocId {
        self.document
    }

    /// The opening of the document the path was drawn in.
    pub(crate) fn source(&self) -> u64 {
        self.source
    }
}

/// The active document and its opening, as an [`InterruptedPen`] names them.
fn active_opening(app: &PhotocraftApp) -> Option<(DocId, u64)> {
    app.session.active_tracked().map(|st| (st.doc.id, st.source()))
}

/// After a switch to another document committed `draft` into its own, which was `before` and is active for the commit:
/// remember the path for [`resume_interrupted`].
pub(super) fn remember_interrupted(app: &mut PhotocraftApp, draft: PenPath, before: &Weak<Document>) {
    let Some((document, source)) = active_opening(app) else { return };
    let live = draft.live_path || draft.live_layer;
    let interrupted = InterruptedPen { draft, document, source, state: history_state(app, false), committed: !is_current(app, before), live };
    app.interrupted_pens.retain(|p| p.document != document);
    app.interrupted_pens.push(interrupted);
}

/// Before a canvas pass on the active document: gives the Curvature Pen back the path a switch to another document
/// interrupted there. A path the switch committed stays in the document, where a save finds it, until a press
/// (`pressed`) carries it on, as does a path drawn live into its document; a draft the document holds or never held
/// changes nothing there and comes back at once.
/// When the draft can't come back (the document changed meanwhile, or the press was not known here: [`join_interrupted`]),
/// the press adds to the path instead of replacing it. Another tool ends the path, as it ends one being drawn.
pub(crate) fn resume_interrupted(app: &mut PhotocraftApp, pressed: bool) {
    let Some((active, source)) = active_opening(app) else { return };
    // An entry of an earlier opening of this document (closed and reopened under its id) is not this one's.
    app.interrupted_pens.retain(|p| p.document != active || p.source == source);
    let entry = |app: &PhotocraftApp| app.interrupted_pens.iter().position(|p| p.document == active && p.source == source);
    if entry(app).is_none() {
        return;
    }
    // The press can come in the pass the document became active in: what the other document left goes first.
    if pressed || app.path_document.as_ref().is_none_or(|(id, ..)| *id != active) {
        app.sync_views();
    }
    let Some(i) = entry(app) else { return };
    if app.ui.tool != Tool::CurvaturePen {
        // A tool held by its key gives way to the Curvature Pen again, and so does the Eyedropper a Color Picker put in
        // its place until it closes (a tool the user chose meanwhile is `Kept`).
        let picker = app.ui.tool == Tool::Eyedropper && matches!(app.dialog_dropper_tool, Some(crate::dialogs::canvas_input::DropperTool::Replaced(_)));
        if !picker && !crate::spring_tools::holds(app, app.ui.tool) {
            end_interrupted(app);
        }
        return;
    }
    if let Some(pen) = app.ui.pen.as_ref() {
        // Undo gave the path back already. A refused draft of another document waits for its retry.
        if pen.owner.as_ref().is_some_and(|o| o.document == active) {
            app.interrupted_pens.remove(i);
        }
        return;
    }
    if !pressed && app.interrupted_pens.get(i).is_some_and(|p| p.committed || p.live) {
        return;
    }
    let InterruptedPen { mut draft, state, committed, live, .. } = app.interrupted_pens.remove(i);
    // Another path picked in the Paths panel since is where the press draws.
    if picked_elsewhere(app, &draft) {
        return;
    }
    if history_state(app, false) == state {
        if !committed {
            rebind_owner(app, &mut draft);
            app.ui.pen_doc = Some(active);
            app.ui.pen = Some(draft);
            return;
        }
        if app.session.is_enabled("edit.undo") && undo_the_switch(app) {
            return;
        }
    }
    select_path_of(app, &draft, committed || live);
}

/// The Pen starts a new draft (`host::ensure_draft`) while a path a switch interrupted waits in the active document: a
/// press [`resume_interrupted`] was not told of, as the canvas judges it before the pass and a momentary key other than Space
/// (a Zoom's) let go in the same pass leaves it unsure whether a momentary tool takes the press. The draft is not given back (the Pen has
/// its new anchor already), but the path is selected, so the new path joins it instead of replacing it.
pub(super) fn join_interrupted(app: &mut PhotocraftApp) {
    let active = active_opening(app);
    let Some(i) = app.interrupted_pens.iter().position(|p| Some((p.document, p.source)) == active) else { return };
    let InterruptedPen { draft, committed, live, .. } = app.interrupted_pens.remove(i);
    // Another path picked in the Paths panel since is where the press draws.
    if picked_elsewhere(app, &draft) {
        return;
    }
    select_path_of(app, &draft, committed || live);
}

/// Takes the switch's commit back and gives the Pen its path. The layers stay selected as they are now. `false` when the
/// path stays finished.
fn undo_the_switch(app: &mut PhotocraftApp) -> bool {
    let layers = app.session.active().map(|st| (st.active_layer, st.selection().to_vec()));
    match pen_resume_on_undo(app) {
        Ok(_) => {}
        Err(e) => {
            app.ui.status = e;
            app.ui.status_error = true;
        }
    }
    if app.ui.pen.is_none() {
        return false;
    }
    if let Some((active, selected)) = layers
        && app.session.active().is_some_and(|st| active.iter().chain(&selected).all(|id| st.doc.layer(*id).is_some()))
    {
        app.session.set_active_layer(active);
        if let Some(st) = app.session.active_mut().filter(|st| st.selection() != selected.as_slice()) {
            *st.selection_mut() = selected;
        }
        if let Some(mut pen) = app.ui.pen.take() {
            rebind_owner(app, &mut pen);
            app.ui.pen = Some(pen);
        }
    }
    true
}

/// ↩, Esc or another tool back on the document, before a press carried the interrupted path on: the path stays
/// finished, selected as it is after either ends a path being drawn. `false` when nothing was selected.
pub(super) fn end_interrupted(app: &mut PhotocraftApp) -> bool {
    let active = active_opening(app);
    let Some(i) = app.interrupted_pens.iter().position(|p| Some((p.document, p.source)) == active) else { return false };
    let interrupted = app.interrupted_pens.remove(i);
    app.ui.selected_path.is_none() && select_path_of(app, &interrupted.draft, interrupted.committed || interrupted.live)
}

/// The document path `draft` goes into, as the Paths panel calls it; `None` for a shape layer or a vector mask.
fn target_name(draft: &PenPath) -> Option<&String> {
    match &draft.owner.as_ref()?.target {
        super::PenTarget::Path { name, .. } => Some(name),
        _ => None,
    }
}

/// Is a path other than the one `draft` goes into picked in the Paths panel? The selection is a bare name, so a "layer"
/// that the panel did not record as the saved path of that name is the layer's own path (a targeted vector mask), not the
/// saved one the draft may go into.
fn picked_elsewhere(app: &PhotocraftApp, draft: &PenPath) -> bool {
    let Some(picked) = app.ui.selected_path.as_ref() else { return false };
    match target_name(draft) {
        Some(name) => picked != name || (name == "layer" && !app.ui.selected_path_saved),
        None => true,
    }
}

/// Selects the document path `draft` goes into, so the next path joins it. The switch `committed` the draft into it, or
/// the draft was to join it; else it must hold the draft. Not a Work Path hidden since, as after Make Selection: a new
/// path replaces that one (#6079).
fn select_path_of(app: &mut PhotocraftApp, draft: &PenPath, committed: bool) -> bool {
    let Some(super::PenTarget::Path { name, append }) = draft.owner.as_ref().map(|o| &o.target) else { return false };
    let into = app
        .session
        .active()
        .is_some_and(|st| if committed || *append { super::pen::path_exists(&st.doc, name) } else { super::pen::path_holds(&st.doc, name, draft) });
    if !into || (name == "work" && !super::path_ops::work_path_shown(app)) {
        return false;
    }
    app.ui.selected_path_saved = name == "layer";
    app.ui.selected_path = Some(name.clone());
    true
}

/// The finish [`pen_resume_on_undo`] took back, while Redo would bring back the finish's History
/// state (not a step made and undone since).
fn resumed_finish(app: &PhotocraftApp) -> Option<usize> {
    let next = history_state(app, true)?;
    app.finished_pens.iter().rposition(|f| f.resumed && is_on_doc(app, f) && f.state == Some(next))
}

/// The draft as Undo gave it back, ignoring what only ties it to a document state. Its target
/// counts: the same anchors redrawn in Shape mode are a new draft, not the Work Path's.
fn same_draft(a: &PenPath, b: &PenPath) -> bool {
    a.draft == b.draft
        && a.kept == b.kept
        && a.curvature == b.curvature
        && a.resumes == b.resumes
        && a.owner.as_ref().map(|o| &o.target) == b.owner.as_ref().map(|o| &o.target)
}

/// Edit › Redo would put back the finish of the path the Pen is drawing, edited since Undo gave
/// it back: the finished path would sit beside its own draft. Redo does nothing until the draft is
/// finished (a new step, clearing Redo) or undone back to what Undo gave back.
pub(crate) fn pen_blocks_redo(app: &PhotocraftApp) -> bool {
    !box_steps(app, "edit.redo")
        && resumed_finish(app).and_then(|i| app.finished_pens.get(i)).is_some_and(|f| app.ui.pen.as_ref().is_some_and(|pen| !same_draft(pen, &f.draft)))
}

/// Edit › Redo after [`pen_resume_on_undo`], with the path untouched since: finish it again.
/// Edited since, Redo does nothing ([`pen_blocks_redo`]). With the draft gone (a path carried on
/// from an endpoint, undone past its added anchors), Redo brings the finish back as History does,
/// and Undo can give the path back to the Pen again.
pub(crate) fn pen_finish_on_redo(app: &mut PhotocraftApp) -> Result<bool, String> {
    if box_steps(app, "edit.redo") {
        return Ok(false);
    }
    if pen_blocks_redo(app) {
        return Ok(true);
    }
    let Some(i) = resumed_finish(app) else { return Ok(false) };
    let state = app.finished_pens.get(i).and_then(|f| f.state);
    let (pen, pen_doc) = (app.ui.pen.take(), app.ui.pen_doc);
    let redone = app.run("edit.redo", json!({}));
    // Redo didn't bring back the finish's state: the Pen keeps its path, and the finish stays taken back.
    if redone.is_err() || history_state(app, false) != state {
        app.ui.pen = pen;
        app.ui.pen_doc = pen_doc;
        return redone.map(|_| true);
    }
    super::host::drop_draft(app);
    let doc = current_doc(app);
    if let Some(finished) = app.finished_pens.get_mut(i) {
        (finished.doc, finished.at) = (doc, state);
        finished.resumed = false;
    }
    Ok(true)
}

/// Edit › Undo and Redo, and the History panel's Step Backward and Step Forward, which step the
/// same way: a path being drawn loses its last anchor, Undo back to a finish gives the path back
/// to the Pen, and Redo finishes it again. `None` leaves `id` to History.
pub(crate) fn pen_history_step(app: &mut PhotocraftApp, id: &str) -> Option<Result<(), String>> {
    let undo = match id {
        "edit.undo" | "history.stepBackward" => true,
        "edit.redo" | "history.stepForward" => false,
        _ => return None,
    };
    // A refused draft waits for retry, but another tool must keep its own History routing.
    if box_steps(app, id) || app.ui.pen.as_ref().is_some_and(|pen| !pen.owns_undo(app.ui.tool)) {
        return None;
    }
    if undo && super::host::remove_last(app) {
        return Some(Ok(()));
    }
    match if undo { pen_resume_on_step(app, id) } else { pen_finish_on_redo(app) } {
        Ok(false) => None,
        r => Some(r.map(|_| ())),
    }
}

/// Whether [`pen_history_step`] decides if `id` is enabled: Undo and Step Backward take back the
/// anchors of a path being drawn even with no History step yet; Redo and Step Forward grey out
/// while they would put a finished path back beside its edited draft ([`pen_blocks_redo`]).
pub(crate) fn pen_history_enabled(app: &PhotocraftApp, id: &str) -> Option<bool> {
    let undo = match id {
        "edit.undo" | "history.stepBackward" => true,
        "edit.redo" | "history.stepForward" => false,
        _ => return None,
    };
    // A refused draft waits for retry, but another tool must keep its own History routing.
    if box_steps(app, id) || app.ui.pen.as_ref().is_some_and(|pen| !pen.owns_undo(app.ui.tool)) {
        return None;
    }
    if undo { app.ui.pen.as_ref().is_some_and(|pen| !pen.draft.knots.is_empty()).then_some(true) } else { pen_blocks_redo(app).then_some(false) }
}

/// Do the own box steps of Free Transform, the Crop tool or a dropped patch take `id` (Undo/Redo) rather than History
/// (`transform_tool::intercept`, `crop_ui::intercept`, `cam_transform::intercept`)? An open Free Transform or a drawn crop
/// frame also holds the History panel's steps (`panels::history`, `crop_ui::holds_history`).
pub(crate) fn box_steps(app: &PhotocraftApp, id: &str) -> bool {
    crate::transform_tool::is_enabled(app, id).is_some()
        || crate::crop_ui::is_enabled(app, id).is_some()
        || crate::cam_transform::is_enabled(app, id).is_some()
        || (id.starts_with("history.") && (app.ui.transform.is_some() || crate::crop_ui::holds_history(app, id)))
}
