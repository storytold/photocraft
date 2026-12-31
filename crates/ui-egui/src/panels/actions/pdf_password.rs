//! A protected PDF action step asks for a password without changing its recorded parameters.

use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::ParamResult;
use craft::ui::runtime::env::Label;
use photocraft_engine::actions_cmds::Action;
use serde_json::Value;

use super::runner::{self, PlayRef};
use crate::PhotocraftApp;
use crate::dialogs::{params::ParamFamily, pdf_import_ui};

const PREFIX: &str = "pdf.password.playback.";

pub(crate) const FAMILY: ParamFamily = ParamFamily { check: Some(check), cancel: Some(cancel), ..ParamFamily::new(|key| key.starts_with(PREFIX), run) };

pub(super) fn open(app: &mut PhotocraftApp, action: &Action, step: usize, command: &str, params: &Value) -> DialogId {
    let token = app.paused_playbacks.pause(PlayRef::of(action), step + 1, app.session.authorize);
    let dialog = pdf_import_ui::open_password_prompt(app, &format!("{PREFIX}{token}"));
    let doc = app.session.active().map(|state| state.doc.id);
    let receiver = app.session.active().and_then(|state| state.active_layer);
    if let Some(paused) = app.paused_playbacks.paused.get_mut(&token) {
        paused.dialog = Some(dialog);
        paused.doc = doc;
        paused.filter_receiver = (command == "file.placeEmbedded").then_some(receiver);
        paused.pdf_step = Some((command.to_owned(), params.clone()));
    }
    dialog
}

/// Try the actual recorded command before accepting OK. A wrong password leaves the same
/// continuation and field open; the retry's password exists only in its unsaved form and call.
fn check(app: &mut PhotocraftApp, result: &ParamResult) -> Result<(), Label> {
    let token = runner::token_of(app, result.id).ok_or_else(|| Label::from(tl!("This password dialog no longer belongs to an action.")))?;
    let (command, mut params) = app
        .paused_playbacks
        .paused
        .get(&token)
        .and_then(|paused| paused.pdf_step.clone())
        .ok_or_else(|| Label::from(tl!("The PDF is no longer available.")))?;
    params["password"] = Value::String(result.fields.text("password").unwrap_or_default().to_owned());
    runner::run_paused(app, token, &command, params).map(|_| ()).map_err(|error| {
        if error.ends_with(photocraft_io::pdf_import::WRONG_PASSWORD) || error.ends_with(photocraft_io::pdf_import::PASSWORD_REQUIRED) {
            Label::from(tl!("That isn't the PDF's password."))
        } else {
            Label::from(error)
        }
    })
}

fn run(app: &mut PhotocraftApp, _ctx: &egui::Context, result: ParamResult) {
    if let Some(token) = runner::token_of(app, result.id)
        && let Err(error) = runner::resume(app, token)
    {
        crate::notices::error(app, error);
    }
}

fn cancel(app: &mut PhotocraftApp, _ctx: &egui::Context, dialog: DialogId) {
    if let Some(token) = runner::token_of(app, dialog) {
        runner::stopped(app, token);
    }
}
