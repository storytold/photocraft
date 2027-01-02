//! The save waiting on a format's options: JPEG, TIFF, Targa and DDS Options are one hosted
//! dialog (`HostedFormatOptions`) and one parked save, so the park, the cancel and the write are
//! written once here and each format keeps its start facts and its answer.
//!
//! A save [`park`]s behind the dialog and returns. `dialogs::run` draws the dialog and [`take`]
//! (a `dialogs::TAKERS` entry) takes its answer: OK writes the save through the format's `finish`
//! and journals it, Cancel drops it.

use craft::ui::dialog::{DialogId, DialogResult, StackDialog};
use craft::ui::patterns::form_dialogs::{FormatOptions, HostedFormatOptions};
use photocraft_doc::DocId;
use serde_json::{Value, json};

use super::{dds_options_ui, jpeg_options_ui, pdf_options_ui, targa_options_ui, tiff_options_ui};
use crate::{ExportSettings, PhotocraftApp};

/// A save waiting on a format's options.
pub struct ParkedSave {
    /// The document that requested the save, even if tabs change while the dialog is open.
    pub doc: DocId,
    /// Where the document goes.
    pub path: String,
    /// The document keeps its path and unsaved changes: Save a Copy, or a format that can't hold its
    /// layers. Content Credentials aren't counted here; the write asks about them itself.
    pub copy: bool,
    /// The step the answered save is recorded as, so an action being recorded keeps it:
    /// `file.saveAs` for Save As (#2032), `file.saveACopy` for Save a Copy (#4373), and
    /// `file.save` (with no path) for File › Save writing the document's own file (#3531).
    pub record: &'static str,
    /// Whether `path` was named for this save, not taken from the document as File › Save does.
    pub picked: bool,
    /// The format asked about, with what only its answer needs.
    pub format: ParkedFormat,
    /// Save As › ICC Profile, answered before the format prompt (#26063): `Some(false)` writes
    /// the file without the document's profile. `None` embeds it, as before.
    pub embed_profile: Option<bool>,
}

/// The format a [`ParkedSave`] asks about.
pub enum ParkedFormat {
    /// JPEG Options.
    Jpeg(jpeg_options_ui::Parked),
    /// TIFF Options.
    Tiff(tiff_options_ui::Parked),
    /// Targa Options.
    Targa,
    /// DDS Options.
    Dds,
    /// Save as PDF, a dialog of its own ([`pdf_options_ui`]).
    Pdf(Box<pdf_options_ui::Parked>),
}

impl ParkedSave {
    /// The save settings of the waiting document (its path resolves linked smart objects), even
    /// if another tab is active now. Closed meanwhile, the active tab's, and the write reports
    /// the closed document. Save a Copy is not a document save, so it gets no Content Credentials
    /// warning (#16838).
    pub fn settings(&self, app: &mut PhotocraftApp) -> ExportSettings {
        let settings = app.with_document(self.doc, |app| Ok(app.save_settings())).unwrap_or_else(|_| app.save_settings());
        ExportSettings { document_save: self.record != "file.saveACopy", embed_icc: self.embed_profile.unwrap_or(settings.embed_icc), ..settings }
    }

    /// Whether the answered save is a copy, decided again now: a save that was a copy only because its
    /// file couldn't hold the document adopts the file once that has changed meanwhile, however
    /// the change was made (a script step, an action, the control channel). Only Save a Copy is a copy by choice, which
    /// stays; a save parked as not a copy stays not a copy here (`write_document` adds what the Content Credentials setting makes of it).
    /// A document closed meanwhile keeps the parked answer: the write reports it.
    pub fn copy_now(&self, app: &mut PhotocraftApp) -> bool {
        if !self.copy || self.record == "file.saveACopy" {
            return self.copy;
        }
        app.with_document(self.doc, |app| app.saves_copy(&self.path, None)).unwrap_or(self.copy)
    }

    /// The params the answered save is recorded with before the format adds its own: the path,
    /// none for a plain Save, which writes whichever file the action is played on (#3531).
    pub fn step(&self) -> Value {
        let mut step = if self.record == "file.save" { json!({}) } else { json!({"path": self.path}) };
        if let Some(embed) = self.embed_profile {
            step["embedProfile"] = embed.into();
        }
        step
    }
}

/// Parks `save` behind `dialog` and opens it; the id of the dialog. Refuses while another save
/// waits, on its format options or on Save As's ICC Profile question.
pub fn park<D: StackDialog>(app: &mut PhotocraftApp, save: ParkedSave, dialog: D) -> Result<DialogId, String> {
    if app.save_options_open() {
        return Err(crate::SAVE_OPTIONS_OPEN.into());
    }
    let id = app.framework.dialogs.open(dialog);
    app.parked_save = Some(save);
    Ok(id)
}

