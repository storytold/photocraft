//! Filter › Convert for Smart Filters first says that the layer becomes a smart object, then converts it (#30216).
//! Scripts, actions and automation convert without the box.

use craft::behavior::IconId;
use craft::ui::dialog::{DialogId, PromptAnswer, PromptChoice, StandardPrompt};
use photocraft_doc::DocId;
use serde_json::{Value, json};

use super::alerts;
use crate::PhotocraftApp;

/// Its "Don't show again", under `Preferences::dialogs`.
pub const PREF: &str = "filter.convertForSmartFilters.info";

const COMMAND: &str = "filter.convertForSmartFilters";

/// The document the open box is about.
pub(crate) struct ConvertInfo {
    document: DocId,
}

/// Whether command `id` is the menu's Convert for Smart Filters and explains itself first: a person chose it, it can run,
/// and "Don't show again" was not ticked.
pub(crate) fn asks(app: &PhotocraftApp, id: &str, params: &Value) -> bool {
    let from_menu = id == COMMAND && params.as_object().is_none_or(|object| object.is_empty());
    from_menu && !app.automation_input && !app.programmatic_playback && !alerts::dismissed(app, PREF) && app.session.is_enabled(COMMAND)
}

/// Opens the box about the active document; the id of the prompt already open when there is one.
pub(crate) fn open(app: &mut PhotocraftApp) -> Option<DialogId> {
    let document = app.session.active()?.doc.id;
    let prompt = StandardPrompt::custom(tl!("The selected layer will become a smart object, so you can change its filters later.").to_owned())
        .title(tl!("PhotoCraft").to_owned())
        .icon(IconId::new("info"))
        .button(PromptChoice::Proceed, tl!("OK").to_owned())
        .dont_show_again()
        .tag(ConvertInfo { document });
    Some(alerts::open_prompt(app, prompt).unwrap_or_else(|open| open))
}

/// The `PROMPTS` entry: OK, or Escape since the box has no Cancel, keeps a ticked "Don't show again" and converts in the
/// document the box was about. `false` for another family's answer.
pub(crate) fn answer(app: &mut PhotocraftApp, _ctx: &egui::Context, answer: &mut PromptAnswer) -> bool {
    let Some(ConvertInfo { document }) = answer.take_tag::<ConvertInfo>() else { return false };
    if answer.skip {
        alerts::remember_skip(app, PREF);
    }
    let converted = if app.session.active().is_some_and(|st| st.doc.id == document) {
        convert(app)
    } else {
        Err(tl!("The layer was not converted because another document is active.").into())
    };
    if let Err(error) = converted {
        alerts::report_error(app, error);
    }
    true
}

/// Converts as the menu does: the panels show the new state and layer.
fn convert(app: &mut PhotocraftApp) -> Result<(), String> {
    crate::type_box_preview::end_drag(app);
    let revealed = crate::layer_reveal::mark(app);
    let history = crate::panels::history::mark(app);
    let result = app.run(COMMAND, json!({}));
    crate::layer_reveal::file(app, revealed);
    crate::panels::history::file(app, history);
    result.map(|_| ())
}
