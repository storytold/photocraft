//! The question the path tools ask before an edit turns a live shape into a regular path
//! (#12768, #13216): "This operation will turn a live shape into a regular path. Continue?", Yes
//! (the default) and No, and a "Don't show again" box kept with the other dialog preferences. Yes
//! runs the command the click or drag would have run; No changes nothing. The Delete Anchor Point
//! tool asks it before `path.deleteAnchor`; Direct Selection's anchor, handle and segment drags
//! and nudges, and Free Transform Points' commit (#16902), ask the same question before their
//! command, sharing its answer preference (`PREF`).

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

/// What the question asked about: running `command` with `params` on `layer`. The layer id means
/// something only in `document` (another may become active meanwhile), and the knot index only in
/// this `revision` of it (an edit meanwhile can shift the anchors).
pub(crate) struct LiveShapeAsk {
    layer: u64,
    document: u64,
    revision: u64,
    command: &'static str,
    params: Value,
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
pub fn ask_edit(app: &mut PhotocraftApp, r: PathRef, command: &'static str, params: &Value) -> bool {
    open(app, r, "Direct Selection", command, params)
}

/// [`ask_edit`] for a caller that has to report the question to its own caller (a menu command, the
/// control channel): `None` when the edit goes ahead, `Some(Ok(id))` when the question opened, and
/// `Some(Err(id))` when another question is already open, so this one was not asked.
pub(crate) fn ask_edit_dialog(app: &mut PhotocraftApp, r: PathRef, command: &'static str, params: &Value) -> Option<Result<DialogId, DialogId>> {
    open_dialog(app, r, "Direct Selection", command, params)
}

/// The live-shape question, when it is open.
pub(crate) fn open_question(app: &PhotocraftApp) -> Option<DialogId> {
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
    open_dialog(app, r, title, command, params).is_some()
}

/// The one question of the family. `params` are what `app.run` gets when Yes answers: for a
/// Direct Selection edit the target is merged at answer time, as `edits::command` does.
fn open_dialog(app: &mut PhotocraftApp, r: PathRef, title: &str, command: &'static str, params: &Value) -> Option<Result<DialogId, DialogId>> {
    let PathRef::Layer(layer) = r else { return None };
    let (document, revision) = app.session.active().map(|st| (st.doc.id.0, st.revision))?;
    if !is_live(app, r) || alerts::dismissed(app, PREF) {
        return None;
    }
    let prompt = StandardPrompt::custom(tl!(QUESTION).to_owned())
        .title(tl!(title).to_owned())
        .icon(IconId::new("info"))
        .button(PromptChoice::Proceed, tl!("Yes").to_owned())
        .button(PromptChoice::Cancel, tl!("No").to_owned())
        .dont_show_again()
        .tag(LiveShapeAsk { layer, document, revision, command, params: params.clone() });
    // An `Err` is a question already open (this one or another family's): the click waits for it.
    Some(alerts::open_prompt(app, prompt))
}

/// The `PROMPTS` entry: Yes deletes the anchor in one "Delete Anchor Point" step and keeps a ticked
/// "Don't show again"; No changes nothing. `false` for another family's answer.
pub(crate) fn answer(app: &mut PhotocraftApp, _ctx: &egui::Context, answer: &mut PromptAnswer) -> bool {
    let Some(ask) = answer.take_tag::<LiveShapeAsk>() else { return false };
    if answer.choice != PromptChoice::Proceed {
        return true;
    }
    match confirm(app, ask) {
        Ok(()) if answer.skip => alerts::remember_skip(app, PREF),
        Ok(()) => {}
        Err(error) => alerts::report_error(app, error),
    }
    true
}

/// Free Transform Points' Yes (#16902): the box's transform, one "Transform Points" step, leaving the
/// anchor selection as the box's own commit does. It runs in the document it was asked for: a box left
/// by a tab switch asks while the user's new tab is active, which stays active.
fn transform_points(app: &mut PhotocraftApp, ask: LiveShapeAsk) -> Result<(), String> {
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

fn confirm(app: &mut PhotocraftApp, ask: LiveShapeAsk) -> Result<(), String> {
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
    if ask.command != "path.deleteAnchor" {
        // The edit's Yes runs the gesture's own command as the drag's release would have: one
        // History step, and its anchor selection bound to the revision the answer made.
        crate::direct_select::edits::command(app, r, ask.command, ask.params);
        return Ok(());
    }
    app.run(ask.command, ask.params)?;
    // The anchors shift: a Direct Selection on this path would point at the wrong ones.
    if app.ui.direct_selection.target.as_ref() == Some(&r) {
        app.ui.direct_selection = DirectSelection { target: Some(r), ..Default::default() };
    }
    Ok(())
}
