//! Raw Options for a save: what File › Save a Copy asks before it writes headerless raw pixels
//! (`.raw`, #31049), as the reference application's dialog does: the file type and creator
//! (`PRAW`, `8BIM`, shown and never changed), the header size in bytes (0 to 32768), Save
//! Transparency, the channel order, and a note that the format stores neither mode nor size.
//!
//! The copy waits behind this form on the dialog host. OK writes it and records a
//! `file.saveACopy` step with `rawHeader` and `rawInterleaved`, which plays back without the
//! dialog; Cancel and Escape write nothing. Automation never sees the dialog: it passes the two
//! parameters to `file.saveACopy` itself. A document the writer can't hold yet
//! (`photocraft_io::photoshop_raw::check_writable`) gets its message instead of the dialog.
//!
//! A document that kept its file's header (Raw Options' Retain When Saving, #29377) writes that
//! header back unchanged: the form shows its size greyed. Not measured, so not offered: Save
//! Transparency (greyed), and a typed header size on top of a kept header.

use craft::ui::contract::Bind;
use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::{DialogFields, FieldValue, Param, ParamDialog, ParamKind, ParamResult};
use craft::ui::runtime::env::Label;
use photocraft_doc::DocId;
use photocraft_engine::file_cmds::RawSaveParams;
use photocraft_io::photoshop_raw::MAX_SAVE_HEADER;
use serde_json::{Value, json};

use crate::dialogs::params;
use crate::{ExportSettings, PhotocraftApp};

/// The dialog's key.
pub const KIND: &str = "rawSaveOptions";

/// The command the copy is recorded as.
const COMMAND: &str = "file.saveACopy";

/// Whether the hosted dialog with `key` is this one.
pub(crate) fn owns(key: &str) -> bool {
    key == KIND
}

/// `true` when `path` names a raw pixel file.
pub fn is_raw_path(path: &str) -> bool {
    photocraft_engine::file_cmds::is_raw_pixels_path(path)
}

/// The raw pixel choices a command or recorded step makes (`"rawHeader"`, `"rawInterleaved"`),
/// which skip the dialog; `None` when it names neither.
pub fn choice_param(params: &Value, cmd: &str) -> Result<Option<RawSaveParams>, String> {
    let choice = RawSaveParams::from_params(params, cmd).map_err(|e| e.to_string())?;
    Ok(Some(choice).filter(|c| *c != RawSaveParams::default()))
}

/// The header document `doc` kept from its file, if it kept one.
fn kept_header(app: &PhotocraftApp, doc: DocId) -> Option<std::sync::Arc<[u8]>> {
    app.session.documents().iter().find(|st| st.doc.id == doc).and_then(|st| st.raw_header.clone())
}

/// `settings` for writing document `doc` as raw pixels with `choice`: the header the document
/// kept from its file, or as many zero bytes as chosen.
pub(crate) fn settings_for(app: &PhotocraftApp, doc: DocId, choice: RawSaveParams, settings: ExportSettings) -> Result<ExportSettings, String> {
    let raw = choice.options_for(kept_header(app, doc).as_ref(), COMMAND).map_err(|e| e.to_string())?;
    Ok(ExportSettings { raw: Some(raw), ..settings })
}

/// Opens the dialog for a copy of the active document to `path`. A document the writer refuses
/// gets the writer's message, and no dialog.
pub fn open(app: &mut PhotocraftApp, path: String) -> Result<DialogId, String> {
    if app.framework.dialogs.open_dialogs().iter().any(|d| d.key.as_deref() == Some(KIND)) {
        return Err(crate::SAVE_OPTIONS_OPEN.into());
    }
    let st = app.session.active().ok_or("no document")?;
    photocraft_io::photoshop_raw::check_writable(&st.doc).map_err(|e| e.to_string())?;
    let doc = st.doc.id;
    let kept = st.raw_header.as_ref().map(|h| i64::try_from(h.len()).unwrap_or(i64::MAX));
    let fields = DialogFields::from_pairs([
        ("fileType", FieldValue::Text("PRAW".into())),
        ("fileCreator", FieldValue::Text("8BIM".into())),
        ("header", FieldValue::Int(kept.unwrap_or(0))),
        ("transparency", FieldValue::Bool(false)),
        ("order", FieldValue::Text("interleaved".into())),
    ]);
    let captured = json!({"document": doc.0, "path": path, "kept": kept});
    Ok(params::open_param_unsaved(app, KIND, fields, captured, move |fields: &mut DialogFields| {
        ParamDialog::command(KIND, tl!("Raw Options"), rows(kept)).values(Bind::bound(fields))
    }))
}

