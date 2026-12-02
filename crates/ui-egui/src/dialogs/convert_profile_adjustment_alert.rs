//! The measured RGB8-to-Gray color-adjustment question (#14264, #19228), before dispatch.
//! The pending form retains its preview/action ownership; only a successful answer remembers it.

use craft::behavior::IconId;
use craft::ui::dialog::{PromptAnswer, PromptChoice, StandardPrompt};
use craft::ui::patterns::form_dialogs::ParamResult;
use photocraft_doc::DocId;
use serde_json::{Value, json};

use super::{alerts, filter_dialog};
use crate::PhotocraftApp;

pub(crate) struct ConvertProfileAdjustments {
    doc: DocId,
    result: ParamResult,
    params: Value,
    captured: Value,
    token: Option<u64>,
}

pub(super) fn open(app: &mut PhotocraftApp, result: ParamResult, params: Value, captured: Value, token: Option<u64>) -> Result<Value, String> {
    let doc = app.active_doc_id()?;
    let prompt = StandardPrompt::custom(
        tl!("Converting this RGB image to grayscale will remove Hue/Saturation, Color Balance, Vibrance and Black & White adjustment layers. Continue?")
            .to_owned(),
    )
    .title(tl!("Convert to Profile").to_owned())
    .icon(IconId::new("warning"))
    .button(PromptChoice::Proceed, tl!("OK").to_owned())
    .button(PromptChoice::Cancel, tl!("Cancel").to_owned())
    .button(PromptChoice::Alternate, tl!("Flatten").to_owned())
    .tag(ConvertProfileAdjustments { doc, result, params, captured, token });
    alerts::open_prompt(app, prompt).map_err(|_| "another question is already open".to_owned())?;
    Ok(json!({"pending": true}))
}

pub(crate) fn answer(app: &mut PhotocraftApp, ctx: &egui::Context, answer: &mut PromptAnswer) -> bool {
    let Some(mut pending) = answer.take_tag::<ConvertProfileAdjustments>() else { return false };
    if !matches!(answer.choice, PromptChoice::Proceed | PromptChoice::Alternate) {
        app.filter_preview = None;
        filter_dialog::abandon(app, pending.token);
        return true;
    }
    // An answer stays with its requesting document; closing it cannot redirect the conversion.
    let outcome = (|| {
        app.refocus(pending.doc)?;
        if !photocraft_engine::color_cmds::convert_profile_needs_adjustment_warning(&app.session, &pending.params).map_err(|error| error.to_string())? {
            return Err("the document or conversion has changed; open Convert to Profile again".into());
        }
        let object = pending.params.as_object_mut().ok_or("invalid Convert to Profile parameters")?;
        if answer.choice == PromptChoice::Alternate {
            // Flatten is explicit: use the existing source-profile flatten path. Other answers
            // never flatten implicitly, including the script default `adjustmentLayers:keep`.
            object.insert("flatten".into(), json!(true));
        } else {
            object.insert("adjustmentLayers".into(), json!("discard"));
        }
        filter_dialog::finish(app, ctx, "edit.convertToProfile", pending.params, &pending.captured, &pending.result, pending.token)
    })();
    if outcome.is_err() {
        app.filter_preview = None;
        filter_dialog::abandon(app, pending.token);
    }
    alerts::report(app, outcome);
    true
}
