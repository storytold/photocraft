//! File › Automate › PDF Presentation…: a hosted form with the Source Files list (Browse…,
//! Remove, Add Open Files, Sort By Name; drag rows or Cmd+[ / Cmd+] to reorder) and the output
//! options (encoding, JPEG quality, PDF resolution). OK asks for the .pdf to write and runs the
//! engine command with the list in row order.
//!
//! The list holds paths only. Add Open Files offers the open documents that have a file, as
//! Load Files into Stack does; an open document's unsaved edits would not survive a read back
//! from its file, which is why the command's `{"document":id}` inputs (automation) flatten the
//! document instead and the dialog does not pretend a path is the same thing.

use std::path::PathBuf;

use craft::ui::contract::Bind;
use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::{DialogFields, FieldValue, HostedParamDialog, Param, ParamDialog, ParamKind, ParamResult};
use craft::ui::runtime::env::Label;
use serde_json::{Value, json};

use craft::ui::runtime::drag::OsFile;

use crate::PhotocraftApp;
use crate::dialogs::params;

/// The command id of PDF Presentation, which is also its dialog's key.
pub const COMMAND: &str = "file.automate.pdfPresentation";

const ENCODINGS: [(&str, &str); 2] = [("jpeg", "JPEG"), ("zip", "ZIP (lossless)")];

fn opts(list: &[(&'static str, &'static str)]) -> Vec<(String, Label)> {
    list.iter().map(|(id, label)| ((*id).to_owned(), Label::from(tl!(label)))).collect()
}

/// Opens PDF Presentation… with an empty Files list.
pub fn open(app: &mut PhotocraftApp) -> DialogId {
    let rows = vec![
        Param::files("files", tl!("Source Files")).open_files(open_files(app)),
        Param::section(tl!("Output Options")),
        Param::new("encoding", tl!("Encoding"), ParamKind::choice(opts(&ENCODINGS), Some("jpeg".into()))),
        Param::new("quality", tl!("JPEG Quality"), ParamKind::number(Some(0.0), Some(12.0), 10.0, 1.0, 0)),
        Param::new("pdfResolution", tl!("PDF Resolution"), ParamKind::number(Some(1.0), Some(2400.0), 300.0, 1.0, 0)),
    ];
    let title = Label::from(tl!("PDF Presentation…"));
    params::open_param(app, COMMAND, DialogFields::new(), Value::Null, move |fields: &mut DialogFields| {
        let ready = paths(fields).is_some();
        ParamDialog::command(COMMAND, title.clone(), rows.clone()).values(Bind::bound(fields)).ok_enabled(ready)
    })
}

/// The open documents that have a file, in tab order (what Add Open Files adds).
fn open_files(app: &PhotocraftApp) -> Vec<PathBuf> {
    app.session.documents().iter().filter_map(|d| d.path.clone()).map(PathBuf::from).collect()
}

/// The files list as the command's input array, in row order; `None` while it is empty, which
/// is also when OK stays disabled.
fn paths(fields: &DialogFields) -> Option<Value> {
    let list: Vec<String> = fields
        .list("files")?
        .iter()
        .filter_map(|v| match v {
            FieldValue::Text(path) => Some(path.clone()),
            _ => None,
        })
        .collect();
    (!list.is_empty()).then(|| json!(list))
}

