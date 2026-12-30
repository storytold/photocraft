//! Save As's "ICC Profile: <profile name>" box (#26063). The reference application shows it in the Save As dialog,
//! ticked each time the dialog opens; unticked, the file is written without the document's profile, and the open
//! document keeps it. The platform's save dialog can't hold a check box, so once it has answered a path for a
//! document that has a profile, this small dialog asks right after it: OK goes on with the save (and the format's
//! own options, when it has them), Cancel saves nothing. The box is not remembered between opens.
//!
//! A document without a profile is not asked and saves at once, as before (a flat format still writes the profile
//! it assumes for an untagged document). `file.saveAs` with `embedProfile` (scripts, actions, agents) never asks.
//! File › Save that had to ask for a file name gets the same box, and its `file.save` step keeps the answer.
//! A PDF/X that keeps the document's colour needs the profile in the file: unticked, that choice is refused
//! (`services::check_pdf_x_profile`).

use craft::ui::contract::Bind;
use craft::ui::dialog::{DialogId, StackDialog};
use craft::ui::patterns::form_dialogs::{DialogFields, HostedParamDialog, Param, ParamDialog, ParamKind, ParamResult};
use craft::ui::runtime::env::Label;
use photocraft_doc::DocId;
use serde_json::{Value, json};

use crate::dialogs::params;
use crate::{FormatChoices, PhotocraftApp};

/// The dialog's key.
pub const KIND: &str = "file.saveAs.iccProfile";

/// The check box's field, named as `file.saveAs` takes it.
pub const EMBED: &str = "embedProfile";

/// Whether the hosted dialog with `key` is this one.
pub(crate) fn owns(key: &str) -> bool {
    key == KIND
}

/// The document the save is for, captured when the dialog opened: the dialog closes with it.
pub(crate) fn document(captured: &Value) -> Option<DocId> {
    captured.get("document").and_then(Value::as_u64).map(DocId)
}

/// The dialog is open, holding a save back.
pub(crate) fn pending(app: &PhotocraftApp) -> bool {
    let dialogs = &app.framework.dialogs;
    dialogs.stack().ids().any(|id| dialogs.get_by_id::<HostedParamDialog>(id).and_then(StackDialog::key) == Some(KIND))
}

/// The save OK runs, as automation is judged for it: a `file.saveAs` of the held path with the box's answer
/// `embed`. A client whose policy refuses that write cannot make it by answering the question.
pub(crate) fn held_command(app: &PhotocraftApp, embed: bool) -> (String, Value) {
    let captured = params::captured(app, KIND);
    ("file.saveAs".to_owned(), json!({"path": captured.get("path"), EMBED: embed}))
}

/// The held OK. Automation pressing the drawn OK (a synthetic key or click) reaches this without `dialogs::confirm`,
/// so the policy judges the held save here too: a refusal shows under the box and keeps the question open, with
/// nothing written.
pub(crate) fn check(app: &mut PhotocraftApp, result: &ParamResult) -> Result<(), Label> {
    if app.automation_input
        && let Some(authorize) = app.services.automation_command.as_ref()
    {
        let (command, params) = held_command(app, result.fields.bool(EMBED).unwrap_or(true));
        authorize(&command, &params).map_err(|error| Label::from(error.to_string()))?;
    }
    Ok(())
}

/// After the save dialog answered `path` for `doc`: asks about the profile when the document has one and `choices`
/// have no answer yet, and holds the save until OK. `None` saves at once.
pub(crate) fn intercept(app: &mut PhotocraftApp, doc: DocId, path: &str, choices: FormatChoices, plain_save: bool) -> Option<Result<Value, String>> {
    if choices.embed_profile.is_some() {
        return None;
    }
    let state = app.session.documents().iter().find(|st| st.doc.id == doc)?;
    state.doc.icc_profile.as_ref()?;
    let name = crate::chrome_ui::profile_name(&state.doc);
    // The other answers the save already has (a script's Targa bits...), as a step records them.
    let mut answers = json!({});
    choices.record(&mut answers);
    // `record` leaves `tiffLayers` to the save itself; the held save still needs it.
    if let Some(layers) = choices.tiff.and_then(|t| t.layers) {
        answers["tiffLayers"] = layers.into();
    }
    let captured = json!({"document": doc.0, "path": path, "plainSave": plain_save, "choices": answers});
    let label = crate::i18n::fmt(tl!("ICC Profile: {name}"), &[("name", &name)]);
    let id = params::open_param_unsaved(app, KIND, DialogFields::new(), captured, move |fields: &mut DialogFields| {
        let rows = vec![Param::new(EMBED, label.clone(), ParamKind::bool(true))];
        ParamDialog::command(KIND, tl!("Save As"), rows).values(Bind::bound(fields))
    });
    Some(Ok(json!({"path": path, "dialog": id.value(), "confirmationPending": true})))
}

/// OK: the save the dialog held back, with the box's answer. A failure goes to the status bar (and to a Save All
/// run whose save it was); a save that wrote may release a close prompt waiting on it.
pub(crate) fn run(app: &mut PhotocraftApp, ctx: &egui::Context, result: ParamResult) {
    let captured = params::captured(app, &result.key);
    let embed = result.fields.bool(EMBED).unwrap_or(true);
    let doc = document(&captured);
    let outcome = save(app, &captured, embed);
    if let Some(doc) = doc {
        match &outcome {
            Err(e) if e != crate::file_dialog::CANCELLED => super::save_all::failed(app, doc, e),
            Err(_) => {}
            Ok(_) => crate::discard_ui::saved_document(app, ctx, doc),
        }
    }
    super::save_all::note_current_save(app);
    super::alerts::report(app, outcome);
}

/// Cancel or Escape: nothing is written.
pub(crate) fn cancel(app: &mut PhotocraftApp, _ctx: &egui::Context, _id: DialogId) {
    if let Some(doc) = document(&params::captured(app, KIND)) {
        super::discard_ui::save_as_cancelled(app, doc);
    }
    app.ui.status = tl!("Save canceled").into();
    app.ui.status_error = false;
}

/// Runs the held save. Ticked is the default and is not recorded, so the step reads as it did before the box.
fn save(app: &mut PhotocraftApp, captured: &Value, embed: bool) -> Result<Value, String> {
    let doc = document(captured).ok_or("Save As lost its document")?;
    let path = captured.get("path").and_then(Value::as_str).ok_or("Save As lost its file name")?.to_owned();
    let plain_save = captured.get("plainSave").and_then(Value::as_bool).unwrap_or(false);
    let answers = captured.get("choices").cloned().unwrap_or_else(|| json!({}));
    let choices = FormatChoices { embed_profile: (!embed).then_some(false), ..FormatChoices::from_step(&answers, "file.saveAs")? };
    app.save_dialog_picked(doc, path, choices, plain_save)
}
