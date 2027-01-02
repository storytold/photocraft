//! Save / Don't Save / Cancel prompt for actions that would throw away unsaved changes: closing
//! documents and leaving the app (File › Exit or the window's close button). Revert can be undone, so it asks only while
//! an edit is open that is not in the history yet, such as a Free Transform, or while another question is up.
//!
//! egui is immediate-mode, so the action is parked in [`Prompt`] while the modal is up and re-run
//! once every affected document has been answered. Cancel at any point drops it. Documents are
//! tracked by id, not tab index, so closing one elsewhere while the prompt is up can't retarget it.

use craft::quit::{CloseAnswer, CloseScope};
use craft::ui::dialog::{DialogResult, HostedUnsavedChangesDialog, UnsavedAnswer, UnsavedChangesDialog};
use craft::ui::shell::embed::CloseDecision;
use photocraft_doc::DocId;
use photocraft_engine::jobs::JobId;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::state::ViewKey;

const EXIT: &str = "file.exit";

/// What a Close request found when it was made: the active document, the tool in hand and whether that tool had a
/// Behind or Clear stored. A close that waits (for an answer, or for a running save) judges its tool-mode commit by
/// this, not by whatever tab, tool or mode is current when it resumes, and a prompt it has to open again keeps it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct CloseOrigin {
    /// The active document.
    pub active: Option<DocId>,
    /// The tool in hand; a Pencil the pen's eraser end stands in for counts as the Pencil.
    pub tool: crate::state::Tool,
    /// Only a held tool letter picked `tool`.
    pub held: bool,
    /// The Pencil or the Paint Bucket, whichever is `tool`, had a Behind or Clear stored. A mode chosen after the request
    /// is not the close's to settle.
    pub stored: bool,
}

impl CloseOrigin {
    pub(crate) fn capture(app: &PhotocraftApp) -> Self {
        use crate::state::Tool;
        let tool = match (app.ui.tool, app.stylus.tool_before_eraser) {
            (Tool::Eraser, Some(Tool::Pencil)) => Tool::Pencil,
            (tool, _) => tool,
        };
        let stored = match tool {
            Tool::Pencil => crate::brush_mode_menu::pencil_has_stored_mode(app),
            Tool::PaintBucket => app.ui.tool_options.bucket_clear || app.ui.tool_options.bucket_behind,
            _ => false,
        };
        Self { active: app.session.active().map(|state| state.doc.id), tool, held: crate::spring_tools::holds(app, app.ui.tool), stored }
    }
}

/// An action waiting on the user, and the dirty documents still to ask about.
pub struct Prompt {
    id: String,
    params: Value,
    /// The document the command was aimed at (`document` param, else the active one), if it has one.
    target: Option<DocId>,
    /// Save may temporarily activate an inactive target; its close keeps the request's original active document and tool.
    origin: CloseOrigin,
    /// `ask` made the document asked about the active tab.
    shown: bool,
    /// The tab the main window showed before that: not the active document's while that one floats.
    original_tab: Option<ViewKey>,
    /// The card of a file still opening that was in front before: `ask` took it away to show the document.
    original_focus: Option<JobId>,
    docs: Vec<DocId>,
    /// Every document the command closes, unchanged ones too, in the order it goes through them.
    order: Vec<DocId>,
    /// Unchanged documents held for a running save. Once the save ended without closing the document (it failed or was
    /// cancelled), a later pass leaves it open, so Cancel at a later question keeps it.
    held: Vec<DocId>,
    /// Those of `docs` listed only because their file is in question ([`photocraft_engine::DocState::file_in_question`]):
    /// one that turns out to have its own file needs no question.
    only_held: Vec<DocId>,
    /// The document the open question was opened for. A prompt that replaced this one (quitting
    /// over a pending close) starts with `None`, so the question still open is recognised as the
    /// old prompt's and closed.
    asked: Option<DocId>,
    /// The answer given to every document still to ask about, once "Apply to All" was used.
    auto: Option<Answer>,
    /// The document `auto` answered last: if it is asked about again, its save didn't go through.
    auto_answered: Option<DocId>,
    /// `auto` came from a control client (`saveAll`): its Saves are judged as automation.
    auto_control: bool,
    transform_save: Option<JobId>,
    /// Whether the save of the document asked about wrote only a copy ([`writes`]), which leaves it unsaved.
    copy: bool,
}

fn index_of(app: &PhotocraftApp, id: DocId) -> Option<usize> {
    app.session.documents().iter().position(|d| d.doc.id == id)
}

/// Which documents a command discards, relative to its target (the `document` param, else the active one).
#[derive(Clone, Copy)]
enum Reach {
    Target,
    AllButTarget,
    All,
}

/// Every command that can throw away unsaved changes. A new one only needs a row here.
const DISCARDING: &[(&str, Reach)] = &[
    ("file.close", Reach::Target),
    ("file.revert", Reach::Target),
    ("file.closeOthers", Reach::AllButTarget),
    ("file.closeAll", Reach::All),
    (EXIT, Reach::All),
];

fn reach(id: &str) -> Option<Reach> {
    DISCARDING.iter().find(|(c, _)| *c == id).map(|(_, r)| *r)
}

/// The tab `params` aim a command at (`document`), else the active one.
fn target_tab(app: &PhotocraftApp, params: &Value) -> Option<usize> {
    params.get("document").and_then(Value::as_u64).map(|i| i as usize).or(app.session.active_index())
}

/// The command's target document and the unsaved documents it would discard, in the order they are asked about (empty
/// for commands that discard nothing). Revert is a step in the history that Undo takes back (#29992), so its document
/// counts only while an edit is open that is not in the history yet, or while another question is up.
fn discarded(app: &PhotocraftApp, id: &str, params: &Value) -> (Option<DocId>, Vec<DocId>) {
    let target = target_tab(app, params).and_then(|i| app.session.documents().get(i)).map(|d| d.doc.id);
    let mut docs = closing_order(app, id, params);
    let asks = id != "file.revert" || edit_open(app) || app.discard.is_some();
    docs.retain(|&doc| asks && is_unsaved(app, doc));
    (target, docs)
}

