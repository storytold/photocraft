//! File › Automate › Lens Correction…, laid out like the reference application's dialog (#13981):
//! the sections Source Files, Destination Folder, Lens Correction Profile and Correction Options,
//! top to bottom, with the reference captions and the Edge entries in the reference order.
//!
//! The rows are the command's params, so OK, `ui.dialog.set` and `ui.dialog.confirm` work as for every form. Source
//! Files (#13979) is the row of [`lens_batch_sources`](super::lens_batch_sources): its list is the command's `input`.

use std::path::Path;

use craft::host::{PickRequest, Picked};
use craft::ui::buttons::Button;
use craft::ui::contract::{Outcome as _, Show as _, ShowContainer as _, clicked};
use craft::ui::dialog::DialogId;
use craft::ui::display::Text;
use craft::ui::layout_components::Row;
use craft::ui::patterns::form_dialogs::{DialogFields, FieldValue, HostedParamDialog, Param, ParamKind, ParamResult};
use craft::ui::runtime::env::Label;
use craft::ui::runtime::requests::PathKind;
use serde_json::{Map, Value, json};

use super::lens_batch_sources;

use crate::PhotocraftApp;

pub(crate) const COMMAND: &str = photocraft_engine::lens_cmds::LENS_BATCH;

const FORMATS: [(&str, &str); 4] = [("jpg", "JPG"), ("png", "PNG"), ("psd", "PSD"), ("tiff", "TIFF")];
const EDGES: [(&str, &str); 4] = [("edgeExtension", "Edge Extension"), ("transparency", "Transparency"), ("black", "Black Color"), ("white", "White Color")];

/// Choice options whose labels are `tl!` literals here.
fn opts(list: &[(&'static str, &'static str)]) -> Vec<(String, Label)> {
    list.iter().map(|(id, label)| ((*id).to_owned(), Label::from(tl!(label)))).collect()
}

/// The first file Source Files listed when [`derive`] last looked, `""` for none.
const FIRST_SOURCE: &str = "firstSource";

/// The rows of the dialog. The destination starts empty (#13982). They open with the reference defaults (#13980): Chromatic
/// Aberration and Vignette off, File Type PSD; the command's own defaults for scripts and the CLI are unchanged. Correction Options lists the corrections, then scaling and
/// the edge fill, as the reference's left and right columns read.
pub(crate) fn rows(app: &PhotocraftApp) -> Vec<Param> {
    vec![
        Param::section(tl!("Source Files")),
        lens_batch_sources::row(!app.session.documents().is_empty()),
        Param::section(tl!("Destination Folder")),
        Param::new("format", tl!("File Type"), ParamKind::choice(opts(&FORMATS), Some("psd".into()))),
        Param::new("output", tl!("Output"), ParamKind::text("")).browse(PathKind::Folder),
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

/// Before each pass, OK and automation write: when the first listed file changes (the first file added to an empty
/// Source Files list by Browse…, Folder, Add Open Files or `ui.dialog.set`, or a new list), an empty destination becomes
/// `results` in that file's folder, as in the reference dialog, so an OK right after a script set the list sends it. A
/// destination already set (Choose…, typed, or set through `ui.dialog.set`) is kept, and clearing it while the first
/// file stays does not fill it again.
pub(crate) fn derive(fields: &mut DialogFields) {
    let first = fields
        .list(lens_batch_sources::INPUT)
        .and_then(|list| {
            list.iter().find_map(|v| match v {
                FieldValue::Text(path) => Some(path.clone()),
                _ => None,
            })
        })
        .unwrap_or_default();
    if fields.text(FIRST_SOURCE).unwrap_or("") == first {
        return;
    }
    if fields.text("output").is_none_or(str::is_empty)
        && let Some(results) = Path::new(&first).parent().filter(|_| !first.is_empty()).map(|dir| dir.join("results"))
    {
        fields.set("output", results.to_string_lossy().into_owned());
    }
    fields.set(FIRST_SOURCE, first);
}

/// Why OK is greyed, as in the reference application (#13986): no source file, or no profile (Match Best Profile off
/// and no profile file chosen, which the engine refuses). The corrections do not count. Folder mode lists the folder's
/// images, so a folder without images lists nothing and counts as no source.
pub(crate) fn missing(fields: &DialogFields) -> Option<&'static str> {
    if fields.list(lens_batch_sources::INPUT).is_none_or(|list| list.is_empty()) {
        Some(tl!("Lens Correction needs at least one source file"))
    } else if fields.bool("matchBestProfile") != Some(true) && fields.text("profilePath").unwrap_or("").is_empty() {
        Some(tl!("Lens Correction needs a lens profile: Match Best Profile or a profile file"))
    } else {
        None
    }
}

/// The `ParamFamily::check` of the dialog: `ui.dialog.confirm` refuses what the greyed OK does.
pub(crate) fn check(_app: &mut PhotocraftApp, result: &ParamResult) -> Result<(), Label> {
    missing(&result.fields).map_or(Ok(()), |why| Err(Label::from(why)))
}

/// Source Files as the command's `input`: the listed paths in list order, in both modes. What Use, the selection and
/// [`derive`] keep is not sent, except that Folder mode sends `"closeSources": false`: the engine closes listed sources
/// that are open, which was measured for Files mode only, and a folder input kept them open. A non-empty folder string,
/// which only a recorded step can hold (the row stores a list), reaches the command as before.
pub(crate) fn command_params(map: &mut Map<String, Value>) {
    map.remove(FIRST_SOURCE);
    let folder = map.remove(lens_batch_sources::USE).is_some_and(|mode| mode == "folder");
    map.remove(lens_batch_sources::SELECTED);
    if folder {
        map.insert("closeSources".into(), Value::Bool(false));
    }
    let kept = map.get(lens_batch_sources::INPUT).is_some_and(|input| input.is_array() || input.as_str().is_some_and(|folder| !folder.is_empty()));
    if !kept {
        map.insert(lens_batch_sources::INPUT.into(), json!([]));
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

#[cfg(test)]
#[path = "lens_batch_destination_tests.rs"]
mod lens_batch_destination_tests;

#[cfg(test)]
#[path = "lens_batch_ok_state_tests.rs"]
mod lens_batch_ok_state_tests;
