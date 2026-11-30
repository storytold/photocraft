//! File › Export › Render Video's format dialog: which file type the frames are written as, before the folder is
//! picked. It remembers the type last used.

use craft::ui::contract::Bind;
use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::{DialogFields, Param, ParamDialog, ParamKind, ParamResult};
use craft::ui::runtime::env::Label;
use photocraft_doc::DocId;
use serde_json::{Value, json};

use crate::PhotocraftApp;

/// The dialog's key.
pub(crate) const KEY: &str = "renderVideoFormat";

/// The command that writes the frames.
const COMMAND: &str = "file.export.renderVideo";

/// The types Render Video writes, as `format` and its label: one file per frame, or one animated GIF.
pub(crate) const FORMATS: [(&str, &str); 6] =
    [("png", "PNG"), ("exr", "OpenEXR"), ("tif", "TIFF"), ("jpg", "JPEG"), ("tga", "Targa"), ("gif", "Animated GIF")];

/// The type the dialog starts at the first time.
const DEFAULT_FORMAT: &str = "png";

fn dialog(fields: &mut DialogFields) -> ParamDialog<'_> {
    let options: Vec<(String, Label)> = FORMATS.iter().map(|(id, label)| ((*id).to_string(), Label::from(tl!(label)))).collect();
    let params = vec![Param::new("format", tl!("Format"), ParamKind::choice(options, Some(DEFAULT_FORMAT.to_string())))];
    ParamDialog::new(KEY, tl!("Render Video"), params).values(Bind::bound(fields))
}

/// Opens the dialog for the active document.
pub(crate) fn open(app: &mut PhotocraftApp) -> Result<DialogId, String> {
    let document = app.session.active().ok_or("no document")?.doc.id;
    Ok(crate::dialogs::params::open_param(app, KEY, DialogFields::default(), json!(document.0), dialog))
}

/// Whether the parameter dialog `key` is this one.
pub(crate) fn owns(key: &str) -> bool {
    key == KEY
}

/// The format the dialog's values pick, one of [`FORMATS`].
pub(crate) fn format(fields: &DialogFields) -> Option<&'static str> {
    let picked = fields.text("format")?;
    FORMATS.iter().map(|(id, _)| *id).find(|id| *id == picked)
}

/// OK: remembers the format, asks for the folder, then renders the document the dialog was opened for in it.
pub(crate) fn run(app: &mut PhotocraftApp, ctx: &egui::Context, result: ParamResult) {
    let captured = crate::dialogs::params::captured(app, KEY);
    let (Some(document), Some(format)) = (captured.as_u64().map(DocId), format(&result.fields)) else { return };
    result.remember(ctx);
    let _ = ask_folder_and_render(app, document, format);
}

/// Asks for the folder and renders `document` there as `format`.
pub(crate) fn ask_folder_and_render(app: &mut PhotocraftApp, document: DocId, format: &str) -> Result<Value, String> {
    let format = format.to_string();
    app.ask_folder(move |app, dir| app.with_document(document, |app| app.run(COMMAND, json!({"dir": dir, "format": format}))))
}
