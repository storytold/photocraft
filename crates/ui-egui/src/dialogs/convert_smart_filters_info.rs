//! Filter › Convert for Smart Filters first says that the layer becomes a smart object, then converts it (#30216).
//! Scripts, actions and `engine.execute` convert without the box; `ui.menu.invoke` opens it, as a click does.

use craft::behavior::IconId;
use craft::ui::dialog::{DialogId, PromptAnswer, PromptChoice, StandardPrompt};
use photocraft_doc::{DocId, LayerId};
use serde_json::{Value, json};

use super::alerts;
use crate::PhotocraftApp;

/// Its "Don't show again", under `Preferences::dialogs`.
pub const PREF: &str = "filter.convertForSmartFilters.info";

const COMMAND: &str = "filter.convertForSmartFilters";

/// The document and the selected layers the open box is about.
#[derive(PartialEq)]
pub(crate) struct ConvertInfo {
    document: DocId,
    layers: Vec<LayerId>,
}

impl ConvertInfo {
    fn of_active(app: &PhotocraftApp) -> Option<Self> {
        app.session.active().map(|st| Self { document: st.doc.id, layers: st.selected_layers().to_vec() })
    }
}

/// Whether command `id` is the menu's Convert for Smart Filters and explains itself first: the menu item was chosen, it can run,
/// and "Don't show again" was not ticked.
pub(crate) fn asks(app: &PhotocraftApp, id: &str, params: &Value) -> bool {
    let from_menu = id == COMMAND && (params.is_null() || params.as_object().is_some_and(|object| object.is_empty()));
    from_menu && !app.automation_input && !app.programmatic_playback && !alerts::dismissed(app, PREF) && app.session.is_enabled(COMMAND)
}

/// Opens the box about the active document's selected layers; the id of the prompt already open when there is one.
pub(crate) fn open(app: &mut PhotocraftApp) -> Option<DialogId> {
    let about = ConvertInfo::of_active(app)?;
    let message = if about.layers.len() > 1 {
        tl!("The selected layers will become one smart object, so you can change its filters later.")
    } else {
        tl!("The selected layer will become a smart object, so you can change its filters later.")
    };
    let prompt = StandardPrompt::custom(message.to_owned())
        .title(tl!("PhotoCraft").to_owned())
        .icon(IconId::new("info"))
        .button(PromptChoice::Proceed, tl!("OK").to_owned())
        .escape(PromptChoice::Proceed)
        .dont_show_again()
        .tag(about);
    Some(alerts::open_prompt(app, prompt).unwrap_or_else(|open| open))
}

/// The `PROMPTS` entry: OK, or Escape since the box has no Cancel, converts the layers the box was about and keeps a ticked
/// "Don't show again". When they are no longer the selected ones nothing changes. `false` for another family's answer.
pub(crate) fn answer(app: &mut PhotocraftApp, _ctx: &egui::Context, answer: &mut PromptAnswer) -> bool {
    let Some(about) = answer.take_tag::<ConvertInfo>() else { return false };
    if ConvertInfo::of_active(app).as_ref() != Some(&about) {
        alerts::report_error(app, tl!("Nothing was converted because the document or its selected layers changed."));
        return true;
    }
    // After the conversion, whose own message would hide that the preference could not be saved.
    if convert(app) && answer.skip {
        alerts::remember_skip(app, PREF);
    }
    true
}

/// Converts as the menu does: the panels show the new state and layer. `false` when it was refused; the
/// run then put the reason in the status bar.
fn convert(app: &mut PhotocraftApp) -> bool {
    crate::type_box_preview::end_drag(app);
    let revealed = crate::layer_reveal::mark(app);
    let history = crate::panels::history::mark(app);
    let converted = app.run(COMMAND, json!({})).is_ok();
    crate::layer_reveal::file(app, revealed);
    crate::panels::history::file(app, history);
    converted
}
