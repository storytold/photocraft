//! Edit › Convert to Profile asks whether to rasterize smart objects (#14265).
//!
//! The dialog has no "Rasterize Placed" box. With Flatten off and a visible smart object at the top level of the
//! document, OK asks instead: Rasterize (the default), Cancel or Don't Rasterize. Rasterize converts with
//! `rasterizePlaced` on, Don't Rasterize with it off, Cancel converts nothing. The question names the mode change when
//! the destination profile is of another colour mode and the profile change when it is not. Only the dialog asks:
//! `edit.convertToProfile` run with params (scripts, actions, agents, the control channel) keeps `rasterizePlaced`
//! with its default and never asks.

use craft::behavior::IconId;
use craft::ui::dialog::{DialogId, PromptAnswer, PromptChoice, StandardPrompt};
use photocraft_doc::{DocId, LayerContent};
use photocraft_engine::color_cmds::ColorExt as _;
use serde_json::{Value, json};

use super::alerts;
use crate::PhotocraftApp;

/// The command whose dialog asks.
pub(crate) const COMMAND: &str = "edit.convertToProfile";

/// PhotoCraft's own wording; a destination of another colour mode.
const MODE_QUESTION: &str = "Converting to another color mode can change how smart objects look. Rasterize the smart objects first?";
/// PhotoCraft's own wording; a destination of the document's colour mode.
const PROFILE_QUESTION: &str = "Converting to another profile can change how smart objects look. Rasterize the smart objects first?";

/// The tag of the open question: the document it was asked on and the conversion OK would run.
pub(crate) struct ConvertSmartAsk {
    document: DocId,
    revision: u64,
    params: Value,
}

/// Whether OK of the dialog with `params` asks: Flatten is off and a visible smart object sits at the top level of the
/// document. Hidden and nested smart objects were not measured and keep running without a question, except for a device
/// link or abstract profile, which the command refuses for any smart object unless it is rasterized.
pub(crate) fn asks(app: &PhotocraftApp, params: &Value) -> bool {
    if params.get("flatten").and_then(Value::as_bool) == Some(true) || params.get("rasterizePlaced").is_some() {
        return false;
    }
    effect_route(app, params)
        || app.session.active().is_some_and(|st| st.doc.layers.iter().any(|layer| layer.visible && matches!(layer.content, LayerContent::Smart(_))))
}

/// Whether the destination profile `params` names is a device link or abstract profile and the active document has a
/// smart object: the command keeps neither, so the question offers only Rasterize and Cancel.
fn effect_route(app: &PhotocraftApp, params: &Value) -> bool {
    let Some(st) = app.session.active() else { return false };
    let Some(spec) = params.get("profile").and_then(Value::as_str) else { return false };
    app.session.color().resolve(spec, Some(&st.doc), None).is_ok_and(|profile| photocraft_engine::color_cmds::effect_needs_rasterized_placed(&st.doc, &profile))
}

/// Keeps the `rasterizePlaced` of a recorded step in the captured state of the open Convert to Profile editor `command`,
/// as the dialog has no row to hold it. An ordinary open captures nothing, so it asks. Another command, or a step
/// without a boolean `rasterizePlaced`, keeps nothing.
pub(crate) fn keep_recorded(app: &mut PhotocraftApp, command: &str, recorded: &Value) {
    if command != COMMAND {
        return;
    }
    if let Some(rasterize) = recorded.get("rasterizePlaced").and_then(Value::as_bool) {
        app.framework.captured.insert(command.to_owned(), json!({"rasterizePlaced": rasterize}));
    }
}

/// The confirmed `params` of the dialog `command` with the recorded `rasterizePlaced` its editor kept, for OK of a
/// paused step and for Record Again.
pub(crate) fn with_recorded(app: &PhotocraftApp, command: &str, mut params: Value) -> Value {
    if command == COMMAND
        && let Some(rasterize) = crate::dialogs::params::captured(app, command).get("rasterizePlaced").cloned()
    {
        params["rasterizePlaced"] = rasterize;
    }
    params
}

