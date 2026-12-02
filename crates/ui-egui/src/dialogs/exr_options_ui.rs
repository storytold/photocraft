//! OpenEXR Options: what File › Save, Save As and Save a Copy ask before writing an OpenEXR from an RGB
//! 32-bit document: the layout (scanlines or tiles), the alpha (straight or premultiplied), the
//! compression (none, RLE, ZIPS, ZIP or PIZ) and the sample type (32-bit float or 16-bit half).
//! The defaults write the file the save wrote before these options existed: ZIP scanlines with
//! straight alpha in 32-bit float (see `photocraft_io::ExrOptions`).
//!
//! The shared format options dialog has no OpenEXR page, so this is a parameter form. The save is
//! parked (`format_prompts::ParkedSave`) while the form is up and written once answered, recorded
//! as `file.saveAs` or `file.saveACopy` (`file.save` when File › Save rewrites the document's own
//! OpenEXR) with the options' params. Cancel drops the save. The form
//! remembers its last answer. Scripts skip the prompt by passing any of `exrCompression`,
//! `exrTiles`, `exrPremultiplied` or `exrHalf`.

use craft::ui::contract::Bind;
use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::{DialogFields, Param, ParamDialog, ParamKind, ParamResult};
use craft::ui::runtime::env::Label;
use photocraft_io::ExrOptions;
use serde_json::Value;

use crate::dialogs::params;
use crate::format_prompts::{self, ParkedFormat, ParkedSave};
use crate::{ExportSettings, PhotocraftApp};

/// The form's key (not a command).
const KEY: &str = "saveAs.exrOptions";

/// Whether the parameter form with `key` is this one.
pub(crate) fn owns(key: &str) -> bool {
    key == KEY
}

/// Whether saving the active document to `path` asks for OpenEXR Options: an OpenEXR of an RGB
/// 32-bit document, the documents whose OpenEXR is written with these options.
pub fn wants_prompt(app: &PhotocraftApp, path: &str) -> bool {
    photocraft_engine::file_cmds::extension(path).and_then(|e| photocraft_formats::from_extension(&e)) == Some(photocraft_formats::Format::OpenExr)
        && app.session.active().is_some_and(|st| st.doc.mode == photocraft_color::ColorMode::Rgb && st.doc.depth == photocraft_color::SampleType::F32)
}

/// The OpenEXR options a command or control call asks for, which skip the prompt.
pub fn options_param(params: &Value, cmd: &str) -> Result<Option<ExrOptions>, String> {
    photocraft_engine::file_cmds::exr_param(params, cmd).map_err(|e| e.to_string())
}

/// The params a save with `options` is recorded with.
pub fn record(options: ExrOptions, step: &mut Value) {
    step["exrCompression"] = ExrOptions::compression_name(options.compression).into();
    step["exrTiles"] = options.tiles.into();
    step["exrPremultiplied"] = options.premultiplied.into();
    step["exrHalf"] = options.half.into();
}

/// Parks the save behind the prompt. A prompt already waiting is never replaced.
pub fn park(app: &mut PhotocraftApp, path: String, copy: bool, record: &'static str) -> Result<(), String> {
    park_dialog(app, path, copy, record).map(drop)
}

/// [`park`], returning the id of the form it opened.
pub fn park_dialog(app: &mut PhotocraftApp, path: String, copy: bool, record: &'static str) -> Result<DialogId, String> {
    let doc = app.active_doc_id()?;
    let save = ParkedSave { doc, path, copy, record, format: ParkedFormat::Exr };
    format_prompts::park_with(app, save, |app| {
        params::open_param(app, KEY, DialogFields::new(), Value::Null, |fields: &mut DialogFields| {
            ParamDialog::command(KEY, tl!("OpenEXR Options"), rows()).values(Bind::bound(fields))
        })
    })
}

/// The form's rows, starting at the defaults.
fn rows() -> Vec<Param> {
    // A two-way row starting at its first option.
    let choice = |key: &str, label: &'static str, options: [(&str, &'static str); 2]| {
        let default = options[0].0.to_owned();
        let options = options.iter().map(|(id, label)| ((*id).to_owned(), Label::from(*label))).collect();
        Param::new(key, label, ParamKind::choice(options, Some(default)))
    };
    let compressions = vec![
        ("none".to_owned(), Label::from(tl!("None"))),
        ("rle".to_owned(), Label::from(tl!("RLE"))),
        ("zips".to_owned(), Label::from(tl!("ZIPS"))),
        ("zip".to_owned(), Label::from(tl!("ZIP"))),
        ("piz".to_owned(), Label::from(tl!("PIZ"))),
    ];
    vec![
        choice("layout", tl!("Layout"), [("scanlines", tl!("Scanlines")), ("tiles", tl!("Tiles"))]),
        choice("alpha", tl!("Alpha"), [("straight", tl!("Straight")), ("premultiplied", tl!("Premultiplied"))]),
        Param::new("compression", tl!("Compression"), ParamKind::choice(compressions, Some("zip".to_owned()))),
        choice("sampleType", tl!("Sample Type"), [("float", tl!("32-bit Float")), ("half", tl!("16-bit Half"))]),
    ]
}

/// The options the form's values choose.
fn options(fields: &DialogFields) -> ExrOptions {
    ExrOptions {
        compression: fields.text("compression").and_then(ExrOptions::compression_from_name).unwrap_or_default(),
        tiles: fields.text("layout") == Some("tiles"),
        premultiplied: fields.text("alpha") == Some("premultiplied"),
        half: fields.text("sampleType") == Some("half"),
    }
}

/// OK: writes the parked save with the form's options, and journals it.
pub(crate) fn run(app: &mut PhotocraftApp, ctx: &egui::Context, result: ParamResult) {
    let Some(save) = app.parked_save.take_if(|save| matches!(save.format, ParkedFormat::Exr)) else { return };
    let options = options(&result.fields);
    // The next prompt starts at this answer.
    result.remember(ctx);
    let settings = ExportSettings { exr: options, ..save.settings(app) };
    let mut step = save.step();
    record(options, &mut step);
    let ParkedSave { doc, path, copy, record, .. } = save;
    app.write_answered_save(ctx, doc, path, &settings, copy, (record, step));
}

/// Cancel: the parked save is dropped.
pub(crate) fn cancel(app: &mut PhotocraftApp, _ctx: &egui::Context, _dialog: DialogId) {
    if app.parked_save.take_if(|save| matches!(save.format, ParkedFormat::Exr)).is_some() {
        format_prompts::canceled(app);
    }
}
