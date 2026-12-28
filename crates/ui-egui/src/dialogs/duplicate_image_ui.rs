//! Image › Duplicate… dialog (#14588): the copy's name and whether to copy the merged layers only.
//! The menu and the palette open it; holding Alt while choosing the item, and `engine.execute image.duplicate`
//! with params, still duplicate at once. Nothing is remembered: each opening proposes the defaults again.
use craft::ui::contract::Bind;
use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::{DialogFields, Param, ParamDialog, ParamKind, ParamResult};
use craft::ui::runtime::env::Label;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::dialogs::params;

/// The command the dialog runs; also the dialog's key.
pub const KEY: &str = "image.duplicate";

/// Whether the hosted dialog with `key` is this one.
pub(crate) fn owns(key: &str) -> bool {
    key == KEY
}

/// The name the source is shown under: the file's name, extension included, once it is saved.
fn source_label(app: &PhotocraftApp) -> Option<String> {
    let st = app.session.active()?;
    let saved = st.path.as_deref().and_then(|p| std::path::Path::new(p).file_name()).map(|n| n.to_string_lossy().into_owned());
    Some(saved.unwrap_or_else(|| st.doc.name.clone()))
}

/// Opens the dialog on the active document. `merged` presets the checkbox, as a script that asks for the dialog does.
pub fn open(app: &mut PhotocraftApp, merged: bool) -> Result<DialogId, String> {
    let st = app.session.active().ok_or("no document")?;
    let proposal = format!("{} copy", st.doc.name);
    // A lone layer leaves nothing to merge.
    let single = st.doc.layer_count() <= 1;
    let source = source_label(app).unwrap_or_default();
    let merged = merged && !single;
    Ok(params::open_param_unsaved(app, KEY, DialogFields::new(), json!({"document": st.doc.id.0}), move |fields: &mut DialogFields| {
        let rows = vec![
            Param::new("source", tl!("Duplicate:"), ParamKind::text(source.clone())).disabled(),
            Param::new("name", tl!("As:"), ParamKind::text(proposal.clone())).select_on_focus(),
            if single {
                Param::new("mergedOnly", tl!("Duplicate merged layers only"), ParamKind::bool(false)).disabled()
            } else {
                Param::new("mergedOnly", tl!("Duplicate merged layers only"), ParamKind::bool(merged))
            },
        ];
        ParamDialog::command(KEY, tl!("Duplicate Image"), rows).values(Bind::bound(fields))
    }))
}

/// Whether the open `image.duplicate` dialog is the menu's: it captured its document. An action step's dialog (the
/// recorded editor, Record Again) is the generic schema dialog under the same key and captured nothing; it goes the
/// generic way, so playback resumes and Record Again confirms.
fn from_menu(app: &PhotocraftApp) -> bool {
    params::captured(app, KEY).get("document").is_some()
}

/// Refuses an OK after the active document changed, so the dialog stays open with the reason.
pub(crate) fn check(app: &mut PhotocraftApp, result: &ParamResult) -> Result<(), Label> {
    if !from_menu(app) {
        return crate::dialogs::filter_dialog::check(app, result);
    }
    let captured = params::captured(app, KEY);
    let st = app.session.active().ok_or_else(|| Label::from(tl!("The document is closed")))?;
    if captured["document"].as_u64() != Some(st.doc.id.0) {
        return Err(Label::from(tl!("The active document changed. Choose Duplicate again.")));
    }
    Ok(())
}

/// The `image.duplicate` params the dialog stands for. An empty As: is sent as it is: the command names the copy
/// like a new document.
pub fn params(f: &DialogFields) -> Value {
    json!({"name": f.text("name").unwrap_or_default(), "mergedOnly": f.bool("mergedOnly").unwrap_or(false)})
}

/// Cancel: the menu's dialog leaves nothing to undo; an action step's dialog stops or releases its playback.
pub(crate) fn cancel(app: &mut PhotocraftApp, ctx: &egui::Context, dialog: DialogId) {
    if !from_menu(app) {
        crate::dialogs::filter_dialog::cancel(app, ctx, dialog);
    }
}

/// OK: duplicates the document. The dialog closes a pass after `check` accepted its OK, so the document is judged again
/// here: one that became active in between (a background open) is not copied under the typed name.
pub(crate) fn run(app: &mut PhotocraftApp, ctx: &egui::Context, result: ParamResult) {
    if !from_menu(app) {
        return crate::dialogs::filter_dialog::run(app, ctx, result);
    }
    if let Err(reason) = check(app, &result) {
        return crate::notices::error(app, reason.as_str().to_owned());
    }
    let outcome = app.run_command(KEY, params(&result.fields));
    super::alerts::report(app, outcome);
}

#[cfg(test)]
#[path = "duplicate_image_ui/tests.rs"]
mod tests;
