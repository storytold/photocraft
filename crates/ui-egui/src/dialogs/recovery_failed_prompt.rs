//! A recovery entry that failed to load is offered for discarding (#22358). The entry stays on disk
//! when a launch cannot read it, so without a way to remove it the same error came back on every
//! start. The prompt names the document and the error; Discard removes just that entry, Keep leaves
//! it for the next launch.
//!
//! The prompt is a `StandardPrompt` on the dialog host: `ui.inspect` shows it, `ui.dialog.confirm`
//! discards the entry and `ui.dialog.cancel` keeps it.

use craft::ui::dialog::{PromptAnswer, PromptChoice, StandardPrompt};

use super::alerts;
use crate::PhotocraftApp;

/// What the prompt asked about: the recovery entry `key`, of the document called `name`.
pub(crate) struct RecoveryFailed {
    key: String,
    name: String,
}

/// Opens the prompt for the entry `key` (`name`) that failed with `error`. `false` when another prompt
/// is open: the caller asks again later.
pub(crate) fn ask(app: &mut PhotocraftApp, key: &str, name: &str, error: &str) -> bool {
    let template =
        "Recovering {name} failed: {error}\n\nDiscard this recovery entry? If you keep it, PhotoCraft tries to recover it again the next time it starts.";
    let message = crate::i18n::fmt(tl!(template), &[("name", name), ("error", error)]);
    let prompt = StandardPrompt::custom(message)
        .title(tl!("Recovery"))
        .button(PromptChoice::Proceed, tl!("Discard"))
        .button(PromptChoice::Cancel, tl!("Keep"))
        .tag(RecoveryFailed { key: key.to_owned(), name: name.to_owned() });
    alerts::open_prompt(app, prompt).is_ok()
}

/// The `PROMPTS` entry: Discard removes the entry through the recovery service; anything else keeps it.
/// `false` for another family's answer.
pub(crate) fn answer(app: &mut PhotocraftApp, _ctx: &egui::Context, answer: &mut PromptAnswer) -> bool {
    let Some(asked) = answer.take_tag::<RecoveryFailed>() else { return false };
    if answer.choice != PromptChoice::Proceed {
        return true;
    }
    let Some(discard) = app.services.discard_recovery_entry.as_mut() else { return true };
    match discard(&asked.key) {
        Ok(()) => {
            let template = "Discarded the recovery entry of {name}";
            app.ui.status = crate::i18n::fmt(tl!(template), &[("name", &asked.name)]);
            app.ui.status_error = false;
        }
        Err(error) => {
            let template = "The recovery entry of {name} could not be discarded: {error}";
            crate::notices::error(app, crate::i18n::fmt(tl!(template), &[("name", &asked.name), ("error", &error)]));
        }
    }
    true
}
