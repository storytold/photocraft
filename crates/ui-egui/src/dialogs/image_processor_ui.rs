//! The File Type section of the Image Processor dialog. Its rows (`<format>/<option>`, one group per format) are
//! built with the rest of the form by `view_cmds::dialogs::params_for`; this module folds their values into the
//! per-format objects the command takes and refuses an OK with no format ticked.

use craft::host::{PickRequest, Picked};
use craft::theme::Variant;
use craft::ui::buttons::Button;
use craft::ui::contract::{LeastWidth, Props as _, Show as _, TooltipSpec, clicked};
use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::{HostedParamDialog, ParamDialog, ParamResult};
use craft::ui::runtime::env::Label;
use serde_json::{Map, Value};

use crate::PhotocraftApp;

/// The command id of the dialog.
pub(crate) const COMMAND: &str = "file.scripts.imageProcessor";

/// The formats the Image Processor saves.
const FORMATS: [&str; 3] = ["jpeg", "psd", "tiff"];

/// Folds the `<format>/<option>` values into the `{jpeg: {..}, psd: {..}, tiff: {..}}` objects the command takes.
pub(crate) fn nest(map: &mut Map<String, Value>) {
    if map.get("source").and_then(Value::as_str) != Some("folder") {
        map.remove("saveInSameLocation");
        map.remove("keepFolderStructure");
    } else if map.get("saveInSameLocation") == Some(&Value::Bool(true)) {
        map.remove("output");
        map.remove("keepFolderStructure");
    }
    for format in FORMATS {
        let prefix = format!("{format}/");
        let keys: Vec<String> = map.keys().filter(|key| key.starts_with(&prefix)).cloned().collect();
        let mut options = Map::new();
        for key in keys {
            if let Some(value) = map.remove(&key) {
                options.insert(key[prefix.len()..].to_owned(), value);
            }
        }
        if !options.is_empty() {
            map.insert(format.to_owned(), Value::Object(options));
        }
    }
    // Run Action: the Set and Action rows count only while the checkbox is ticked.
    if map.remove("runAction") != Some(Value::Bool(true)) {
        map.remove("action");
        map.remove("set");
    } else if map.get("set").and_then(Value::as_str) == Some("") {
        // The "No Set" choice: an action outside any set is named by its name alone.
        map.remove("set");
    }
}

/// Whether the Image Processor on the source `source` waits for the open Free Transform: document sources read
/// committed pixels, not the pending preview; Folder processing stays usable. The command (`run_command_at_depth`)
/// and the dialog's OK ([`check`]) both refuse by it.
pub(crate) fn waits_for_transform(app: &PhotocraftApp, source: Option<&str>) -> bool {
    app.ui.transform.is_some()
        && match source {
            Some("open") => true,
            Some("current") => app.transform_preview.as_ref().is_none_or(|preview| app.session.active().is_some_and(|st| st.doc.id == preview.doc.id)),
            _ => false,
        }
}

/// Refusing Run keeps every field. Check the formats and destination before reporting an empty source folder.
pub(crate) fn check(app: &mut PhotocraftApp, result: &ParamResult) -> Result<(), Label> {
    let missing_document = match result.fields.text("source") {
        Some("open") => app.session.documents().is_empty(),
        Some("current") => app.session.active().is_none(),
        _ => false,
    };
    if missing_document {
        return Err(Label::from(tl!("Open a document or choose a source folder.")));
    }
    if waits_for_transform(app, result.fields.text("source")) {
        return Err(Label::from(tl!("Commit or cancel the transform first")));
    }
    if result.fields.bool("runAction") == Some(true) && result.fields.text("action").is_none_or(str::is_empty) {
        return Err(Label::from(tl!("Choose an action to run.")));
    }
    if !FORMATS.iter().any(|format| result.fields.bool(&format!("{format}/enabled")) == Some(true)) {
        return Err(Label::from(tl!("You must save to at least one file type.")));
    }
    #[cfg(not(target_arch = "wasm32"))]
    if result.fields.text("source") == Some("folder")
        && result.fields.bool("saveInSameLocation") == Some(false)
        && !result.fields.text("output").is_some_and(|path| std::path::Path::new(path).is_dir())
    {
        let message = tl!("Please specify a destination folder.");
        crate::dialogs::alerts::alert(app, message);
        return Err(Label::from(message));
    }
    if result.fields.text("source") == Some("folder") && result.fields.text("input").is_none_or(|input| input.trim().is_empty()) {
        return Err(Label::from(tl!("Choose a source folder.")));
    }
    Ok(())
}