/// Whether closing the open document `doc` would lose work: unsaved changes, or an open transform.
fn is_unsaved(app: &PhotocraftApp, doc: DocId) -> bool {
    Some(doc) == crate::transform_tool::unsaved_transform(app) || index_of(app, doc).is_some_and(|i| app.session.documents()[i].is_dirty())
}

/// Those of `docs` without an edit or an open transform, listed because their file is in question.
fn only_held(app: &PhotocraftApp, docs: &[DocId]) -> Vec<DocId> {
    let edited = |doc: DocId| index_of(app, doc).is_none_or(|i| !app.session.documents()[i].at_saved_revision());
    docs.iter().copied().filter(|&doc| !edited(doc) && Some(doc) != crate::transform_tool::unsaved_transform(app)).collect()
}

/// The documents the command closes, unchanged ones too, in the order it goes through them: the one with an open
/// transform first, then as [`affected`] says.
fn closing_order(app: &PhotocraftApp, id: &str, params: &Value) -> Vec<DocId> {
    let docs = app.session.documents();
    let transform = crate::transform_tool::unsaved_transform(app);
    let mut order: Vec<DocId> = affected(app, id, target_tab(app, params)).into_iter().filter_map(|i| docs.get(i)).map(|d| d.doc.id).collect();
    order.sort_by_key(|id| Some(*id) != transform);
    order
}

/// The tab indices the command closes, relative to its target tab.
///
/// As in the reference application, the File menu, the shortcuts and quitting start with the document opened last and
/// go back to the oldest, wherever the tabs are (#30329). The document tab's menu goes by the tabs: the active one,
/// those to its left going left, then those to its right going right (#27771).
fn affected(app: &PhotocraftApp, id: &str, target: Option<usize>) -> Vec<usize> {
    let kept = match reach(id) {
        Some(Reach::Target) => return target.into_iter().collect(),
        Some(Reach::AllButTarget) => target,
        Some(Reach::All) => None,
        None => return Vec::new(),
    };
    let docs = app.session.documents();
    let mut tabs: Vec<usize> = (0..docs.len()).filter(|&i| Some(i) != kept).collect();
    if app.close_from_tab_menu {
        let active = app.session.active_index().unwrap_or(0);
        tabs.sort_by_key(|&i| if i <= active { (false, active - i) } else { (true, i) });
    } else {
        let opened = app.session.document_opening_order();
        tabs.sort_by_key(|&i| std::cmp::Reverse(docs.get(i).and_then(|d| opened.iter().position(|id| *id == d.doc.id))));
    }
    tabs
}

/// Close All / Close Others over clean documents, some of which are being saved. Closing a tab
/// cancels its jobs, so each saving tab is held until its save succeeds (a failed or canceled
/// save leaves it open) and the other tabs close now. False when no affected tab is saving.
fn close_clean_when_saved(app: &mut PhotocraftApp, id: &str, params: &Value, origin: CloseOrigin) -> bool {
    let ids = closing_order(app, id, params);
    let saving: Vec<DocId> = ids.iter().copied().filter(|&doc| crate::jobs_ui::close_when_saved(app, doc, origin)).collect();
    if saving.is_empty() {
        return false;
    }
    let ctx = app.ctx().clone();
    for doc in ids.into_iter().filter(|doc| !saving.contains(doc)) {
        // Each close shifts the tabs after it: look the tab up again.
        let Some(i) = index_of(app, doc) else { continue };
        // Closing the first tab can make another one active: each close still belongs to the request's origin.
        if let Err(e) = invoke_after_prompt(app, &ctx, "file.close", json!({"document": i}), origin) {
            app.ui.status = e;
            app.ui.status_error = true;
        }
    }
    true
}

/// A `file.close` that names neither a document nor what to do with its changes closes the active view.
fn closes_the_active_view(id: &str, params: &Value) -> bool {
    id == "file.close" && ["document", "save"].iter().all(|key| params.get(key).is_none_or(Value::is_null))
}

/// Whether `id` would close one of two views of a document while its Perspective Crop quad is pending. Both views stay
/// then, as after the tab's close button, and the command is refused.
pub(crate) fn kept_by_perspective_crop(app: &PhotocraftApp, id: &str, params: &Value) -> bool {
    closes_the_active_view(id, params) && crate::canvas::document_windows::perspective_crop_keeps_active_view(app)
}

/// Why `id`, a Close of the active view, must not go on, `None` when it may. The window's next tab shows another
/// document, which the close makes active, and a Free Transform open on this view's document would be applied (or
/// dropped, when refused) as that switch happens. An interactive Close applies it first and stops, both views staying,
/// when it stays open (refused, still being applied, or a question about it open), so the user can go on editing. A
/// control client or synthetic input did not authorize that edit with its Close: it is refused with the box untouched,
/// and the client applies or cancels the transform itself. A refusal is an error, not a reply that closed nothing.
pub(crate) fn view_close_refusal(app: &mut PhotocraftApp, id: &str, params: &Value) -> Option<String> {
    if !closes_the_active_view(id, params) || app.discard.is_some() || !crate::canvas::document_windows::close_hands_over_to_another_document(app) {
        return None;
    }
    let active = app.active_doc_id().ok();
    if app.control_invoked || app.automation_input {
        // An unchanged box counts too: on a smart object, applying it adds a history step.
        let open_here = active.is_some() && crate::transform_tool::transform_document(app) == active;
        return open_here.then(|| tl!("Free Transform is open; apply or cancel it before closing this view.").into());
    }
    if active != crate::transform_tool::unsaved_transform(app) {
        return None;
    }
    let asked = crate::dialogs::live_shape_prompt::open_question(app);
    crate::transform_tool::commit(app);
    if asked.is_none() && crate::dialogs::live_shape_prompt::open_question(app).is_some() {
        Some(tl!("Answer the open question first.").into())
    } else if crate::transform_tool::committing(app).is_some() {
        Some(tl!("Free Transform is still being applied; try again when it has finished.").into())
    } else if app.ui.transform.is_some() {
        // The refusal's reason is in the status line already.
        Some(if app.ui.status.is_empty() { tl!("The transform couldn't be applied.").into() } else { app.ui.status.clone() })
    } else {
        None
    }
}

