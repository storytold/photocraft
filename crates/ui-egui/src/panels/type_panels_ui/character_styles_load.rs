//! Load Character Styles… of the Character Styles panel menu (#27577): asks for a PSD or PSB file and runs
//! `type.characterStyle.load` on it. When the file has styles whose names the document already uses, a
//! `StandardPrompt` states both counts first: Replace (the default) takes the file's versions, Skip keeps the
//! document's, Cancel loads nothing. The held load travels in the prompt's tag. Automation that answers the
//! question is judged as the load it runs ([`held_command`]).

use std::sync::Arc;

use craft::text::ui::style_panel::{TextStyleCommand, TextStylesPanel};
use craft::ui::dialog::{PromptAnswer, PromptChoice, StandardPrompt};
use craft::ui::menu::PanelRow;
use craft::ui::runtime::commands::{CommandRef, CommandState};
use photocraft_doc::DocId;
use photocraft_engine::type_styles_cmds::{LOAD_CHARACTER_STYLES, character_styles_to_load};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::app::framework::{SourceStates, derived_states};
use crate::dialogs::alerts;
use crate::file_dialog::PickedFile;

/// The tag of the question: the load it holds back and the document it is for.
struct HeldLoad {
    document: DocId,
    params: Value,
}

/// The Character Styles panel's menu: the shared rows of the two styles panels, with Rename Style after Delete Style
/// and Load Character Styles… after Redefine Style.
pub(crate) fn panel_rows(_app: &PhotocraftApp) -> Vec<PanelRow> {
    let mut rows = TextStylesPanel::renamable_panel_rows();
    let redefine = CommandRef::from(TextStyleCommand::Redefine);
    let at = rows.iter().position(|row| matches!(row, PanelRow::Command(command) if *command == redefine)).map_or(rows.len(), |i| i + 1);
    rows.insert(at, PanelRow::Labelled(tl!("Load Character Styles…").to_string().into(), CommandRef::new(LOAD_CHARACTER_STYLES)));
    rows
}

/// The state of the Load row: on with a document open, off while several styles are selected.
pub(crate) fn source_states(app: &PhotocraftApp, name: &'static str) -> Arc<SourceStates> {
    let enabled = crate::menus::is_enabled(app, LOAD_CHARACTER_STYLES) && app.ui.type_panels.style_selection[0].items.len() < 2;
    derived_states(app, name, &enabled, || vec![(CommandRef::new(LOAD_CHARACTER_STYLES), CommandState::new().enabled(enabled))])
}

/// Runs the menu row: without a file in `params`, asks for one. A call that names its file goes to the engine.
pub(super) fn menu(app: &mut PhotocraftApp, id: &str, params: &Value) -> Option<Result<Value, String>> {
    if id != LOAD_CHARACTER_STYLES || params.get("path").is_some() || params.get("data").is_some() {
        return None;
    }
    Some(pick(app))
}

fn pick(app: &mut PhotocraftApp) -> Result<Value, String> {
    let document = app.active_doc_id()?;
    let types: [(&str, &[&str]); 2] = [(tl!("PSD document"), &["psd"]), (tl!("PSB large document"), &["psb"])];
    app.pick_file_typed_with_path(tl!("Load"), &types, move |app, file| {
        let params = match file {
            PickedFile::Path(path) => json!({"path": path}),
            PickedFile::Contents(_, bytes) => json!({"data": photocraft_engine::paint::tile::b64_encode(&bytes)}),
        };
        app.with_document(document, move |app| load_or_ask(app, HeldLoad { document, params }))
    })
}

/// Loads at once when every name is new, else opens the question.
fn load_or_ask(app: &mut PhotocraftApp, held: HeldLoad) -> Result<Value, String> {
    let (unique, duplicates) = character_styles_to_load(&app.session, &held.params).map_err(|e| e.to_string())?;
    if duplicates == 0 {
        return load(app, held.params);
    }
    let lang = crate::i18n::current();
    let prompt = StandardPrompt::custom(crate::i18n::trn(
        lang,
        duplicates as u64,
        "{n} style in this file is a duplicate: the document already has a style with its name.",
        "{n} styles in this file are duplicates: the document already has styles with their names.",
    ))
    .title(tl!("Load Character Styles").to_owned())
    .paragraph(crate::i18n::trn(lang, unique as u64, "{n} style is unique and will be added.", "{n} styles are unique and will be added."))
    .paragraph(tl!("Replace gives the document's styles the settings from the file. Skip leaves them as they are.").to_owned())
    .button(PromptChoice::Proceed, tl!("Replace").to_owned())
    .button(PromptChoice::Alternate, tl!("Skip").to_owned())
    .button(PromptChoice::Cancel, tl!("Cancel").to_owned())
    .tag(held);
    alerts::open_prompt(app, prompt).map_err(|_| tl!("Answer the open question first, then load the styles again.").to_owned())?;
    Ok(Value::Null)
}

/// The load that OK of dialog `id` runs, when that is this question: automation confirming it is refused, with the
/// reason in its reply, where it may not run the command itself.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn held_command(app: &PhotocraftApp, id: craft::ui::dialog::DialogId) -> Option<(String, Value)> {
    if alerts::prompt_tagged::<HeldLoad>(app) != Some(id) {
        return None;
    }
    alerts::prompt_tag::<HeldLoad>(app).map(|held| (LOAD_CHARACTER_STYLES.to_owned(), held.params.clone()))
}

/// The `PROMPTS` entry. `false` for another family's answer.
pub(crate) fn answer(app: &mut PhotocraftApp, _ctx: &egui::Context, answer: &mut PromptAnswer) -> bool {
    let Some(HeldLoad { document, mut params }) = answer.take_tag::<HeldLoad>() else { return false };
    params["duplicates"] = match answer.choice {
        PromptChoice::Proceed => json!("replace"),
        PromptChoice::Alternate => json!("skip"),
        _ => return true,
    };
    let result = app.with_document(document, move |app| load(app, params));
    alerts::report(app, result);
    true
}

fn load(app: &mut PhotocraftApp, params: Value) -> Result<Value, String> {
    let reply = app.run(LOAD_CHARACTER_STYLES, params)?;
    let loaded = reply["added"].as_u64().unwrap_or(0) + reply["replaced"].as_u64().unwrap_or(0);
    app.ui.status = crate::i18n::trn(crate::i18n::current(), loaded, "{n} character style loaded", "{n} character styles loaded");
    app.ui.status_error = false;
    Ok(reply)
}

#[cfg(test)]
#[path = "character_styles_load_tests.rs"]
mod tests;