#[derive(Clone, Copy)]
enum SettingsAction {
    Load,
    Save,
    SourceFolder,
}

fn settings_action_id() -> egui::Id {
    egui::Id::unique("pc-image-processor-settings-action")
}

fn generation_id() -> egui::Id {
    egui::Id::unique("pc-image-processor-settings-generation")
}

fn source_availability_id() -> egui::Id {
    egui::Id::unique("pc-image-processor-open-documents")
}

/// Feed live host state before the hosted rows draw. This is view state, never a command/XML field:
/// automation may open the first or close the last document without dismissing the form.
pub(crate) fn feed_source_availability(app: &PhotocraftApp, ctx: &egui::Context) {
    ctx.data_mut(|data| data.insert_temp(source_availability_id(), !app.session.documents().is_empty()));
}

pub(crate) fn has_open_documents(ctx: &egui::Context) -> bool {
    ctx.data(|data| data.get_temp::<bool>(source_availability_id()).unwrap_or(false))
}

pub(crate) fn settings_footer(dialog: ParamDialog<'_>) -> ParamDialog<'_> {
    dialog.ok_label(Label::from(tl!("Run"))).shaped(|dialog| {
        dialog.footer(|ui, _| {
            for (action, label, tip) in [
                (SettingsAction::Load, tl!("Load…"), tl!("Load a settings file from disk")),
                (SettingsAction::Save, tl!("Save…"), tl!("Save the current dialog settings to disk")),
            ] {
                let button = Button::new(label).variant(Variant::SECONDARY).least_width(LeastWidth::DialogButton).tooltip(TooltipSpec::new(tip));
                if clicked(&button.show(ui)) {
                    ui.ctx().data_mut(|data| data.insert_temp(settings_action_id(), action));
                }
            }
        })
    })
}

/// The dialog's id is reused when it reopens. A picker left over from a previous opening must not touch the new form.
pub(crate) fn settings_opened(ctx: &egui::Context) {
    ctx.data_mut(|data| {
        let generation = data.get_temp_mut_or_default::<u64>(generation_id());
        *generation = generation.wrapping_add(1);
        data.remove::<SettingsAction>(settings_action_id());
    });
}

pub(crate) fn take_settings_action(app: &mut PhotocraftApp, ctx: &egui::Context, id: DialogId) {
    let action = ctx.data_mut(|data| {
        let id = settings_action_id();
        let action = data.get_temp::<SettingsAction>(id)?;
        data.remove::<SettingsAction>(id);
        Some(action)
    });
    let Some(action) = action else { return };
    let result = match action {
        SettingsAction::SourceFolder => pick_source_folder(app, id),
        SettingsAction::Load | SettingsAction::Save => pick_settings(app, id, action),
    };
    if let Err(error) = result
        && error != crate::file_dialog::CANCELLED
    {
        crate::dialogs::alerts::alert(app, error);
    }
}

/// A custom source row uses the same per-opening action drain as Load/Save.
pub(crate) fn request_source_folder(ctx: &egui::Context) {
    ctx.data_mut(|data| data.insert_temp(settings_action_id(), SettingsAction::SourceFolder));
}

fn pick_source_folder(app: &mut PhotocraftApp, id: DialogId) -> Result<Value, String> {
    let Some(dialog) = app.framework.dialogs.get_by_id::<HostedParamDialog>(id) else { return Ok(Value::Null) };
    if dialog.fields().text("source") != Some("folder") {
        return Ok(Value::Null);
    }
    let generation = app.ctx().data(|data| data.get_temp::<u64>(generation_id()));
    let mut request = PickRequest::folder("dialog").title(tl!("Pick a source folder"));
    if let Some(path) = dialog.fields().text("input").filter(|path| !path.is_empty()) {
        request = request.directory(path);
    }
    app.ask_image_processor_source_folder(id, request, move |app, picked| {
        if app.ctx().data(|data| data.get_temp::<u64>(generation_id())) != generation {
            return Ok(Value::Null);
        }
        if let Some(path) = picked.first_path()
            && let Some(dialog) = app.framework.dialogs.get_mut_by_id::<HostedParamDialog>(id)
            && dialog.fields().text("source") == Some("folder")
        {
            dialog.set_field("input", craft::ui::patterns::form_dialogs::FieldValue::Text(path.to_string_lossy().into_owned()));
        }
        Ok(Value::Null)
    })
}

fn pick_settings(app: &mut PhotocraftApp, id: DialogId, action: SettingsAction) -> Result<Value, String> {
    const PURPOSE: &str = "imageProcessorSettings";
    let generation = app.ctx().data(|data| data.get_temp::<u64>(generation_id()));
    let (request, bytes) = match action {
        SettingsAction::SourceFolder => return Ok(Value::Null),
        SettingsAction::Load => (PickRequest::open(PURPOSE).title(tl!("Pick an XML file to load")), None),
        SettingsAction::Save => {
            let Some(dialog) = app.framework.dialogs.get_by_id::<HostedParamDialog>(id) else { return Ok(Value::Null) };
            let request = PickRequest::save(PURPOSE).title(tl!("Pick an XML file to save")).file_name("Image Processor.xml").suggested_extension("xml");
            (request, Some(settings::encode(dialog.fields())?))
        }
    };
    app.ask_file(request.filter(tl!("XML Files (*.xml)"), &["xml"]), move |app, picked| {
        if app.ctx().data(|data| data.get_temp::<u64>(generation_id())) != generation || app.framework.dialogs.get_by_id::<HostedParamDialog>(id).is_none() {
            return Ok(Value::Null);
        }
        let result = match bytes {
            Some(bytes) => write_settings(app, picked, &bytes),
            None => load_settings(app, id, picked),
        };
        result.inspect_err(|error| {
            if error != crate::file_dialog::CANCELLED {
                crate::dialogs::alerts::alert(app, error.clone());
            }
        })
    })
}

fn load_settings(app: &mut PhotocraftApp, id: DialogId, picked: Picked) -> Result<Value, String> {
    let bytes = match picked {
        Picked::Contents(files) => files.into_iter().next().map(|(_, bytes)| bytes).ok_or(crate::file_dialog::CANCELLED)?,
        #[cfg(not(target_arch = "wasm32"))]
        Picked::Paths(paths) => {
            let path = paths.first().ok_or(crate::file_dialog::CANCELLED)?;
            photocraft_format::read_file_limited(path, settings::MAX_BYTES as u64).map_err(|error| format!("{}: {error}", path.display()))?
        }
        _ => return Err(tl!("Could not open the Image Processor settings file.").into()),
    };
    let fields = settings::decode(&bytes)?;
    if let Some(dialog) = app.framework.dialogs.get_mut_by_id::<HostedParamDialog>(id) {
        for (key, value) in fields.iter() {
            dialog.set_field(key, value.clone());
        }
    }
    Ok(Value::Null)
}

fn write_settings(app: &mut PhotocraftApp, picked: Picked, bytes: &[u8]) -> Result<Value, String> {
    let path = picked.first_path().ok_or(crate::file_dialog::CANCELLED)?;
    let path = path.to_str().ok_or(tl!("The settings file name is not valid text."))?;
    let write = app.services.write.as_mut().ok_or(tl!("Saving Image Processor settings is unavailable."))?;
    write(path, bytes)?;
    Ok(Value::Null)
}

mod settings;

#[cfg(test)]
mod tests;

#[cfg(test)]
#[path = "image_processor_settings_tests.rs"]
mod settings_tests;

#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "../image_processor_dialog_tests.rs"]
mod source_section_tests;