/// Park `id` behind a prompt if it would discard unsaved work, or hold the Close of a clean document (alone, or in Close All / Close Others) until its running save succeeds (see [`crate::jobs_ui::close_when_saved`]). A Close of one of two views of a document closes that view here. Returns whether it did any of these: the command itself must not run then.
pub fn intercept(app: &mut PhotocraftApp, id: &str, params: &Value) -> bool {
    let origin = CloseOrigin::capture(app);
    intercept_from(app, id, params, origin)
}

/// [`intercept`] for a request made earlier: the prompt it opens, or the save it waits for again, keeps `origin`.
fn intercept_from(app: &mut PhotocraftApp, id: &str, params: &Value, origin: CloseOrigin) -> bool {
    // A pending Perspective Crop quad asks "Crop the image before closing?" before the unsaved-changes question (#18074).
    if crate::perspective_crop_ui::ask_before_close(app, id, params) {
        return true;
    }
    // Close without a document named closes the active view. One of two views of a document (New Window for Document)
    // closes alone and discards nothing, so nothing asks (#28425). While a question is open every view stays.
    // A hand-over to another document with a Free Transform open was settled or refused before (`view_close_refusal`).
    if closes_the_active_view(id, params) && app.discard.is_none() && crate::canvas::document_windows::close_active_view(app) {
        return true;
    }
    let (target, docs) = discarded(app, id, params);
    if docs.is_empty() {
        // Closing a tab cancels its jobs. Even a clean document can have a save in progress.
        return match id {
            "file.close" => params.get("save").is_none_or(Value::is_null) && target.is_some_and(|doc| crate::jobs_ui::close_when_saved(app, doc, origin)),
            "file.closeAll" | "file.closeOthers" => close_clean_when_saved(app, id, params, origin),
            _ => false,
        };
    }
    // Once the window's GPU device is lost nothing can be drawn (`gpu_status::check_window`), so
    // the prompt would never show. While saving for recovery keeps failing, quitting (the close
    // button, File › Exit) must still go through rather than leave a blank window that can't be
    // closed.
    if id == EXIT && app.window_lost {
        log::warn!("quitting a window that lost its GPU device before its unsaved work could be saved for recovery");
        return false;
    }
    let prompt = Prompt {
        only_held: only_held(app, &docs),
        id: id.to_string(),
        params: params.clone(),
        target,
        origin,
        shown: false,
        original_tab: crate::canvas::tabs::main_canvas_key(app),
        original_focus: app.jobs.focus,
        docs,
        order: closing_order(app, id, params),
        held: Vec::new(),
        asked: None,
        auto: None,
        auto_answered: None,
        auto_control: false,
        transform_save: None,
        copy: false,
    };
    match &app.discard {
        None => ask(app, prompt),
        // Quitting overrides whatever is pending: it covers every document, so nothing is lost.
        Some(open) if id == EXIT && open.id != EXIT => ask(app, prompt),
        // Repeated quit requests (the X pressed again) keep the prompt, and the answers so far.
        Some(open) if open.id == id => {}
        Some(_) => {
            app.ui.status = tl!("Answer the unsaved-changes prompt first").into();
            app.ui.status_error = true;
        }
    }
    true
}

/// Puts up `prompt`. A close shows the document it asks about first (over several documents,
/// each later one is shown as it comes up, see [`advance`]). A single Close does so only for a
/// document in the tab strip: one with a floating view, or in an arranged layout, keeps what it shows.
/// So does an edit still open in the active document: switching tabs would apply or drop it.
fn ask(app: &mut PhotocraftApp, mut prompt: Prompt) {
    prompt.shown = match prompt.id.as_str() {
        "file.revert" => false,
        "file.close" => prompt.docs.first().is_some_and(|&doc| in_tab_strip(app, doc) && !(edit_open(app) && app.active_doc_id().ok() != Some(doc))),
        _ => true,
    };
    if prompt.shown {
        show_tab(app, prompt.docs.first().copied());
    }
    app.discard = Some(prompt);
    close_passed(app);
}

/// Closes the unchanged documents Close All, Close Others or quitting goes through before the one it asks about next.
/// They close without a question when their turn comes, so Cancel keeps only those not reached yet (#30329). One still
/// being saved closes once its save succeeded, and stays open when that save fails or is cancelled.
///
/// Each document is checked at its own turn, as an earlier close's script may have edited it since: one with unsaved
/// work then stays open and is asked about before the final close (see [`advance`]). A document that is the parent, or
/// further up the chain of contents tabs, of a Smart Object contents tab still to be asked about stays open too, as
/// closing it would end that tab's link to it; it closes in a later pass, or with the final close.
fn close_passed(app: &mut PhotocraftApp) {
    let Some(p) = app.discard.as_ref().filter(|p| !matches!(reach(&p.id), Some(Reach::Target))) else { return };
    let Some(&next) = p.docs.first() else { return };
    let origin = p.origin;
    let passed: Vec<DocId> = p.order.iter().copied().take_while(|&doc| doc != next).collect();
    let ctx = app.ctx().clone();
    for doc in passed {
        let Some(p) = app.discard.as_ref() else { return };
        if is_unsaved(app, doc) || p.held.contains(&doc) || has_contents_tab_to_ask(app, &p.docs, doc) {
            continue;
        }
        if crate::jobs_ui::close_when_saved(app, doc, origin) {
            if let Some(p) = app.discard.as_mut() {
                p.held.push(doc);
            }
            continue;
        }
        // Each close shifts the tabs after it: look the tab up again.
        let Some(i) = index_of(app, doc) else { continue };
        if let Err(e) = invoke_after_prompt(app, &ctx, "file.close", json!({"document": i}), origin) {
            app.ui.status = e;
            app.ui.status_error = true;
        }
    }
}

