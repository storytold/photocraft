//! File › Automate › Lens Correction…, laid out like the reference application's dialog (#13981):
//! the sections Source Files, Destination Folder, Lens Correction Profile and Correction Options,
//! top to bottom, with the reference captions and the Edge entries in the reference order.
//!
//! The rows are the command's params, so OK, `ui.dialog.set` and `ui.dialog.confirm` work as for every form. Source
//! Files (#13979) is the framework's files row: Use (Files or Folder), the list, Browse…, Remove and Add Open Files;
//! [`command_params`] turns it into the command's `input`, the listed paths in list order or the folder.

use std::path::{Path, PathBuf};

use craft::host::{PickRequest, Picked};
use craft::ui::buttons::Button;
use craft::ui::contract::{Outcome as _, Show as _, ShowContainer as _, clicked};
use craft::ui::dialog::DialogId;
use craft::ui::display::Text;
use craft::ui::layout_components::Row;
use craft::ui::patterns::form_dialogs::{FieldValue, HostedParamDialog, Param, ParamKind};
use serde_json::{Map, Value, json};

use crate::PhotocraftApp;
use craft::ui::runtime::env::Label;
use craft::ui::runtime::requests::PathKind;

pub(crate) const COMMAND: &str = photocraft_engine::lens_cmds::LENS_BATCH;

const FORMATS: [(&str, &str); 4] = [("jpg", "JPG"), ("png", "PNG"), ("psd", "PSD"), ("tiff", "TIFF")];
const EDGES: [(&str, &str); 4] = [("edgeExtension", "Edge Extension"), ("transparency", "Transparency"), ("black", "Black Color"), ("white", "White Color")];

/// Choice options whose labels are `tl!` literals here.
fn opts(list: &[(&'static str, &'static str)]) -> Vec<(String, Label)> {
    list.iter().map(|(id, label)| ((*id).to_owned(), Label::from(tl!(label)))).collect()
}

/// A folder field with its Browse button.
fn folder(key: &str, label: &'static str, default: String) -> Param {
    Param::new(key, label, ParamKind::text(default)).browse(PathKind::Folder)
}

/// The rows of the dialog, writing the results to `<dir>/corrected`. They open with the reference defaults (#13980): Chromatic
/// Aberration and Vignette off, File Type PSD; the command's own defaults for scripts and the CLI are unchanged. Correction Options lists the corrections, then scaling and
/// the edge fill, as the reference's left and right columns read.
pub(crate) fn rows(app: &PhotocraftApp, dir: String) -> Vec<Param> {
    vec![
        Param::section(tl!("Source Files")),
        Param::files("input", tl!("Source Files")).folder_mode(true).open_files(saved_documents(app)),
        Param::section(tl!("Destination Folder")),
        Param::new("format", tl!("File Type"), ParamKind::choice(opts(&FORMATS), Some("psd".into()))),
        folder("output", tl!("Output"), format!("{dir}/corrected")),
        Param::section(tl!("Lens Correction Profile")),
        Param::new("matchBestProfile", tl!("Match Best Profile"), ParamKind::bool(true)),
        profile_row(),
        Param::section(tl!("Correction Options")),
        Param::new("correctDistortion", tl!("Geometric Distortion"), ParamKind::bool(true)),
        Param::new("correctCA", tl!("Chromatic Aberration"), ParamKind::bool(false)),
        Param::new("correctVignette", tl!("Vignette"), ParamKind::bool(false)),
        Param::new("autoScale", tl!("Auto Scale Image"), ParamKind::bool(true)),
        Param::new("edge", tl!("Edge"), ParamKind::choice(opts(&EDGES), Some("transparency".into()))),
    ]
}

/// The open documents Add Open Files lists: those saved to a file and unchanged since, in tab order. A modified or
/// never-saved one has nothing on disk to correct.
fn saved_documents(app: &PhotocraftApp) -> Vec<PathBuf> {
    app.session.documents().iter().filter(|d| !d.is_dirty()).filter_map(|d| d.path.clone()).map(PathBuf::from).collect()
}

/// The images of `folder` the batch reads, for Source Files in Folder mode.
pub(crate) fn listing(_app: &PhotocraftApp, folder: &Path) -> Vec<PathBuf> {
    photocraft_engine::file_cmds::list_images(&folder.to_string_lossy()).unwrap_or_default().into_iter().map(PathBuf::from).collect()
}