/// OK: ask for the .pdf to write, then merge. Cancelling the picker writes nothing, as the
/// reference application's cancelled save does.
pub(crate) fn run(app: &mut PhotocraftApp, _ctx: &egui::Context, result: ParamResult) {
    let Some(input) = paths(&result.fields) else {
        app.ui.status = tl!("Add the files to merge").to_string();
        app.ui.status_error = true;
        return;
    };
    let encoding = result.fields.text("encoding").unwrap_or("jpeg").to_string();
    let quality = result.fields.number("quality").unwrap_or(10.0);
    let pdf_resolution = result.fields.number("pdfResolution").unwrap_or(300.0);
    let outcome = app.pick_save("presentation.pdf", move |app, path| {
        // The picker's suggested extension covers bare names, but a typed one passes through
        // unchanged: the command writes PDF bytes whatever the name says, so refuse a name that
        // says otherwise.
        let is_pdf = std::path::Path::new(&path).extension().is_some_and(|ext| ext.eq_ignore_ascii_case("pdf"));
        if !is_pdf {
            return Err(tl!("PDF Presentation writes a PDF: choose a name ending in .pdf").to_string());
        }
        let r = app.run(COMMAND, json!({"input": input, "path": path, "encoding": encoding, "quality": quality, "pdfResolution": pdf_resolution}));
        if let Ok(v) = &r {
            crate::notices::io_result_warnings(app, v, tl!("PDF saved"));
        }
        app.sync_views();
        r
    });
    if let Err(error) = outcome
        && error != crate::file_dialog::CANCELLED
    {
        crate::notices::error(app, error);
    }
}

/// Whether the dialog is open: the window's drop target asks every pass, as a drop while it is
/// belongs in the Source Files list — and only a target that knows opts into taking files under
/// the dialog's modal layer.
pub(crate) fn is_open(app: &PhotocraftApp) -> bool {
    app.framework.dialogs.open_dialogs().iter().any(|d| d.key.as_deref() == Some(COMMAND))
}

/// Files dropped on the window while PDF Presentation is open join its Source Files list
/// instead of opening or placing, as a drop on the dialog means: the dialog is what the files
/// are for. Reads the list, appends the paths it does not hold yet and writes it back; folders
/// are skipped with a status note, as Browse does not take them either. Answers whether the
/// dialog was open and took the drop.
pub(crate) fn feed_dropped(app: &mut PhotocraftApp, ctx: &egui::Context, files: &[OsFile]) -> bool {
    let Some(open) = app.framework.dialogs.open_dialogs().into_iter().find(|d| d.key.as_deref() == Some(COMMAND)) else {
        return false;
    };
    // The list reads through the dialog's typed fields: `json_fields` serializes a files row as the
    // bare array it holds, not the (files, folder, useFolder) shape the picker's write takes.
    let mut merged: Vec<String> = app
        .framework
        .dialogs
        .get_by_id::<HostedParamDialog>(open.id)
        .and_then(|dialog| {
            dialog.fields().list("files").map(|items| {
                items
                    .iter()
                    .filter_map(|v| match v {
                        FieldValue::Text(path) => Some(path.clone()),
                        _ => None,
                    })
                    .collect()
            })
        })
        .unwrap_or_default();
    let mut folders = 0usize;
    let mut unreadable_names = 0usize;
    for file in files {
        let Some(path) = file.path.as_deref().filter(|path| path.is_absolute()) else { continue };
        if crate::file_open::folder_error(path).is_some() {
            folders += 1;
            continue;
        }
        // A lossy copy would name another file than the one dropped (#6601), so the merge would
        // fail on — or worse, read — the wrong path: refuse the name as Open does.
        let Ok(path) = crate::file_open::path_text(path, false) else {
            unreadable_names += 1;
            continue;
        };
        if !merged.contains(&path) {
            merged.push(path);
        }
    }
    if folders > 0 || unreadable_names > 0 {
        app.ui.status = match (folders, unreadable_names) {
            (0, _) => tl!("Files skipped: their names are not valid Unicode").to_string(),
            (_, 0) => tl!("Folders skipped: drop the files inside them instead").to_string(),
            (_, _) => tl!("Folders and files with non-Unicode names skipped").to_string(),
        };
        app.ui.status_error = true;
    }
    let value = json!({"files": merged, "folder": "", "useFolder": false});
    if let Err(error) = app.framework.dialogs.set_json_field(ctx, open.id, "files", value) {
        log::warn!("PDF Presentation: dropped files did not reach the list: {error}");
    }
    true
}

#[cfg(test)]
#[path = "pdf_presentation_ui/tests.rs"]
mod tests;