/// Whether a Smart Object contents tab in `asked`, the documents still to be asked about, is `doc`'s child or lies
/// further down its chain of contents tabs (a contents tab can have contents tabs of its own). Closing `doc` would end
/// the link to it of the tab below it, and saving that tab then could not reach the Smart Object any more.
fn has_contents_tab_to_ask(app: &PhotocraftApp, asked: &[DocId], doc: DocId) -> bool {
    let mut parents = vec![doc];
    let mut seen = vec![doc];
    while let Some(parent) = parents.pop() {
        for link in app.session.smart_links.iter().filter(|link| link.parent == parent) {
            if asked.contains(&link.child) {
                return true;
            }
            // A clean contents tab in between is not asked about, but its own children may be.
            if !seen.contains(&link.child) {
                seen.push(link.child);
                parents.push(link.child);
            }
        }
    }
    false
}

/// Whether the single canvas of the main window shows `doc` as a tab: no view of it floats in a
/// window, and the docked views are not split into panes by Window › Arrange.
fn in_tab_strip(app: &PhotocraftApp, doc: DocId) -> bool {
    let windows = &app.ui.document_windows;
    let floats = windows.floating.iter().any(|(group, _)| group.documents.iter().any(|key| key.doc == doc));
    let in_panes = windows.arrangement.is_some() && windows.docked.len() >= 2;
    !floats && !in_panes
}

/// Whether the active document has an edit open that ends when another document becomes active.
fn edit_open(app: &PhotocraftApp) -> bool {
    let ui = &app.ui;
    ui.transform.is_some()
        // A large layer's box still preparing is dropped with the layer made for it (a copy, a placed file).
        || app.transform_preparing.is_some()
        || ui.text_edit.is_some()
        || ui.pen.is_some()
        || ui.cam_transform.is_some()
        // A selection tool's Lasso outline.
        || app.canvas_tools.selection.outline_open()
        || tool_work_open(app)
}

/// Whether a tool holds work that is not in the document yet and that ends when another document becomes active. Not
/// here: what [`edit_open`] and [`work_open`] each see in their own way (a transform, a path, text, a selection).
fn tool_work_open(app: &PhotocraftApp) -> bool {
    // Puppet Warp and Perspective Warp.
    app.distort.active()
        // Outline Fill's Lasso outline.
        || app.canvas_tools.outline_fill.outline_open()
        // Remove strokes waiting for an answer: they are bound to their document and dropped when another one is shown.
        || crate::retouch_ui::bar::strokes_wait(app)
        // An Author typed in the Notes bar and not committed: the bar reloads over it once another document is active.
        || crate::analysis::author_draft_open(app)
        || crate::crop_ui::pending(app)
        || crate::perspective_crop_ui::pending(app)
}

/// Gives the tab `ask` switched away from back, before the tab it showed closes.
fn show_original(app: &mut PhotocraftApp, doc: DocId) {
    let Some((active, tab, focus)) =
        app.discard.as_ref().filter(|p| p.shown && p.id == "file.close").map(|p| (p.origin.active, p.original_tab, p.original_focus))
    else {
        return;
    };
    if app.session.active().is_none_or(|d| d.doc.id != doc) {
        return;
    }
    // `ask` took the card away, so a card in front now is a newer one (a file opened while the question was up).
    let newer = app.jobs.focus;
    show_tab(app, active);
    // The card that was in front comes back, unless its open has ended meanwhile or a newer card is in front.
    let earlier = focus.filter(|job| app.jobs.opens.iter().any(|open| open.job == *job));
    if let Some(job) = newer.or(earlier) {
        app.jobs.focus = Some(job);
    }
    if let Some(tab) = tab
        && let Some(group) = app.ui.document_windows.docked.iter_mut().find(|group| group.documents.contains(&tab))
    {
        group.shown = Some(tab);
    }
}

/// Makes `doc` the active tab, if it is still open, and shows it over a background open's card.
fn show_tab(app: &mut PhotocraftApp, doc: Option<DocId>) {
    if let Some(i) = doc.and_then(|d| index_of(app, d)) {
        app.session.set_active(i);
        // The card of a file still opening would be drawn instead of the document (the open keeps running).
        app.jobs.focus = None;
    }
}

impl PhotocraftApp {
    /// Whether closing now would lose work: a document has unsaved changes and closing wasn't
    /// confirmed. The web build has the browser ask before leaving the page while this holds (#1380).
    pub fn has_unsaved_work(&self) -> bool {
        !self.allow_close && (self.session.documents().iter().any(|d| d.is_dirty()) || crate::transform_tool::unsaved_transform(self).is_some())
    }
}

/// The close decision for the craft runtime's close path (`embed::logic`), asked when the window
/// was asked to close: hold it while there is unsaved work. Every way of leaving (File › Exit /
/// Quit, the close button, the OS's quit event, `app.quit`) ends up here as a close request. On
/// `Close` the runtime leaves through the platform's own quit where there is one (macOS).
pub fn close_decision(app: &mut PhotocraftApp) -> CloseDecision {
    // Its test document is not the user's to save.
    #[cfg(not(target_arch = "wasm32"))]
    crate::perf_report::cancel(app);
    if !app.allow_close && intercept(app, EXIT, &Value::Null) {
        return CloseDecision::Hold;
    }
    // A save or print worker must finish its external side effect before the process exits;
    // `jobs_ui` repeats the close after completion and keeps errors visible.
    if app.saving() || app.printing() {
        app.jobs.close_after_saves = true;
        return CloseDecision::Hold;
    }
    CloseDecision::Close
}