/// Source Files as the command's `input`: the folder in Folder mode, else the listed paths in list order.
pub(crate) fn command_params(map: &mut Map<String, Value>) {
    let use_folder = map.remove("input.useFolder").and_then(|v| v.as_bool()).unwrap_or(false);
    let folder = map.remove("input.folder");
    if use_folder && let Some(folder) = folder.filter(|f| f.as_str().is_some_and(|f| !f.is_empty())) {
        map.insert("input".into(), folder);
    } else if !map.get("input").is_some_and(Value::is_array) {
        map.insert("input".into(), json!([]));
    }
}

#[cfg(test)]
#[path = "lens_batch_layout_tests.rs"]
mod lens_batch_layout_tests;

#[cfg(test)]
#[path = "lens_batch_defaults_tests.rs"]
mod lens_batch_defaults_tests;

/// The manual picker displays the chosen file name, while its full path and (on the web)
/// contents stay available to the same engine command automation runs.
fn profile_row() -> Param {
    Param::custom("profilePath", tl!("Profile"), |ui, fields, context| {
        Row::new()
            .show(ui, |ui, _| {
                let button = Button::new(tl!("Choose…")).show(ui);
                if clicked(&button) {
                    context.request_action("lensProfile");
                }
                let path = fields.text("profilePath").unwrap_or("");
                let name = std::path::Path::new(path).file_name().and_then(|name| name.to_str()).unwrap_or(path);
                Text::new(name.to_owned()).show(ui);
                button.response().clone()
            })
            .output
    })
    .opens_with(FieldValue::Text(String::new()))
    .companions(["profileXml"])
    .on_set(|fields, key, value| {
        let value = match value {
            Value::String(text) if text.len() <= photocraft_algo::lcp::MAX_BYTES => FieldValue::Text(text),
            Value::Null if key == "profileXml" => FieldValue::Json(Value::Null),
            _ => return Err("lens profile values must be bounded text".into()),
        };
        if key == "profilePath" {
            fields.set("profileXml", FieldValue::Json(Value::Null));
        }
        fields.set(key, value);
        Ok(())
    })
    .enabled_when("matchBestProfile", false)
}

/// Handle the custom row's action through the asynchronous host picker.
fn generation_id() -> egui::Id {
    egui::Id::unique("pc-lens-profile-generation")
}

pub(crate) fn opened(ctx: &egui::Context) {
    ctx.data_mut(|data| {
        let next = data.get_temp::<u64>(generation_id()).unwrap_or(0).wrapping_add(1);
        data.insert_temp(generation_id(), next);
    });
}

pub(crate) fn choose(app: &mut PhotocraftApp, id: DialogId) {
    let generation = app.ctx().data(|data| data.get_temp::<u64>(generation_id()));
    let request = PickRequest::open("lensProfile").title(tl!("Please select the lens profile (LCP) to apply.")).filter("*.LCP (*.lcp)", &["lcp"]);
    let result = app.ask_file(request, move |app, picked| {
        if app.ctx().data(|data| data.get_temp::<u64>(generation_id())) != generation {
            return Ok(Value::Null);
        }
        let (path, xml) = match picked {
            Picked::Paths(paths) => (paths.first().and_then(|path| path.to_str()).ok_or("no lens profile chosen")?.to_owned(), None),
            Picked::Contents(files) => {
                let (name, bytes) = files.into_iter().next().ok_or("no lens profile chosen")?;
                if bytes.len() > photocraft_algo::lcp::MAX_BYTES {
                    return Err("lens profile is too large".into());
                }
                let xml = String::from_utf8(bytes).map_err(|_| "lens profile must be UTF-8")?;
                (name, Some(xml))
            }
            _ => return Err("no lens profile chosen".into()),
        };
        if let Some(dialog) = app.framework.dialogs.get_mut_by_id::<HostedParamDialog>(id) {
            dialog.set_field("profilePath", FieldValue::Text(path));
            dialog.set_field("profileXml", xml.map(FieldValue::Text).unwrap_or(FieldValue::Json(Value::Null)));
        }
        Ok(Value::Null)
    });
    if let Err(error) = result
        && error != crate::file_dialog::CANCELLED
    {
        crate::dialogs::alerts::alert(app, error);
    }
}

#[cfg(test)]
#[path = "lens_batch_profile_tests.rs"]
mod lens_batch_profile_tests;

#[cfg(test)]
#[path = "lens_batch_source_tests.rs"]
mod lens_batch_source_tests;
