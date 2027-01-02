//! The question the path tools ask before an edit turns a live shape into a regular path
//! (#12768, #13216): "This operation will turn a live shape into a regular path. Continue?", Yes
//! (the default) and No, and a "Don't show again" box kept with the other dialog preferences. Yes
//! runs the command the click or drag would have run; No changes nothing. The Delete Anchor Point
//! tool asks it before `path.deleteAnchor`; Direct Selection's anchor, handle and segment drags
//! and nudges, and Free Transform Points' commit (#16902), ask the same question before their
//! command, sharing its answer preference (`PREF`).
//! Applying a Free Transform box that distorts the shape asks it too (#25350); there No cancels the transform.

use craft::behavior::IconId;
use craft::ui::dialog::{DialogId, PromptAnswer, PromptChoice, StandardPrompt};
use serde_json::Value;

use super::alerts;
use crate::PhotocraftApp;
use crate::direct_select::{DirectSelection, PathRef};
use photocraft_doc::{LayerContent, LayerId};

/// Its "Don't show again", under `Preferences::dialogs`.
pub const PREF: &str = "path.deleteAnchor.liveShape";

const QUESTION: &str = "This operation will turn a live shape into a regular path. Continue?";

/// What the question asked about.
pub(crate) enum LiveShapeAsk {
    Edit(PathEdit),
    /// Applying the Free Transform box of this session (`FreeTransform::id`).
    Transform(u64),
}

/// Running `command` with `params` on `layer`. The layer id means something only in `document`
/// (another may become active meanwhile), and the knot index only in this `revision` of it (an edit
/// meanwhile can shift the anchors).
pub(crate) struct PathEdit {
    layer: u64,
    document: u64,
    revision: u64,
    command: &'static str,
    params: Value,
    /// The selection Yes leaves once `command` ran (the anchors of a copy it makes); a failed command and No keep
    /// the selection as it is.
    select: Option<Box<DirectSelection>>,
}

/// Whether `r` is a live shape layer, such as a rectangle from the Rectangle tool in Shape mode.
fn is_live(app: &PhotocraftApp, r: PathRef) -> bool {
    let PathRef::Layer(id) = r else { return false };
    app.session.active().and_then(|st| st.doc.layer(LayerId(id))).is_some_and(|layer| matches!(&layer.content, LayerContent::Shape(sh) if sh.live.is_some()))
}

/// Ask before `path.deleteAnchor` with `params` runs on `r`. True when the question is open (or
/// already was), so the caller stops; false when the deletion goes ahead: `r` is not a live shape
/// or "Don't show again" was ticked.
pub fn ask(app: &mut PhotocraftApp, r: PathRef, params: &Value) -> bool {
    open(app, r, "Delete Anchor Point", "path.deleteAnchor", params)
}

/// Ask before the Direct Selection edit `command` runs on `r` with `params` (#13216): the same
/// question, buttons, box and shared preference as the Delete Anchor Point tool's. True when the
/// question is open, so the caller stops; false when the edit goes ahead.
/// `select` is the selection Yes leaves after the command ran.
pub fn ask_edit(app: &mut PhotocraftApp, r: PathRef, command: &'static str, params: &Value, select: Option<DirectSelection>) -> bool {
    open_dialog(app, r, "Direct Selection", command, params, select).is_some()
}

/// Ask before the Free Transform box of `session` turns the live shape `layer` into a path. True when the box
/// stays open: for the answer, or, with another question already open, to be applied again after that one. False when it
/// is applied now: the layer is not a live shape or "Don't show again" was ticked.
pub(crate) fn ask_transform(app: &mut PhotocraftApp, layer: u64, session: u64) -> bool {
    if !is_live(app, PathRef::Layer(layer)) || alerts::dismissed(app, PREF) {
        return false;
    }
    // An `Err` is another question already open: Enter asks this one again after it.
    let _ = show(app, "Free Transform", LiveShapeAsk::Transform(session));
    true
}

/// Closes the question about a Free Transform box that ended another way (a script picked a tool): there is nothing
/// left to answer.
pub(crate) fn close_if_box_ended(app: &mut PhotocraftApp) {
    let Some(&LiveShapeAsk::Transform(session)) = alerts::prompt_tag::<LiveShapeAsk>(app) else { return };
    if app.ui.transform.as_ref().is_none_or(|t| t.id != session)
        && let Some(id) = alerts::prompt_tagged::<LiveShapeAsk>(app)
    {
        let ctx = app.ctx().clone();
        app.framework.dialogs.cancel_by_id(&ctx, id);
    }
}

