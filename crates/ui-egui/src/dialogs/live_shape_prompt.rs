//! The question the path tools ask before an edit turns a live shape into a regular path
//! (#12768, #13216): "This operation will turn a live shape into a regular path. Continue?", Yes
//! (the default) and No, and a "Don't show again" box kept with the other dialog preferences. Yes
//! runs the command the click or drag would have run; No changes nothing. The Delete Anchor Point
//! tool asks it before `path.deleteAnchor`; Direct Selection's anchor, handle and segment drags
//! and nudges ask the same question before their command, sharing its answer preference (`PREF`).
//! Applying a Free Transform box that distorts the shape asks it too (#25350); there No cancels the transform.

use craft::behavior::IconId;
use craft::ui::dialog::{PromptAnswer, PromptChoice, StandardPrompt};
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

/// Ask before the Free Transform box of `session` turns the live shape `layer` into a path. True when the box
/// stays open: for the answer, or, with another question already open, to be applied again after that one. False when it
/// is applied now: the layer is not a live shape or "Don't show again" was ticked.
pub(crate) fn ask_transform(app: &mut PhotocraftApp, layer: u64, session: u64) -> bool {
    if !is_live(app, PathRef::Layer(layer)) || alerts::dismissed(app, PREF) {
        return false;
    }
    show(app, "Free Transform", LiveShapeAsk::Transform(session));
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

/// The question before a path edit. `params` are what `app.run` gets when Yes answers: for a
/// Direct Selection edit the target is merged at answer time, as `edits::command` does.
fn open(app: &mut PhotocraftApp, r: PathRef, title: &str, command: &'static str, params: &Value) -> bool {
    let PathRef::Layer(layer) = r else { return false };
    let Some((document, revision)) = app.session.active().map(|st| (st.doc.id.0, st.revision)) else { return false };
    if !is_live(app, r) || alerts::dismissed(app, PREF) {
        return false;
    }
    show(app, title, LiveShapeAsk::Edit(PathEdit { layer, document, revision, command, params: params.clone() }));
    true
}

/// Opens the one question of the family.
fn show(app: &mut PhotocraftApp, title: &str, ask: LiveShapeAsk) {
    let prompt = StandardPrompt::custom(tl!(QUESTION).to_owned())
        .title(tl!(title).to_owned())
        .icon(IconId::new("info"))
        .button(PromptChoice::Proceed, tl!("Yes").to_owned())
        .button(PromptChoice::Cancel, tl!("No").to_owned())
        .dont_show_again()
        .tag(ask);
    // An `Err` is a question already open (this one or another family's): the click waits for it.
    let _ = alerts::open_prompt(app, prompt);
}

/// The `PROMPTS` entry: Yes deletes the anchor in one "Delete Anchor Point" step and keeps a ticked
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

fn confirm(app: &mut PhotocraftApp, ask: PathEdit) -> Result<(), String> {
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