/// The form's rows; `kept` is the size of the header the document kept from its file.
fn rows(kept: Option<i64>) -> Vec<Param> {
    let options = |pairs: &[(&str, &str)]| pairs.iter().map(|(id, label)| ((*id).to_owned(), Label::from((*label).to_owned()))).collect::<Vec<_>>();
    let header = match kept {
        Some(len) => Param::new("header", tl!("Header (bytes)"), ParamKind::int(Some(len), Some(len), len)).disabled(),
        None => Param::new("header", tl!("Header (bytes)"), ParamKind::int(Some(0), i64::try_from(MAX_SAVE_HEADER).ok(), 0)),
    };
    let mut rows = vec![
        Param::new("fileType", tl!("File Type"), ParamKind::text("PRAW")).disabled(),
        Param::new("fileCreator", tl!("File Creator"), ParamKind::text("8BIM")).disabled(),
        header,
        Param::new("transparency", tl!("Save Transparency"), ParamKind::bool(false)).disabled(),
        Param::new(
            "order",
            tl!("Save Channels In"),
            ParamKind::radio(options(&[("interleaved", tl!("Interleaved Order")), ("planar", tl!("Non-interleaved Order"))]), Some("interleaved".into())),
        ),
    ];
    if kept.is_some() {
        rows.push(Param::read_only_text("kept", Label::Empty, tl!("The header kept from the opened file is written back unchanged.")).full_width());
    }
    rows.push(
        Param::read_only_text("note", Label::Empty, tl!("This format does not store the image mode or size, so the image may not open again completely."))
            .full_width(),
    );
    rows
}

/// The choices the form's `fields` make. A kept header is not a choice: its size is left out.
pub(crate) fn answer(fields: &DialogFields, kept: bool) -> RawSaveParams {
    let header = fields.int("header").and_then(|h| u64::try_from(h).ok()).map(|h| h.min(MAX_SAVE_HEADER));
    RawSaveParams { header: header.filter(|_| !kept), interleaved: Some(fields.text("order") != Some("planar")) }
}

/// The document the dialog saves, read from its captured value: the dialog closes with it.
pub(crate) fn document(captured: &Value) -> Option<DocId> {
    captured.get("document").and_then(Value::as_u64).map(DocId)
}

/// Cancel: nothing is written.
pub(crate) fn cancel(app: &mut PhotocraftApp, _ctx: &egui::Context, _dialog: DialogId) {
    crate::format_prompts::canceled(app);
}

/// OK: writes the copy with the form's choices and records the step; a failure goes to the status line.
pub(crate) fn run(app: &mut PhotocraftApp, _ctx: &egui::Context, result: ParamResult) {
    let captured = params::captured(app, &result.key);
    let (Some(doc), Some(path)) = (document(&captured), captured["path"].as_str().map(str::to_owned)) else { return };
    let choice = answer(&result.fields, !captured["kept"].is_null());
    let written = app.with_document(doc, |app| {
        let document = app.session.active().ok_or("no document")?.doc.clone();
        let settings = ExportSettings { document_save: false, ..app.save_settings() };
        let settings = settings_for(app, doc, choice, settings)?;
        crate::view_cmds::write_copy_with(app, &document, &path, &settings)
    });
    match written {
        Ok(_) => {
            let mut step = json!({"path": path});
            choice.record(&mut step);
            app.record_copy_overwrite(doc, &path, &mut step);
            photocraft_engine::actions_cmds::note_automation_step(&mut app.session, COMMAND, &step);
            app.session.journal.push((COMMAND.into(), step));
        }
        Err(e) => {
            app.ui.status = crate::i18n::fmt(tl!("Save failed: {error}"), &[("error", &e)]);
            app.ui.status_error = true;
        }
    }
}

#[cfg(test)]
#[path = "raw_save_options_ui_tests.rs"]
mod tests;