/// [`ask_edit`] for a caller that has to report the question to its own caller (a menu command, the
/// control channel): `None` when the edit goes ahead, `Some(Ok(id))` when the question opened, and
/// `Some(Err(id))` when another question is already open, so this one was not asked.
pub(crate) fn ask_edit_dialog(app: &mut PhotocraftApp, r: PathRef, command: &'static str, params: &Value) -> Option<Result<DialogId, DialogId>> {
    open_dialog(app, r, "Direct Selection", command, params, None)
}

/// The live-shape question about a path edit, when it is open. The one about a Free Transform box doesn't count: its
/// box is still open, so a command run meanwhile applies or ends the box as it does without the question, and the
/// question closes with it ([`close_if_box_ended`]).
pub(crate) fn open_question(app: &PhotocraftApp) -> Option<DialogId> {
    let LiveShapeAsk::Edit(_) = alerts::prompt_tag::<LiveShapeAsk>(app)? else { return None };
    alerts::prompt_tagged::<LiveShapeAsk>(app)
}

/// Why command `id` can't run now: the live-shape question is open and `id` is an engine command
/// that may change the document. Yes applies only to the document as it was asked, so a command run
/// meanwhile (a script, the control channel) would leave the answer with nothing to apply. What the
/// open dialog's menu gate lets through (zoom and fit) and the queries still run.
pub(crate) fn refusal(app: &PhotocraftApp, id: &str) -> Option<String> {
    open_question(app)?;
    let spec = photocraft_engine::commands::find(id)?;
    if query(id, spec.journal) || crate::menus::allows(app, &craft::keymap::CommandRef::new(id)) {
        return None;
    }
    Some(tl!("Answer the open question first.").into())
}

/// Whether `id` only reads: an unjournaled command named as a query. A command not known to be one
/// waits for the answer, so a new command that edits can't slip through.
fn query(id: &str, journal: bool) -> bool {
    const READS: &[&str] = &[
        "document.pixel",
        "document.sampleColor",
        "layer.pickAt",
        "type.hitTest",
        "type.fonts",
        "file.printers",
        "file.print.printers",
        "layer.layerStyle.defaultFor",
        "edit.installedProfiles",
    ];
    !journal && (READS.contains(&id) || id.rsplit('.').next().is_some_and(|last| matches!(last, "list" | "info" | "get" | "inspect")))
}

/// The one question of the family; true when it is open or was already.
fn open(app: &mut PhotocraftApp, r: PathRef, title: &str, command: &'static str, params: &Value) -> bool {
    open_dialog(app, r, title, command, params, None).is_some()
}

/// The one question of the family. `params` are what `app.run` gets when Yes answers: for a
/// Direct Selection edit the target is merged at answer time, as `edits::command` does.
fn open_dialog(
    app: &mut PhotocraftApp,
    r: PathRef,
    title: &str,
    command: &'static str,
    params: &Value,
    select: Option<DirectSelection>,
) -> Option<Result<DialogId, DialogId>> {
    let PathRef::Layer(layer) = r else { return None };
    let (document, revision) = app.session.active().map(|st| (st.doc.id.0, st.revision))?;
    if !is_live(app, r) || alerts::dismissed(app, PREF) {
        return None;
    }
    Some(show(app, title, LiveShapeAsk::Edit(PathEdit { layer, document, revision, command, params: params.clone(), select: select.map(Box::new) })))
}

/// Test helper: the live-shape question is open for the active document, as another command left it.
#[cfg(test)]
pub(crate) fn open_for_test(app: &mut PhotocraftApp) {
    let Some((document, revision)) = app.session.active().map(|st| (st.doc.id.0, st.revision)) else { return };
    let edit = PathEdit { layer: 0, document, revision, command: "path.deleteAnchor", params: Value::Null };
    let _ = show(app, "Delete Anchor Point", LiveShapeAsk::Edit(edit));
}

/// Opens the one question of the family.
fn show(app: &mut PhotocraftApp, title: &str, ask: LiveShapeAsk) -> Result<DialogId, DialogId> {
    let prompt = StandardPrompt::custom(tl!(QUESTION).to_owned())
        .title(tl!(title).to_owned())
        .icon(IconId::new("info"))
        .button(PromptChoice::Proceed, tl!("Yes").to_owned())
        .button(PromptChoice::Cancel, tl!("No").to_owned())
        .dont_show_again()
        .tag(ask);
    // An `Err` is a question already open (this one or another family's): the click waits for it.
    alerts::open_prompt(app, prompt)
}