/// Takes the dialog's answer for the parked save (a `dialogs::TAKERS` entry): answers a pending
/// JPEG size request, then writes the save on OK or drops it on Cancel. Everything it drains is
/// taken once, so a second pass in the same frame finds nothing and changes nothing.
pub fn take(app: &mut PhotocraftApp, ctx: &egui::Context) {
    jpeg_options_ui::poll_estimate(app, ctx);
    let Some(result) = app.framework.dialogs.take::<HostedFormatOptions>() else { return };
    let Some(save) = app.parked_save.take() else { return };
    if matches!(result, DialogResult::Ok(_))
        && let Some(refused) = refused(app, &save)
    {
        crate::dialogs::save_all::failed(app, save.doc, &refused);
        app.ui.status = crate::i18n::fmt(tl!("Save failed: {error}"), &[("error", &refused)]);
        app.ui.status_error = true;
        return;
    }
    // A mismatched or unknown answer drops the save as a cancel does.
    match result {
        DialogResult::Ok(FormatOptions::Jpeg(options)) if matches!(save.format, ParkedFormat::Jpeg(_)) => jpeg_options_ui::finish(app, ctx, save, options),
        DialogResult::Ok(FormatOptions::Tiff(options)) if matches!(save.format, ParkedFormat::Tiff(_)) => tiff_options_ui::finish(app, ctx, save, options),
        DialogResult::Ok(FormatOptions::Targa(options)) if matches!(save.format, ParkedFormat::Targa) => targa_options_ui::finish(app, ctx, save, options),
        DialogResult::Ok(FormatOptions::Dds(options)) if matches!(save.format, ParkedFormat::Dds) => dds_options_ui::finish(app, ctx, save, options),
        _ => canceled(app),
    }
    // Save All's own turn came earlier in this pass: a save of its run that the answer just wrote
    // leaves a recording now, before anything else can save.
    crate::dialogs::save_all::note_current_save(app);
}

/// Why `save` may not write the document's file any more: the document's file is no longer the one parked (another document
/// was saved over it, or it was given another file), or another document may have been saved over it while the options were open.
fn refused(app: &PhotocraftApp, save: &ParkedSave) -> Option<String> {
    let st = app.session.documents().iter().find(|st| st.doc.id == save.doc).filter(|_| !save.picked)?;
    if st.path.as_deref() != Some(save.path.as_str()) {
        return Some(tl!("the file being saved is no longer this document's file; save the document again").into());
    }
    st.file_in_question.then(|| crate::app::files::FILE_IN_QUESTION.into())
}

/// The save was canceled: nothing is written.
pub(super) fn canceled(app: &mut PhotocraftApp) {
    app.ui.status = tl!("Save canceled").into();
    app.ui.status_error = false;
}

/// The `formatOptions` dialog of the control API: parks a save of `params.path` as Save As
/// does (no copy, recorded as `file.saveAs`) behind the options of `params.format` (`jpeg`,
/// `tiff`, `targa` or `dds`). The request opens the prompt for the format it names, whatever the
/// path's extension. Save as PDF isn't offered: it reads and embeds profile files with the user's
/// authority, and `app.save` takes its choices within the client's own. The path being drawn goes
/// into the document first, as for Save As (#33131).
pub fn open(app: &mut PhotocraftApp, _ctx: &egui::Context, params: &Value) -> Result<DialogId, String> {
    let format = params.get("format").and_then(Value::as_str).ok_or("formatOptions: `format` must be a string")?;
    let path = params.get("path").and_then(Value::as_str).ok_or("formatOptions: `path` must be a string")?.to_owned();
    let record = "file.saveAs";
    let park = match format {
        "jpeg" => jpeg_options_ui::park_dialog,
        "tiff" => tiff_options_ui::park_dialog,
        "targa" => targa_options_ui::park_dialog,
        "dds" => dds_options_ui::park_dialog,
        "pdf" => return Err("formatOptions: save a PDF with `app.save`, which takes `pdfStandard` and the other PDF choices".into()),
        other => return Err(format!("unknown format options `{other}`")),
    };
    // [`park`] refuses while another save waits: before the drawing goes in.
    if app.save_options_open() {
        return Err(crate::SAVE_OPTIONS_OPEN.into());
    }
    crate::vector_ui::save_draft(app)?;
    park(app, path, false, record)
}

/// OK on the open dialog, then [`take`], as the button and the next pass do.
#[cfg(test)]
pub fn confirm(app: &mut PhotocraftApp, ctx: &egui::Context) {
    app.framework.dialogs.confirm::<HostedFormatOptions>(ctx);
    take(app, ctx);
}