/// Moves on to the next document, or runs the parked action once none are left.
fn advance(app: &mut PhotocraftApp, ctx: &egui::Context) {
    let Some(p) = app.discard.as_mut() else { return };
    let origin = p.origin;
    let answered = (!p.docs.is_empty()).then(|| p.docs.remove(0));
    let (next, one_by_one) = (p.docs.first().copied(), !matches!(reach(&p.id), Some(Reach::Target)));
    // Close All, Close Others and quitting close each document once it is answered, as Photoshop
    // does, and show the next one asked about: otherwise the tab just answered stays up and it
    // looks like it is being asked about again (#2547). Cancel then keeps only the unanswered ones.
    if one_by_one {
        if let Some(i) = answered.and_then(|d| index_of(app, d))
            && let Err(e) = invoke_after_prompt(app, ctx, "file.close", json!({"document": i}), origin)
        {
            app.ui.status = e;
            app.ui.status_error = true;
        }
        show_tab(app, next);
    }
    if next.is_some() {
        close_passed(app);
        return;
    }
    // A save or close hook may have dirtied a document that was clean when the prompt opened (or
    // made a new one): ask about those before the final close, which discards without checking.
    if one_by_one && let Some(p) = app.discard.as_ref() {
        let (id, target) = (p.id.clone(), p.target);
        let order = p.order.clone();
        let mut rest: Vec<DocId> = app
            .session
            .documents()
            .iter()
            .filter(|d| is_unsaved(app, d.doc.id) && (matches!(reach(&id), Some(Reach::All)) || Some(d.doc.id) != target))
            .map(|d| d.doc.id)
            .collect();
        // In the command's order; a document opened since comes last.
        rest.sort_by_key(|id| order.iter().position(|doc| doc == id).unwrap_or(usize::MAX));
        if !rest.is_empty() {
            show_tab(app, rest.first().copied());
            let held = only_held(app, &rest);
            if let Some(p) = app.discard.as_mut() {
                p.only_held = held;
                p.docs = rest;
                // Apply to All covered the documents asked about; these are asked about afresh.
                (p.auto, p.auto_answered, p.auto_control) = (None, None, false);
            }
            close_passed(app);
            return;
        }
    }
    let Some(Prompt { id, mut params, target, origin, .. }) = app.discard.take() else { return };
    if id == EXIT {
        app.allow_close = true;
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        return;
    }
    // Close All has no document parameter: only targeted commands need their tab index refreshed.
    if !matches!(reach(&id), Some(Reach::All))
        && let Some(target) = target
    {
        // The tab may have moved since the command was issued; aim it at the same document.
        match index_of(app, target) {
            // Revert reads the active document and takes no document parameter.
            Some(i) if id == "file.revert" => {
                app.session.set_active(i);
            }
            Some(i) => params = json!({"document": i}),
            None => return,
        }
    }
    if let Err(e) = invoke_after_prompt(app, ctx, &id, params, origin) {
        app.ui.status = crate::app::refusal_status(&e);
        app.ui.status_error = true;
    }
}

/// Carry the request's active document and tool without changing which tab Save or a hook left active.
/// Restore an enclosing close context even when invocation refuses the close.
fn invoke_after_prompt(app: &mut PhotocraftApp, ctx: &egui::Context, id: &str, params: Value, origin: CloseOrigin) -> Result<Value, String> {
    let previous = app.close_request_active.replace(origin);
    let result = crate::menus::invoke_unguarded(app, ctx, id, params);
    app.close_request_active = previous;
    result
}

/// Saves `doc`; true once it is saved. A document without a file to write back to asks where in
/// the save dialog: the prompt then hides until it is answered, and moves on only if it saved (see also
/// [`save_as_cancelled`]).
fn save(app: &mut PhotocraftApp, ctx: &egui::Context, doc: DocId, from_control: bool) -> Result<bool, String> {
    let Some(i) = index_of(app, doc) else { return Ok(false) };
    app.session.set_active(i);
    if let Some(prompt) = app.discard.as_mut() {
        prompt.copy = false;
    }
    if let Some(job) = crate::transform_tool::commit_for_save(app, from_control)? {
        if let Some(prompt) = app.discard.as_mut() {
            prompt.transform_save = Some(job);
        }
        return Ok(false);
    }
    let saved = crate::menus::invoke_unguarded(app, ctx, "file.save", json!({}));
    if saved.is_ok() && app.file_dialog_open() {
        let ctx = ctx.clone();
        app.after_file_dialog(move |app, saved| {
            if saved.as_ref().is_err_and(|e| e == crate::file_dialog::CANCELLED) {
                save_as_cancelled(app, doc);
            }
            let saved = saved.map_err(couldnt_save)?;
            saved_document(app, &ctx, doc);
            Ok(saved)
        });
        return Ok(false);
    }
    match saved {
        // A Save Document script may have edited the document after it was written: still dirty.
        // A write the platform can't confirm (a web download) leaves it dirty too, and counts
        // unless it was only a copy.
        Ok(_) => Ok(!app.save_options_open() && !app.saving() && is_saved(app, doc)),
        Err(e) if e == crate::file_dialog::CANCELLED => {
            save_as_cancelled(app, doc);
            Ok(false)
        }
        Err(e) => Err(couldnt_save(e)),
    }
}

/// A save of `doc` writes the document, or only a `copy` (a flat file, or a format that can't store its Content
/// Credentials): while the prompt asks about `doc`, an unconfirmed write of a copy doesn't count as saving it.
pub(crate) fn writes(app: &mut PhotocraftApp, doc: DocId, copy: bool) {
    if let Some(prompt) = app.discard.as_mut().filter(|prompt| prompt.docs.first() == Some(&doc)) {
        prompt.copy = copy;
    }
}

/// Whether the save that just ended saved `doc`: nothing is left unsaved, or the platform can't confirm the write and
/// it was not only a copy.
fn is_saved(app: &PhotocraftApp, doc: DocId) -> bool {
    let unconfirmed = app.services.write_unconfirmed && app.discard.as_ref().is_none_or(|prompt| !prompt.copy);
    index_of(app, doc).is_some_and(|i| unconfirmed || !app.session.documents()[i].is_dirty())
}