/// The `PROMPTS` entry: Yes deletes the anchor (for ⌫ / Delete every selected one) in one "Delete Anchor Point" step and keeps a ticked
/// "Don't show again"; No changes nothing. For a transform Yes applies the box and No cancels it.
/// `false` for another family's answer.
pub(crate) fn answer(app: &mut PhotocraftApp, _ctx: &egui::Context, answer: &mut PromptAnswer) -> bool {
    let Some(ask) = answer.take_tag::<LiveShapeAsk>() else { return false };
    let yes = answer.choice == PromptChoice::Proceed;
    let edit = match ask {
        LiveShapeAsk::Edit(edit) => edit,
        LiveShapeAsk::Transform(session) => {
            if crate::transform_tool::answer_live_shape(app, session, yes) && answer.skip {
                alerts::remember_skip(app, PREF);
            }
            return true;
        }
    };
    if !yes {
        return true;
    }
    match confirm(app, edit) {
        Ok(()) if answer.skip => alerts::remember_skip(app, PREF),
        Ok(()) => {}
        Err(error) => alerts::report_error(app, error),
    }
    true
}

/// Free Transform Points' Yes (#16902): the box's transform, one "Transform Points" step, leaving the
/// anchor selection as the box's own commit does. It runs in the document it was asked for: a box left
/// by a tab switch asks while the user's new tab is active, which stays active.
fn transform_points(app: &mut PhotocraftApp, ask: PathEdit) -> Result<(), String> {
    let asked = app.session.documents().iter().find(|st| (st.doc.id.0, st.revision) == (ask.document, ask.revision)).map(|st| st.doc.id);
    let Some(home) = asked else { return Err(tl!("The path changed, so the transform wasn't applied.").into()) };
    let elsewhere = app.active_doc_id().ok() != Some(home);
    // As a box applied in the document it was left in: the user didn't switch to that document.
    let (fill, viewed) = (app.ui.tool_options.crop.fill, app.path_document.clone());
    let done = app.with_document(home, |app| app.run(ask.command, ask.params));
    if elsewhere {
        app.ui.tool_options.crop.fill = fill;
        app.path_document = viewed;
    }
    done.map(|_| ())
}

fn confirm(app: &mut PhotocraftApp, ask: PathEdit) -> Result<(), String> {
    if ask.command == "path.transform" {
        return transform_points(app, ask);
    }
    let stale = app.session.active().map(|st| (st.doc.id.0, st.revision)) != Some((ask.document, ask.revision));
    if stale {
        if ask.command == "path.deleteAnchor" {
            return Err(tl!("No anchor to delete").into());
        }
        // The edit's knot indices belong to the path as it was asked. A path that changed meanwhile
        // edits nothing: today a gesture whose owner moved on commits nothing either, unheard
        // (`edits::apply`).
        return Ok(());
    }
    let r = PathRef::Layer(ask.layer);
    if ask.command == crate::path_components::CUT {
        return crate::path_components::run_cut(app, r, ask.params).map(|_| ()).map_err(|e| e.to_string());
    }
    if ask.command != "path.deleteAnchor" {
        // The edit's Yes runs the gesture's own command as the drag's release would have: one
        // History step, and its anchor selection bound to the revision the answer made.
        // The copy's selection stands in for the one held while the question waited; a refused command gives it back.
        let before = ask.select.map(|copy| std::mem::replace(&mut app.ui.direct_selection, *copy));
        let done = crate::direct_select::edits::command(app, r, ask.command, ask.params);
        if let (Some(before), None) = (before, done) {
            app.ui.direct_selection = before;
        }
        return Ok(());
    }
    // A refused deletion is an `Err` here, so a ticked "Don't show again" is not kept for it.
    if let Some(done) = crate::direct_select::edits::delete_selected_after_question(app, r, &ask.params) {
        return done;
    }
    app.run(ask.command, ask.params)?;
    // The anchors shift: a Direct Selection on this path would point at the wrong ones.
    if app.ui.direct_selection.target.as_ref() == Some(&r) {
        app.ui.direct_selection = DirectSelection { target: Some(r), ..Default::default() };
    }
    Ok(())
}
