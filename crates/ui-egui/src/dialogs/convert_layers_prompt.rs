//! Layer › Smart Objects › Convert to Layers on a scaled, rotated, skewed or distorted smart
//! object asks first whether to keep the transform (#18468): Yes (the default) keeps it, No
//! unpacks the contents at their own size, centred where the object sits, Cancel changes nothing.
//! A ticked "Don't show again" is kept only with Yes, so later conversions keep the transform
//! without asking, as the command does by default. Automation, `engine.execute` and a run that
//! already names `retainTransforms` never ask.

use craft::ui::dialog::{PromptAnswer, PromptChoice, StandardPrompt};
use serde_json::{Value, json};

use super::alerts;
use crate::PhotocraftApp;

pub(crate) const PREF: &str = "layer.smartObjects.convertToLayers.retainTransforms";
const COMMAND: &str = "layer.smartObjects.convertToLayers";

/// The command's own parameters, held while the question is open; the answer runs them only in
/// the document and revision they were asked in.
pub(crate) struct RetainTransforms {
    doc: u64,
    revision: u64,
    params: Value,
}

pub fn intercept(app: &mut PhotocraftApp, command: &str, params: &Value) -> Option<Result<Value, String>> {
    if command != COMMAND
        || app.automation_input
        || app.programmatic_playback
        || params.get("retainTransforms").is_some_and(|v| !v.is_null())
        || alerts::dismissed(app, PREF)
    {
        return None;
    }
    let layer = photocraft_engine::cmd::layer_param(&app.session, params).ok()?;
    let state = app.session.active()?;
    if !photocraft_engine::smart_cmds::asks_to_retain_transforms(&state.doc, state.doc.layer(layer)?) {
        return None;
    }
    let tag = RetainTransforms { doc: state.doc.id.0, revision: state.revision, params: params.clone() };
    let prompt = StandardPrompt::custom(tl!("Keep the smart object's transform on the converted layers?").to_owned())
        .title(tl!("Convert to Layers").to_owned())
        .button(PromptChoice::Proceed, tl!("Yes").to_owned())
        .button(PromptChoice::Alternate, tl!("No").to_owned())
        .button(PromptChoice::Cancel, tl!("Cancel").to_owned())
        .dont_show_again()
        .tag(tag);
    Some(match alerts::open_prompt(app, prompt) {
        Ok(id) => Ok(json!({"dialog": id.value(), "confirmationPending": true})),
        Err(_) => Err(tl!("Answer the open question first, then convert the smart object again.").to_owned()),
    })
}

/// The `PROMPTS` entry. `false` for another family's answer.
pub(crate) fn answer(app: &mut PhotocraftApp, _ctx: &egui::Context, answer: &mut PromptAnswer) -> bool {
    let Some(pending) = answer.take_tag::<RetainTransforms>() else { return false };
    let retain = match answer.choice {
        PromptChoice::Proceed => true,
        PromptChoice::Alternate => false,
        _ => return true,
    };
    match confirm(app, pending, retain) {
        Ok(_) if retain && answer.skip => alerts::remember_skip(app, PREF),
        Ok(_) => {}
        Err(error) => alerts::report_error(app, error),
    }
    true
}

/// Yes runs the parameters as they were, so a recorded step stays the plain Convert to Layers it
/// was before the question existed; No adds `retainTransforms: false`.
fn confirm(app: &mut PhotocraftApp, pending: RetainTransforms, retain: bool) -> Result<Value, String> {
    let state = app.session.active().ok_or(tl!("The document is closed"))?;
    if (pending.doc, pending.revision) != (state.doc.id.0, state.revision) {
        return Err(tl!("The document changed. Please convert the smart object again.").into());
    }
    let mut params = pending.params;
    if !retain {
        match params.as_object_mut() {
            Some(fields) => {
                fields.insert("retainTransforms".into(), json!(false));
            }
            None => params = json!({"retainTransforms": false}),
        }
    }
    app.run_command(COMMAND, params)
}

#[cfg(test)]
#[path = "convert_layers_prompt_tests.rs"]
mod tests;
