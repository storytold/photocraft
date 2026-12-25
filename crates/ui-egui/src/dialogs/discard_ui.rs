//! Save / Don't Save / Cancel prompt for actions that would throw away unsaved changes: closing
//! documents, Revert, and leaving the app (File › Exit or the window's close button).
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

const EXIT: &str = "file.exit";

/// An action waiting on the user, and the dirty documents still to ask about.
pub struct Prompt {
    id: String,
    params: Value,
    /// The document the command was aimed at (`document` param, else the active one), if it has one.
    target: Option<DocId>,
    /// Save may temporarily activate an inactive target; its close keeps the request's original identity.
    original_active: Option<DocId>,
    docs: Vec<DocId>,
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
    /// The Free Transform box (its id) that was open in the active document when the prompt came up,
    /// which may show another document: Cancel goes back to the box while it is open.
    left_box: Option<u64>,
    /// `left_box` couldn't be applied when its document was left: it stays open.
    box_refused: bool,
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

/// The command's target document and the unsaved documents it would discard (empty for commands
/// that discard nothing).
fn discarded(app: &PhotocraftApp, id: &str, params: &Value) -> (Option<DocId>, Vec<DocId>) {
    let docs = app.session.documents();
    let target = params.get("document").and_then(Value::as_u64).map(|i| i as usize).or(app.session.active_index());
    let transform = crate::transform_tool::unsaved_transform(app);
    let mut dirty: Vec<_> =
        affected(app, id, target).into_iter().filter_map(|i| docs.get(i)).filter(|d| d.is_dirty() || Some(d.doc.id) == transform).map(|d| d.doc.id).collect();
    dirty.sort_by_key(|id| Some(*id) != transform);
    (target.and_then(|i| docs.get(i)).map(|d| d.doc.id), dirty)
}

/// The tab indices the command closes, relative to its target tab.
fn affected(app: &PhotocraftApp, id: &str, target: Option<usize>) -> Vec<usize> {
    let count = app.session.documents().len();
    match reach(id) {
        Some(Reach::Target) => target.into_iter().collect(),
        Some(Reach::AllButTarget) => (0..count).filter(|&i| Some(i) != target).collect(),
        Some(Reach::All) => (0..count).collect(),
        None => Vec::new(),
    }
}

/// Close All / Close Others over clean documents, some of which are being saved. Closing a tab
/// cancels its jobs, so each saving tab is held until its save succeeds (a failed or canceled
/// save leaves it open) and the other tabs close now. False when no affected tab is saving.
fn close_clean_when_saved(app: &mut PhotocraftApp, id: &str, params: &Value) -> bool {
    let target = params.get("document").and_then(Value::as_u64).map(|i| i as usize).or(app.session.active_index());
    let ids: Vec<DocId> = affected(app, id, target).into_iter().filter_map(|i| app.session.documents().get(i)).map(|d| d.doc.id).collect();
    let saving: Vec<DocId> = ids.iter().copied().filter(|&doc| crate::jobs_ui::close_when_saved(app, doc)).collect();
    if saving.is_empty() {
        return false;
    }
    let ctx = app.ctx().clone();
    for doc in ids.into_iter().filter(|doc| !saving.contains(doc)) {
        // Each close shifts the tabs after it: look the tab up again.
        let Some(i) = index_of(app, doc) else { continue };
        if let Err(e) = crate::menus::invoke_unguarded(app, &ctx, "file.close", json!({"document": i})) {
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
            "file.close" => params.get("save").is_none_or(Value::is_null) && target.is_some_and(|doc| crate::jobs_ui::close_when_saved(app, doc)),
            "file.closeAll" | "file.closeOthers" => close_clean_when_saved(app, id, params),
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
    // A prompt that replaces this one (quitting over a pending close) may have left the box already.
    let open_box = app.ui.transform.as_ref().filter(|_| crate::transform_tool::transform_document(app) == app.active_doc_id().ok());
    let left_box = open_box.map(|t| t.id).or_else(|| app.discard.as_ref().and_then(|p| p.left_box));
    let prompt = Prompt {
        id: id.to_string(),
        params: params.clone(),
        target,
        original_active: app.session.active().map(|state| state.doc.id),
        docs,
        asked: None,
        auto: None,
        auto_answered: None,
        auto_control: false,
        transform_save: None,
        left_box,
        box_refused: false,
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

/// Puts up `prompt`. One over several documents shows the document it asks about first; each
/// later one is shown as it comes up (see [`advance`]).
fn ask(app: &mut PhotocraftApp, mut prompt: Prompt) {
    contents_first(app, &mut prompt);
    if !matches!(reach(&prompt.id), Some(Reach::Target)) {
        show_tab(app, prompt.docs.first().copied());
    }
    app.discard = Some(prompt);
}

/// Asks about the unsaved Edit Contents documents of the document at the front before that one,
/// the innermost first: Save puts them into its smart object, which is no longer there to take
/// them once the document was saved and closed. One the prompt did not cover yet (saving its own
/// contents changed it) is asked about afresh.
fn contents_first(app: &PhotocraftApp, prompt: &mut Prompt) {
    let kept = match reach(&prompt.id) {
        Some(Reach::All) => None,
        Some(Reach::AllButTarget) => prompt.target,
        Some(Reach::Target) | None => return,
    };
    let holder = |doc: DocId| app.session.smart_links.iter().find(|l| l.child == doc).map(|l| l.parent);
    while let Some(&front) = prompt.docs.first() {
        let mut unsaved = app.session.documents().iter().filter(|d| d.is_dirty()).map(|d| d.doc.id);
        let contents = unsaved.find(|&doc| Some(doc) != kept && std::iter::successors(holder(doc), |&d| holder(d)).any(|d| d == front));
        let Some(contents) = contents else { return };
        if !prompt.docs.contains(&contents) {
            (prompt.auto, prompt.auto_answered, prompt.auto_control) = (None, None, false);
        }
        prompt.docs.retain(|&doc| doc != contents);
        prompt.docs.insert(0, contents);
    }
}

/// Makes `doc` the active tab, if it is still open.
fn show_tab(app: &mut PhotocraftApp, doc: Option<DocId>) {
    if let Some(i) = doc.and_then(|d| index_of(app, d)) {
        app.session.set_active(i);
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
    let original_active = p.original_active;
    let answered = (!p.docs.is_empty()).then(|| p.docs.remove(0));
    let (mut next, one_by_one) = (p.docs.first().copied(), !matches!(reach(&p.id), Some(Reach::Target)));
    // Close All, Close Others and quitting close each document once it is answered, as Photoshop
    // does, and show the next one asked about: otherwise the tab just answered stays up and it
    // looks like it is being asked about again (#2547). Cancel then keeps only the unanswered ones.
    if one_by_one {
        if let Some(i) = answered.and_then(|d| index_of(app, d))
            && let Err(e) = invoke_after_prompt(app, ctx, "file.close", json!({"document": i}), original_active)
        {
            app.ui.status = e;
            app.ui.status_error = true;
        }
        if let Some(mut p) = app.discard.take() {
            contents_first(app, &mut p);
            next = p.docs.first().copied();
            app.discard = Some(p);
        }
        show_tab(app, next);
    }
    if next.is_some() {
        return;
    }
    // A save or close hook may have dirtied a document that was clean when the prompt opened (or
    // made a new one): ask about those before the final close, which discards without checking.
    if one_by_one && let Some(p) = app.discard.as_ref() {
        let (id, target) = (p.id.clone(), p.target);
        let rest: Vec<DocId> = app
            .session
            .documents()
            .iter()
            .filter(|d| d.is_dirty() && (matches!(reach(&id), Some(Reach::All)) || Some(d.doc.id) != target))
            .map(|d| d.doc.id)
            .collect();
        if !rest.is_empty() {
            if let Some(mut p) = app.discard.take() {
                p.docs = rest;
                // Apply to All covered the documents asked about; these are asked about afresh.
                (p.auto, p.auto_answered, p.auto_control) = (None, None, false);
                ask(app, p);
            }
            return;
        }
    }
    let Some(Prompt { id, mut params, target, original_active, .. }) = app.discard.take() else { return };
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
    if let Err(e) = invoke_after_prompt(app, ctx, &id, params, original_active) {
        app.ui.status = e;
        app.ui.status_error = true;
    }
}

/// Carry the request's identity without changing which tab Save or a hook left active.
/// Restore an enclosing close context even when invocation refuses the close.
fn invoke_after_prompt(app: &mut PhotocraftApp, ctx: &egui::Context, id: &str, params: Value, original_active: Option<DocId>) -> Result<Value, String> {
    let previous = app.close_request_active.replace(original_active);
    let result = crate::menus::invoke_unguarded(app, ctx, id, params);
    app.close_request_active = previous;
    result
}

/// Saves `doc`; true once it is saved. A document without a file to write back to asks where in
/// the save dialog: the prompt then hides until it is answered, and moves on only if it saved.
fn save(app: &mut PhotocraftApp, ctx: &egui::Context, doc: DocId, from_control: bool) -> Result<bool, String> {
    let Some(i) = index_of(app, doc) else { return Ok(false) };
    app.session.set_active(i);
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
            let saved = saved.map_err(couldnt_save)?;
            saved_document(app, &ctx, doc);
            Ok(saved)
        });
        return Ok(false);
    }
    match saved {
        // A Save Document script may have edited the document after it was written: still dirty.
        // A write the platform can't confirm (a web download) leaves it dirty too, and counts.
        Ok(_) => Ok(!app.save_options_open()
            && !app.saving()
            && index_of(app, doc).is_some_and(|i| app.services.write_unconfirmed || !app.session.documents()[i].is_dirty())),
        Err(e) if e == crate::file_dialog::CANCELLED => Ok(false),
        Err(e) => Err(couldnt_save(e)),
    }
}

/// Whether the open transform box is the one whose document the prompt left.
fn left_box_open(app: &PhotocraftApp) -> bool {
    let left = app.discard.as_ref().and_then(|prompt| prompt.left_box);
    left.is_some() && left == app.ui.transform.as_ref().map(|t| t.id)
}

/// Keeps the open transform box, whose commit was refused with its document left, while a prompt is
/// up: the prompt switched documents, not the user, who may still cancel. False when it didn't.
pub(crate) fn keep_refused_box(app: &mut PhotocraftApp) -> bool {
    let left = left_box_open(app);
    if let Some(prompt) = app.discard.as_mut().filter(|_| left) {
        prompt.box_refused = true;
    }
    left
}

/// Whether the open transform box is one the prompt keeps (see [`keep_refused_box`]).
pub(crate) fn keeps_open_box(app: &PhotocraftApp) -> bool {
    left_box_open(app) && app.discard.as_ref().is_some_and(|prompt| prompt.box_refused)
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
/// Copies and failed writes leave the doc dirty; so does any write when it is unconfirmed.
pub(crate) fn saved_document(app: &mut PhotocraftApp, ctx: &egui::Context, doc: DocId) {
    // Still the prompt that asked (quitting may have replaced it meanwhile).
    if !app.save_options_open()
        && app.discard.as_ref().and_then(|p| p.docs.first()) == Some(&doc)
        && index_of(app, doc).is_some_and(|i| app.services.write_unconfirmed || !app.session.documents()[i].is_dirty())
    {
        advance(app, ctx);
    }
}

/// Resume a Close requested while a clean document was saving. A save hook may have since edited
/// the document, closed it, or shifted its tab, so resolve its id and check for unsaved work again.
pub(crate) fn close_saved_document(app: &mut PhotocraftApp, ctx: &egui::Context, doc: DocId) {
    let Some(i) = index_of(app, doc) else { return };
    let params = json!({"document": i});
    if !intercept(app, "file.close", &params)
        && let Err(e) = crate::menus::invoke_unguarded(app, ctx, "file.close", params)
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
    // "Apply to All" answers the rest one document per frame, as Photoshop does. A document that
    // comes back (its save was cancelled or failed) is asked about normally again, so a save that
    // can't succeed never repeats on its own.
    // An Apply to All a control client chose keeps judging each Save as that client's.
    match app.discard.as_ref().and_then(|p| p.auto.map(|a| (a, p.auto_answered == Some(doc), p.auto_control))) {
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
        }
        if apply_to_all {
            apply_to_rest(app, doc, answer, from_control);
        }
        if let Err(e) = apply(app, ctx, doc, answer, from_control) {
            app.ui.status = e.to_string();
            app.ui.status_error = true;
        }
        return;
    }
    if !app.framework.dialogs.is_open::<HostedUnsavedChangesDialog>() {
        let remaining = app.discard.as_ref().map_or(1, |p| p.docs.len());
        // Apply to All is offered only while several documents are left, and never for a revert:
        // the dialog decides from `remaining` and the scope.
        app.framework.dialogs.open(HostedUnsavedChangesDialog::new(UnsavedChangesDialog::new(scope, name).remaining(remaining)));
        if let Some(p) = app.discard.as_mut() {
            p.asked = Some(doc);
        }
    }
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
        Answer::Cancel => {
            // Also while its commit still runs: one refused later keeps the box only in the active document.
            if left_box_open(app) {
                show_tab(app, crate::transform_tool::transform_document(app));
            }
            app.discard = None;
        }
        Answer::Discard => advance(app, ctx),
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
/// command it holds back, the document it asks about, how many are left to answer, the choices `ui.dialog.confirm`
/// takes and the default one.
pub(crate) fn describe(app: &PhotocraftApp, dialogs: &mut Value) {
    let Some(key) = host_id(app).map(|id| id.value().to_string()) else { return };
    let Some(entry) = dialogs.as_array_mut().and_then(|list| list.iter_mut().find(|d| d["id"] == key.as_str())) else { return };
    entry["id"] = json!(CONTROL_ID);
    let Some(p) = app.discard.as_ref() else { return };
    let name = p.docs.first().and_then(|&doc| index_of(app, doc)).and_then(|i| app.session.documents().get(i)).map(|d| d.doc.name.clone());
    let reverts = p.id == "file.revert";
    let choices: &[&str] = match (reverts, p.docs.len() > 1) {
        (true, _) => &["dontSave", "cancel"],
        (false, false) => &["save", "dontSave", "cancel"],
        (false, true) => &["save", "saveAll", "dontSave", "dontSaveAll", "cancel"],
    };
    let described = json!({
        "command": p.id,
        "document": name,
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