/// Cancel in the Save As dialog cancels a Close of this one document (#29996). Close All, Close Others and Exit ask about
/// it again.
pub(super) fn save_as_cancelled(app: &mut PhotocraftApp, doc: DocId) {
    if app.discard.as_ref().is_some_and(|p| p.id == "file.close" && p.docs.first() == Some(&doc)) {
        app.discard = None;
    }
}

pub(crate) fn waiting_for_transform(app: &PhotocraftApp) -> bool {
    app.discard.as_ref().is_some_and(|prompt| prompt.transform_save.is_some())
}

pub(crate) fn transform_finished(app: &mut PhotocraftApp, ctx: &egui::Context, job: JobId, landed: bool) {
    let Some(prompt) = app.discard.as_mut().filter(|prompt| prompt.transform_save == Some(job)) else { return };
    prompt.transform_save = None;
    if landed && let Some(&doc) = prompt.docs.first() {
        match save(app, ctx, doc, false) {
            Ok(true) => advance(app, ctx),
            Ok(false) => {}
            Err(error) => crate::notices::error(app, error),
        }
    }
}

/// A completed save may release the close prompt. Choosing a path only starts a layered TIFF
/// save; TIFF Options calls this after the write, and `jobs_ui` when a background save ends.
/// Copies and failed writes leave the doc dirty; so does any write when it is unconfirmed ([`is_saved`]).
pub(crate) fn saved_document(app: &mut PhotocraftApp, ctx: &egui::Context, doc: DocId) {
    // Still the prompt that asked (quitting may have replaced it meanwhile).
    if !app.save_options_open() && app.discard.as_ref().and_then(|p| p.docs.first()) == Some(&doc) && is_saved(app, doc) {
        advance(app, ctx);
    }
}

/// Resume a Close requested while a clean document was saving. A save hook may have since edited
/// the document, closed it, or shifted its tab, so resolve its id and check for unsaved work again. `origin` is what
/// the request found, not the active tab or tool now.
pub(crate) fn close_saved_document(app: &mut PhotocraftApp, ctx: &egui::Context, doc: DocId, origin: CloseOrigin) {
    let Some(i) = index_of(app, doc) else { return };
    let params = json!({"document": i});
    if !intercept_from(app, "file.close", &params, origin)
        && let Err(e) = invoke_after_prompt(app, ctx, "file.close", params, origin)
    {
        app.ui.status = e;
        app.ui.status_error = true;
    }
}

/// A save failure as reported ("cancelled" stays as it is: it isn't reported).
fn couldnt_save(e: String) -> String {
    if e == crate::file_dialog::CANCELLED { e } else { format!("Couldn't save: {e}") }
}

/// The result pump (`dialogs::TAKERS`) of the unsaved-changes (or Revert) question: opens it for
/// the document at the front of the pending prompt and acts on its answer; a refused or failed
/// answer is reported in the status bar and the question comes back.
///
/// A pass applies only the result stored for it: the host hands each result out once, so a second
/// pass in one frame finds none. Each pass answers at most one document by Apply to All.
pub(crate) fn take(app: &mut PhotocraftApp, ctx: &egui::Context) {
    // Save can ask for a path and then TIFF or Targa Options, and then write in the background.
    // Wait for all three; cancellation or a failed save brings us back. The question is closed
    // meanwhile: the answer that started the save closed it.
    if app.file_dialog_open() || app.save_options_open() || app.saving() || waiting_for_transform(app) {
        return;
    }
    close_stale_question(app, ctx);
    let Some(p) = &app.discard else { return };
    let Some(&doc) = p.docs.first() else { return };
    let scope = scope_of(&p.id);
    let Some(name) = index_of(app, doc).map(|i| app.session.documents()[i].doc.name.clone()) else {
        // Closed by something else while the prompt was up: nothing left to ask about.
        advance(app, ctx);
        return;
    };
    // Its file turned out to be its own, so there is nothing to ask, unless the question is up already.
    if p.only_held.contains(&doc) && p.asked != Some(doc) && !is_unsaved(app, doc) {
        if app.ui.status == app.other_files.said {
            app.ui.status.clear();
        }
        advance(app, ctx);
        ctx.request_repaint();
        return;
    }
    // "Apply to All" answers the rest one document per frame, as Photoshop does. A document that
    // comes back (its save was cancelled or failed) is asked about normally again, so a save that
    // can't succeed never repeats on its own.
    // An Apply to All a control client chose keeps judging each Save as that client's.
    match app.discard.as_ref().and_then(|p| p.auto.map(|a| (a, p.auto_answered == Some(doc), p.auto_control))) {
        // Held until an earlier save hears whether it lives in the file written: a Save now would ask for a name.
        Some((Answer::Save, false, _)) if app.other_files.awaits(doc) => {
            // Esc ends the pending close.
            if app.wait_for_held(doc) {
                app.discard = None;
            }
            return;
        }
        Some((answer, false, from_control)) => {
            if let Some(p) = app.discard.as_mut() {
                p.auto_answered = Some(doc);
            }
            // A refused Save leaves this document first: the next frame asks about it normally.
            if let Err(e) = apply(app, ctx, doc, answer, from_control) {
                app.ui.status = e.to_string();
                app.ui.status_error = true;
            }
            ctx.request_repaint();
            return;
        }
        Some((_, true, _)) => {
            if let Some(p) = app.discard.as_mut() {
                p.auto = None;
                p.auto_control = false;
            }
        }
        None => {}
    }
    // The answer of the open question. The host reports `Cancel` only for a question it closed from
    // outside (a control client's cancel): the client wants the prompt dropped like Esc would.
    let result = match app.framework.dialogs.take::<HostedUnsavedChangesDialog>() {
        Some(DialogResult::Ok(given)) => Some((answer_choice(given), given.apply_to_all)),
        Some(_) => Some((Answer::Cancel, false)),
        None => None,
    };
    if let Some((answer, apply_to_all)) = result {
        // A control client's answer arrives with `automation_input` set: its Saves are judged as
        // automation, and so are the later ones of an Apply to All it chose.
        let from_control = app.automation_input;
        // The answer replaces an Apply to All left behind (a save that failed at once).
        if let Some(p) = app.discard.as_mut() {
            (p.auto, p.auto_answered, p.auto_control) = (None, None, false);
            p.asked = None;
        }
        if apply_to_all {
            apply_to_rest(app, doc, answer, from_control);
            // A held document is answered with the rest, once its file has answered.
            if matches!(answer, Answer::Save) && app.other_files.awaits(doc) {
                if let Some(p) = app.discard.as_mut() {
                    p.auto_answered = None;
                }
                if app.wait_for_held(doc) {
                    app.discard = None;
                }
                return;
            }
        }
        if let Err(e) = apply(app, ctx, doc, answer, from_control) {
            app.ui.status = e.to_string();
            app.ui.status_error = true;
        }
        return;
    }
    if !app.framework.dialogs.is_open::<HostedUnsavedChangesDialog>() {
        let remaining = app.discard.as_ref().map_or(1, answered_together);
        // Apply to All is offered while several documents are left or the command closes several, and never for a
        // revert: the dialog decides from these and the scope.
        let closes_several = app.discard.as_ref().is_some_and(closes_several);
        let mut question = UnsavedChangesDialog::new(scope, name).remaining(remaining).closes_several(closes_several);
        if let Some(message) = export_message(app, doc, scope) {
            question = question.message(message);
        }
        app.framework.dialogs.open(HostedUnsavedChangesDialog::new(question));
        if let Some(p) = app.discard.as_mut() {
            p.asked = Some(doc);
        }
    }
}

