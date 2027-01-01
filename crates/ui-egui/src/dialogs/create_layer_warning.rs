//! Confirm separating an Inner Bevel from its layer before the menu commits any pending edit.
use super::alerts;
use crate::PhotocraftApp;
use craft::behavior::IconId;
use craft::ui::dialog::{DialogId, PromptAnswer, PromptChoice, StandardPrompt};
use photocraft_doc::effects::{BevelStyle, Effect};
use photocraft_doc::{DocId, LayerId};
use serde_json::{Value, json};

const COMMAND: &str = "layer.layerStyle.createLayer";
pub(crate) const PREF: &str = "layer.layerStyle.createLayer.warning";

#[derive(PartialEq)]
pub(crate) struct CreateLayer {
    doc: DocId,
    revision: u64,
    layer: LayerId,
}

fn target(app: &PhotocraftApp) -> Option<CreateLayer> {
    let st = app.session.active()?;
    let layer = st.active_layer?;
    let effects = &st.doc.layer(layer)?.effects;
    let bevel = effects.items.iter().any(|e| matches!(e, Effect::BevelEmboss(b) if b.enabled && b.style == BevelStyle::InnerBevel));
    (effects.enabled && bevel).then_some(CreateLayer { doc: st.doc.id, revision: st.revision, layer })
}

pub(crate) fn ask(app: &mut PhotocraftApp, id: &str, params: &Value) -> Option<Result<DialogId, String>> {
    if id != COMMAND
        || app.control_invoked
        || app.automation_input
        || app.programmatic_playback
        || !(params.is_null() || params.as_object().is_some_and(|p| p.is_empty()))
        || alerts::dismissed(app, PREF)
        || crate::enable_rules::refusal(app, id, params).is_some()
    {
        return None;
    }
    let prompt = StandardPrompt::custom(tl!("The inner bevel may look different when the effects become separate layers. Continue?"))
        .title(tl!("Create Layer"))
        .icon(IconId::new("warning"))
        .button(PromptChoice::Proceed, tl!("OK"))
        .button(PromptChoice::Cancel, tl!("Cancel"))
        .dont_show_again()
        .tag(target(app)?);
    Some(alerts::open_prompt(app, prompt).map_err(|_| tl!("Answer the open question before creating layers.").to_owned()))
}

pub(crate) fn answer(app: &mut PhotocraftApp, ctx: &egui::Context, answer: &mut PromptAnswer) -> bool {
    let Some(asked) = answer.take_tag::<CreateLayer>() else { return false };
    if answer.choice != PromptChoice::Proceed {
        return true;
    }
    if target(app).as_ref() != Some(&asked) {
        alerts::report_error(app, tl!("No layers were created because the document or selected layer changed."));
        return true;
    }
    // Naming the confirmed layer resumes the normal command path without asking a second time.
    match crate::menus::invoke(app, ctx, COMMAND, json!({"layer":asked.layer.0})) {
        Ok(_) if answer.skip => alerts::remember_skip(app, PREF),
        Ok(_) => {}
        Err(error) => alerts::report_error(app, error),
    }
    true
}
