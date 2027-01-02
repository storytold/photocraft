//! Export Selected Brushes…: the current brush preset to an `.abr` file, through
//! `brush.presets.exportAbr`.

use craft::host::PickRequest;
use craft::keymap::CommandRef;
use craft::ui::contract::{Props as _, Show as _};
use craft::ui::menu::MenuItem;
use craft::ui::runtime::commands::CommandState;
use serde_json::{Value, json};

use crate::PhotocraftApp;

const COMMAND: &str = "brush.presets.exportAbr";

/// The menu row: it is greyed out while no preset is selected.
pub(crate) fn menu_row(ui: &mut egui::Ui) {
    MenuItem::command(CommandRef::new(COMMAND)).label(tl!("Export Selected Brushes…").to_owned()).show(ui);
}

pub(crate) fn source_states(app: &PhotocraftApp, name: &'static str) -> std::sync::Arc<crate::app::framework::SourceStates> {
    let enabled = app.session.tools.current_preset_index().is_some();
    crate::app::framework::derived_states(app, name, &enabled, || vec![(CommandRef::new(COMMAND), CommandState::new().enabled(enabled))])
}

pub(crate) fn run_fired(app: &mut PhotocraftApp, _: &egui::Context, command: &CommandRef) -> crate::panels::registry::PanelRun {
    use crate::panels::registry::PanelRun;
    if command.id != COMMAND {
        return PanelRun::NotHandled;
    }
    // Without a choice the command writes the current preset, which a name can't always tell from others.
    if let Err(error) = save(app, json!({})) {
        app.ui.status = error.clone();
        app.ui.status_error = true;
        return PanelRun::Refused(error);
    }
    PanelRun::Handled
}

/// Automation uses the export command with its workspace decision, never the save dialog's writer.
fn require_interactive_save(app: &PhotocraftApp) -> Result<(), String> {
    if app.automation_input || app.session.authorize.is_some() {
        return Err(tl!("Use the brush export command with an automation workspace destination.").to_string());
    }
    Ok(())
}

fn save(app: &mut PhotocraftApp, params: Value) -> Result<Value, String> {
    require_interactive_save(app)?;
    // An open dialog refuses another: let it, before building a file that would be thrown away.
    if app.file_dialog_open() {
        return app.ask_file(save_request(), |_, _| Ok(Value::Null));
    }
    let exported = app.run(COMMAND, params)?;
    let bytes = exported["data"]
        .as_str()
        .and_then(photocraft_engine::paint::tile::b64_decode)
        .ok_or_else(|| tl!("The exported brush data could not be read.").to_string())?;
    app.ask_file(save_request(), move |app, picked| {
        require_interactive_save(app)?;
        let path = crate::file_dialog::path_strings(&picked).into_iter().next().ok_or_else(|| tl!("Choose a brush file to save.").to_string())?;
        let write = app.services.write.as_mut().ok_or("no writer configured")?;
        write(&path, &bytes)?;
        let count = exported["count"].as_u64().unwrap_or_default();
        let done = status(count, &path);
        app.ui.status_error = false;
        app.ui.status.clone_from(&done);
        // A notice lists everything the file could not hold.
        crate::notices::io_result_warnings(app, &exported, &done);
        Ok(json!({"path": path, "count": count, "warnings": exported["warnings"]}))
    })
}

/// What a finished export says it did.
fn status(count: u64, path: &str) -> String {
    crate::i18n::fmt(
        &crate::i18n::trn(crate::i18n::current(), count, "Exported {n} brush to {file}", "Exported {n} brushes to {file}"),
        &[("file", &crate::file_open::display_name(path))],
    )
}

fn save_request() -> PickRequest {
    PickRequest::save("brushes").file_name(tl!("Untitled Brushes.abr")).suggested_extension("abr").filter(tl!("Brushes (*.abr)"), &["abr"])
}

#[cfg(test)]
mod tests;