/// What the question says of a document exported since its last save: the file, and whether the document has changed
/// since. An export is no save, as it can leave out layers and settings, so the question still comes. `None` keeps the
/// dialog's own text.
fn export_message(app: &PhotocraftApp, doc: DocId, scope: CloseScope) -> Option<String> {
    let (path, unchanged) = last_export(app, doc)?;
    let template = match (scope, unchanged) {
        (CloseScope::Quit, true) => {
            tl!("“{name}” was exported to “{file}” and has not changed since. Do you want to save the document too before quitting?")
        }
        (CloseScope::Quit, false) => tl!("“{name}” has changed since it was exported to “{file}”. Do you want to save the changes before quitting?"),
        (_, true) => tl!("“{name}” was exported to “{file}” and has not changed since. Do you want to save the document too before closing?"),
        (_, false) => tl!("“{name}” has changed since it was exported to “{file}”. Do you want to save the changes before closing?"),
    };
    let name = &app.session.tracked(doc)?.doc.name;
    let mut file = crate::file_open::display_name(path);
    // Quick Export writes `photo.jpg` as `photo-assets/photo.jpg`: the name alone would read as the document's own file.
    if file == **name
        && let Some(folder) = std::path::Path::new(path).parent().and_then(std::path::Path::file_name)
    {
        file = std::path::Path::new(folder).join(file).to_string_lossy().into_owned();
    }
    Some(crate::i18n::fmt(template, &[("name", name), ("file", &file)]))
}

/// The file `doc` was last exported to and whether it is still as exported, for the open question; `None` for a revert,
/// which no export bears on. Work that is still open on the document and that it doesn't hold yet, such as a moved Free
/// Transform, is a change: the file lacks it and closing drops it.
fn last_export(app: &PhotocraftApp, doc: DocId) -> Option<(&str, bool)> {
    let asked = app.discard.as_ref().filter(|p| p.id != "file.revert")?;
    let (path, unchanged) = app.session.tracked(doc)?.last_export()?;
    // The question can show another document than the one the tool was used on.
    let open = Some(doc) == crate::transform_tool::unsaved_transform(app) || (asked.origin.active == Some(doc) && work_open(app));
    Some((path, unchanged && !open))
}

/// Whether a tool or a full-window workspace holds work that is not in the document yet, a Free Transform aside. A warp
/// or a workspace counts from when it opens. Text goes into the document as it is typed.
fn work_open(app: &PhotocraftApp) -> bool {
    crate::vector_ui::draft_unsaved(app) || crate::distort_ui::modal_workspace(app).is_some() || crate::cam_transform::active(app) || tool_work_open(app)
}

/// Whether the prompt's command is Close All or Close Others over several documents, unchanged ones included: each of
/// its questions offers Apply to All then, the last one too (#29990).
fn closes_several(prompt: &Prompt) -> bool {
    matches!(prompt.id.as_str(), "file.closeAll" | "file.closeOthers") && prompt.order.len() > 1
}

/// How many documents Apply to All would answer for: the ones left to ask about, but on Exit just this one, as each
/// document is asked about by itself there (#29991).
fn answered_together(prompt: &Prompt) -> usize {
    if prompt.id == EXIT { 1 } else { prompt.docs.len() }
}

/// What the question's wording and Cancel cover: Revert for `file.revert`, Quit for `file.exit`,
/// else Close.
fn scope_of(id: &str) -> CloseScope {
    match id {
        "file.revert" => CloseScope::Revert,
        EXIT => CloseScope::Quit,
        _ => CloseScope::Close,
    }
}

/// Closes the open question when it no longer belongs to the pending prompt: the prompt is gone,
/// quitting replaced it, or its front document moved on. The result the host keeps for it is
/// dropped here so it is not taken as an answer.
fn close_stale_question(app: &mut PhotocraftApp, ctx: &egui::Context) {
    if !app.framework.dialogs.is_open::<HostedUnsavedChangesDialog>() {
        return;
    }
    let front = app.discard.as_ref().and_then(|p| p.docs.first().copied());
    let asked = app.discard.as_ref().and_then(|p| p.asked);
    if front.is_none() || front != asked {
        app.framework.dialogs.cancel::<HostedUnsavedChangesDialog>(ctx);
        let _ = app.framework.dialogs.take::<HostedUnsavedChangesDialog>();
    }
}

