//! Edit › Purge › Clipboard, Histories and All ask before they delete something that cannot be brought back (#29699).
//! `engine.execute`, injected input and action playback are never asked; `ui.menu.invoke` is, like a menu click.

use craft::behavior::IconId;
use craft::ui::dialog::{DialogId, PromptAnswer, PromptChoice, StandardPrompt};
use serde_json::{Value, json};

use super::alerts;
use crate::PhotocraftApp;

/// The one "Don't show again" of the three entries, under `Preferences::dialogs`.
pub const PREF: &str = "edit.purge.confirmation";

const CLIPBOARD: &str = "edit.purge.clipboard";
const HISTORIES: &str = "edit.purge.histories";
const ALL: &str = "edit.purge.all";

/// The purge command the open question holds back.
pub(crate) struct PurgeAsk(&'static str);

/// The purge that command `id` is, when it asks first: it came through `menus::invoke` without parameters, it has a
/// clipboard or a history to delete, and "Don't show again" was not ticked. All with only render caches to drop runs without a question.
pub(crate) fn asks(app: &PhotocraftApp, id: &str, params: &Value) -> Option<&'static str> {
    let command = [CLIPBOARD, HISTORIES, ALL].into_iter().find(|command| *command == id)?;
    let plain = params.is_null() || params.as_object().is_some_and(|object| object.is_empty());
    if !plain || app.automation_input || app.programmatic_playback || alerts::dismissed(app, PREF) {
        return None;
    }
    // A held Type box drag becomes a history step once it is applied.
    let clipboard = command != HISTORIES && app.session.is_enabled(CLIPBOARD);
    let histories = command != CLIPBOARD && (app.session.is_enabled(HISTORIES) || app.type_box_preview.is_some());
    (clipboard || histories).then_some(command)
}

/// Opens the question for `command`; refused while another question is open.
pub(crate) fn open(app: &mut PhotocraftApp, command: &'static str) -> Result<DialogId, String> {
    let prompt = StandardPrompt::custom(tl!("A purge cannot be undone. Purge anyway?").to_owned())
        .title(tl!("Purge").to_owned())
        .icon(IconId::new("warning"))
        .button(PromptChoice::Proceed, tl!("OK").to_owned())
        .button(PromptChoice::Cancel, tl!("Cancel").to_owned())
        .dont_show_again()
        .tag(PurgeAsk(command));
    alerts::open_prompt(app, prompt).map_err(|_| tl!("Answer the open question first.").to_owned())
}

/// The purge OK on the open question `id` runs, which the automation policy judges it as; `None` for another dialog.
pub(crate) fn command_of(app: &PhotocraftApp, id: DialogId) -> Option<(String, Value)> {
    let PurgeAsk(command) = alerts::prompt_tag::<PurgeAsk>(app).filter(|_| alerts::prompt_tagged::<PurgeAsk>(app) == Some(id))?;
    Some(((*command).to_owned(), json!({})))
}

/// Whether automation may run `command`, a purge or another a question holds: judged as when sent directly, for an answer that synthetic input gives.
pub(crate) fn authorized(app: &PhotocraftApp, command: &str) -> Result<(), String> {
    #[cfg(not(target_arch = "wasm32"))]
    if app.automation_input
        && let Some(authorize) = app.services.automation_command.as_ref()
    {
        authorize(command, &json!({})).map_err(|error| error.to_string())?;
    }
    #[cfg(target_arch = "wasm32")]
    let _ = (app, command);
    Ok(())
}

/// The `PROMPTS` entry: OK runs the purge that was chosen and then keeps a ticked "Don't show again". `false` for another
/// family's answer.
pub(crate) fn answer(app: &mut PhotocraftApp, _ctx: &egui::Context, answer: &mut PromptAnswer) -> bool {
    let Some(PurgeAsk(command)) = answer.take_tag::<PurgeAsk>() else { return false };
    if answer.choice != PromptChoice::Proceed {
        return true;
    }
    // Injected Enter and a click on the drawn OK close the question without `dialogs::confirm`: the purge is judged here,
    // before a held Type box drag is applied as a history step.
    if let Err(error) = authorized(app, command) {
        alerts::report_error(app, error);
        return true;
    }
    // As from the menu: a held Type box drag is applied first, and the History panel shows what is left.
    crate::type_box_preview::end_drag(app);
    let history = crate::panels::history::mark(app);
    let result = app.run(command, json!({}));
    crate::panels::history::file(app, history);
    match result {
        Ok(_) if answer.skip => alerts::remember_skip(app, PREF),
        result => alerts::report(app, result),
    }
    true
}
