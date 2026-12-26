//! Edit › Purge › Clipboard, Histories and All ask before they delete something that cannot be brought back (#29699).
//! Scripts, actions and automation are never asked.

use craft::behavior::IconId;
use craft::ui::dialog::{DialogId, PromptAnswer, PromptChoice, StandardPrompt};
use serde_json::json;

use super::alerts;
use crate::PhotocraftApp;

/// The one "Don't show again" of the three entries, under `Preferences::dialogs`.
pub const PREF: &str = "edit.purge.confirmation";

const CLIPBOARD: &str = "edit.purge.clipboard";
const HISTORIES: &str = "edit.purge.histories";
const ALL: &str = "edit.purge.all";

/// The purge command the open question holds back.
pub(crate) struct PurgeAsk(&'static str);

/// The purge that command `id` is, when it asks first: a person chose it, it has a clipboard or a history to delete, and
/// "Don't show again" was not ticked. All with only render caches to drop runs without a question.
pub(crate) fn asks(app: &PhotocraftApp, id: &str) -> Option<&'static str> {
    let command = [CLIPBOARD, HISTORIES, ALL].into_iter().find(|command| *command == id)?;
    if app.automation_input || app.programmatic_playback || alerts::dismissed(app, PREF) {
        return None;
    }
    let deletes = |part: &str| (command == part || command == ALL) && app.session.is_enabled(part);
    (deletes(CLIPBOARD) || deletes(HISTORIES)).then_some(command)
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

/// The `PROMPTS` entry: OK keeps a ticked "Don't show again" and runs the purge that was chosen. `false` for another
/// family's answer.
pub(crate) fn answer(app: &mut PhotocraftApp, _ctx: &egui::Context, answer: &mut PromptAnswer) -> bool {
    let Some(PurgeAsk(command)) = answer.take_tag::<PurgeAsk>() else { return false };
    if answer.choice != PromptChoice::Proceed {
        return true;
    }
    if answer.skip {
        alerts::remember_skip(app, PREF);
    }
    // As from the menu: a held Type box drag is applied first, and the History panel shows what is left.
    crate::type_box_preview::end_drag(app);
    let history = crate::panels::history::mark(app);
    let result = app.run(command, json!({}));
    crate::panels::history::file(app, history);
    alerts::report(app, result);
    true
}