/// Makes a Save or Don't Save answer about `doc` the answer for every document still to ask about.
/// `from_control` says a control client gave it, so each later Save is judged as automation too.
fn apply_to_rest(app: &mut PhotocraftApp, doc: DocId, answer: Answer, from_control: bool) {
    if !matches!(answer, Answer::Save | Answer::Discard) {
        return;
    }
    if let Some(p) = app.discard.as_mut() {
        p.auto = Some(answer);
        p.auto_answered = Some(doc);
        p.auto_control = from_control;
    }
}

/// Acts on the answer about `doc`, the document the prompt is asking about. `from_control` says
/// a control client gave it (`ui.dialog.confirm`). Save is refused when automation may not run
/// File › Save (see [`authorize_save`]); the prompt stays up.
fn apply(app: &mut PhotocraftApp, ctx: &egui::Context, doc: DocId, answer: Answer, from_control: bool) -> photocraft_engine::Result<()> {
    match answer {
        Answer::Cancel => app.discard = None,
        Answer::Discard => {
            show_original(app, doc);
            advance(app, ctx);
        }
        Answer::Save => {
            authorize_save(app, from_control)?;
            if save(app, ctx, doc, from_control).map_err(photocraft_engine::EngineError::Other)? {
                advance(app, ctx);
            }
        }
    }
    Ok(())
}

/// Save writes the document back over its own file, as File › Save does, so automation (a
/// control client's answer, a control request's gate or synthetic input) is judged for
/// `file.save` before it runs: a client allowed to close a document can't use the prompt to
/// write a file its policy keeps it from. A control answer counts as automation even when its
/// services install no session gate (only the command callback). The installed gate (or the
/// services' policy) and the command callback both judge it, and with neither available the
/// Save is refused rather than run unjudged. A control client's `ui.dialog.confirm` calls it with
/// `from_control` before it confirms a Save, so a refusal leaves the question open.
pub(crate) fn authorize_save(app: &PhotocraftApp, from_control: bool) -> photocraft_engine::Result<()> {
    if !(from_control || app.automation_input || app.session.authorize.is_some()) {
        return Ok(());
    }
    let params = json!({});
    let gate = app.session.authorize.or(app.services.automation_authorize);
    if let Some(gate) = gate {
        gate("file.save", &params)?;
    }
    match app.services.automation_command.as_ref() {
        Some(authorize) => authorize("file.save", &params),
        None if gate.is_some() => Ok(()),
        None => Err(photocraft_engine::EngineError::Other("automation command `file.save` is refused: no automation policy is available to judge it".into())),
    }
}

/// The id the control channel knows the prompt by: `ui.inspect` lists it under this id, and `ui.dialog.confirm` and
/// `ui.dialog.cancel` answer it by it (docs/control-protocol.md, #4920, #15544).
pub const CONTROL_ID: &str = "discard";

/// The host's id of the open question, for a control request naming [`CONTROL_ID`].
pub(crate) fn host_id(app: &PhotocraftApp) -> Option<craft::ui::dialog::DialogId> {
    app.framework.dialogs.get::<HostedUnsavedChangesDialog>().map(craft::ui::dialog::StackDialog::id)
}

/// Lists the open question in `dialogs` (the host's `ui.inspect` entries) under [`CONTROL_ID`], its fields adding the
/// command it holds back, the document it asks about, the file that was exported to since its last save, how many are
/// left to answer, the choices `ui.dialog.confirm` takes and the default one.
pub(crate) fn describe(app: &PhotocraftApp, dialogs: &mut Value) {
    let Some(key) = host_id(app).map(|id| id.value().to_string()) else { return };
    let Some(entry) = dialogs.as_array_mut().and_then(|list| list.iter_mut().find(|d| d["id"] == key.as_str())) else { return };
    entry["id"] = json!(CONTROL_ID);
    let Some(p) = app.discard.as_ref() else { return };
    let name = p.docs.first().and_then(|&doc| app.session.tracked(doc)).map(|d| d.doc.name.clone());
    let reverts = p.id == "file.revert";
    let exported = p.docs.first().and_then(|&doc| last_export(app, doc)).map(|(path, unchanged)| json!({"path": path, "unchanged": unchanged}));
    let choices: &[&str] = match (reverts, answered_together(p) > 1 || closes_several(p)) {
        (true, _) => &["dontSave", "cancel"],
        (false, false) => &["save", "dontSave", "cancel"],
        (false, true) => &["save", "saveAll", "dontSave", "dontSaveAll", "cancel"],
    };
    let described = json!({
        "command": p.id,
        "document": name,
        "exported": exported,
        "remaining": p.docs.len(),
        "choices": choices,
        "default": if reverts { "dontSave" } else { "save" },
    });
    match entry.get_mut("fields").and_then(Value::as_object_mut) {
        Some(fields) => fields.extend(described.as_object().cloned().unwrap_or_default()),
        None => entry["fields"] = described,
    }
}

/// The command the prompt holds back and its params, for the automation policy to see before a
/// control client answers it.
pub fn pending_command(app: &PhotocraftApp) -> Option<(String, Value)> {
    app.discard.as_ref().map(|p| (p.id.clone(), p.params.clone()))
}

/// What the question's answer means for the pending prompt.
#[derive(Clone, Copy)]
enum Answer {
    Save,
    Discard,
    Cancel,
}

/// The prompt's answer for a button of the framework question (Revert answers Don't Save).
fn answer_choice(given: UnsavedAnswer) -> Answer {
    match given.answer {
        CloseAnswer::Save => Answer::Save,
        CloseAnswer::DontSave => Answer::Discard,
        CloseAnswer::Cancel => Answer::Cancel,
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
#[path = "discard_order_tests.rs"]
mod order_tests;