/// Whether the destination profile `params` names is of another colour mode than the active document's. A device link
/// or abstract profile keeps the mode.
fn changes_mode(app: &PhotocraftApp, params: &Value) -> bool {
    if effect_route(app, params) {
        return false;
    }
    let Some(st) = app.session.active() else { return false };
    let Some(spec) = params.get("profile").and_then(Value::as_str) else { return false };
    app.session.color().resolve(spec, Some(&st.doc), None).is_ok_and(|profile| profile.color_space != photocraft_engine::color_cmds::mode_space(st.doc.mode))
}

/// The question for the conversion `params`: it names the mode change when the destination is of another colour mode and
/// the profile change when it is not.
pub(crate) fn question(app: &PhotocraftApp, params: &Value) -> &'static str {
    if changes_mode(app, params) { MODE_QUESTION } else { PROFILE_QUESTION }
}

/// Opens the question for the conversion `params`. A question already open keeps its own parameters: this one is
/// refused with a message instead of being taken for asked. A refusal is also the outcome a control confirm replies with
/// (`reply`).
pub(crate) fn open(app: &mut PhotocraftApp, params: Value) -> Result<DialogId, String> {
    let opened = open_question(app, params);
    if let Err(error) = &opened {
        app.convert_smart_reply = Some(Err(error.clone()));
    }
    opened
}

fn open_question(app: &mut PhotocraftApp, params: Value) -> Result<DialogId, String> {
    let st = app.session.active().ok_or_else(|| tl!("There is no open document.").to_owned())?;
    let (document, revision) = (st.doc.id, st.revision);
    let mut prompt = StandardPrompt::custom(tl!(question(app, &params)))
        .title(tl!("Convert to Profile"))
        .icon(IconId::new("warning"))
        .button(PromptChoice::Proceed, tl!("Rasterize"))
        .button(PromptChoice::Cancel, tl!("Cancel"));
    // The command refuses a device link or abstract profile for a kept smart object, so there is nothing to choose.
    if !effect_route(app, &params) {
        prompt = prompt.button(PromptChoice::Alternate, tl!("Don't Rasterize"));
    }
    let prompt = prompt.tag(ConvertSmartAsk { document, revision, params });
    alerts::open_prompt(app, prompt).map_err(|_| tl!("Another question is open. Answer it first, then choose Convert to Profile again.").to_owned())
}

/// The `PROMPTS` entry: Rasterize and Don't Rasterize run the conversion with `rasterizePlaced` on and off; Cancel runs
/// nothing. `false` for another family's answer.
pub(crate) fn answer(app: &mut PhotocraftApp, _ctx: &egui::Context, answer: &mut PromptAnswer) -> bool {
    let Some(ask) = answer.take_tag::<ConvertSmartAsk>() else { return false };
    let rasterize = match answer.choice {
        PromptChoice::Proceed => true,
        PromptChoice::Alternate => false,
        _ => return true,
    };
    if app.session.active().is_none_or(|st| st.doc.id != ask.document || st.revision != ask.revision) {
        let error = tl!("The document changed. Choose Convert to Profile again.").to_owned();
        app.convert_smart_reply = Some(Err(error.clone()));
        alerts::report_error(app, error);
        return true;
    }
    let mut params = ask.params;
    params["rasterizePlaced"] = json!(rasterize);
    let revealed = crate::layer_reveal::mark(app);
    let history = crate::panels::history::mark(app);
    let result = app.run(COMMAND, params);
    crate::layer_reveal::file(app, revealed);
    crate::panels::history::file(app, history);
    app.convert_smart_reply = Some(result.clone());
    alerts::report(app, result);
    true
}

/// The reply of a control `ui.dialog.confirm` that touched the question: the outcome the answer or the refusal left (the
/// conversion's result or its error), or, when OK opened the question (`before` is the one open when the confirm began),
/// the question itself: `asked`, the `dialog` to answer and its `choices`. `None` when the confirm did not meet the
/// question.
pub(crate) fn reply(app: &mut PhotocraftApp, before: Option<DialogId>) -> Option<Result<Value, String>> {
    if let Some(outcome) = app.convert_smart_reply.take() {
        return Some(outcome);
    }
    let open = alerts::prompt_tagged::<ConvertSmartAsk>(app).filter(|open| Some(*open) != before)?;
    Some(Ok(json!({"asked": "rasterizeSmartObjects", "dialog": open.value().to_string(), "choices": ["rasterize", "dontRasterize", "cancel"]})))
}
