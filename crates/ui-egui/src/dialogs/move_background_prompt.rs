use craft::ui::dialog::{PromptAnswer, PromptChoice, StandardPrompt};
use serde_json::json;

use super::alerts;
use crate::PhotocraftApp;
use crate::move_lock::{BackgroundTarget, background_target};

pub(crate) fn open(app: &mut PhotocraftApp, target: BackgroundTarget) {
    let prompt = StandardPrompt::custom(
        tl!(
            "A Background layer cannot be moved, reordered, or given a different blending mode or opacity. Convert it to a normal layer to make those changes."
        )
        .to_owned(),
    )
    .title(tl!("PhotoCraft").to_owned())
    .button(PromptChoice::Proceed, tl!("Convert to Normal Layer").to_owned())
    .button(PromptChoice::Cancel, tl!("Cancel").to_owned())
    .tag(target);
    let _ = alerts::open_prompt(app, prompt);
}

pub(crate) fn answer(app: &mut PhotocraftApp, _ctx: &egui::Context, answer: &mut PromptAnswer) -> bool {
    let Some(target) = answer.take_tag::<BackgroundTarget>() else { return false };
    if answer.choice == PromptChoice::Proceed {
        let result = if background_target(app) == Some(target) {
            app.run_command("layer.new.layerFromBackground", json!({}))
        } else {
            Err(tl!("The Background layer changed. Drag it again to convert it.").to_owned())
        };
        alerts::report(app, result);
    }
    true
}
