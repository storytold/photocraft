//! Layer › Rename Layer with several layers selected (#11828): a one-form dialog on the dialog host that names every
//! selected layer at once, optionally numbering them top to bottom ("Frame 001", "Frame 002", ...). OK runs
//! `layer.renameLayer` with the selected layers listed; Cancel and Escape run nothing. One selected layer keeps the
//! in-place rename in the Layers panel.

use craft::ui::contract::Bind;
use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::{DialogFields, Param, ParamDialog, ParamKind, ParamResult};
use craft::ui::runtime::env::Label;
use photocraft_doc::DocId;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::dialogs::params;

/// The dialog's key.
pub const KIND: &str = "renameLayers";

/// Whether the hosted dialog with `key` is the Rename Layers dialog.
pub(crate) fn owns(key: &str) -> bool {
    key == KIND
}

/// The selected layers of the active document, top to bottom as the Layers panel lists them.
fn selected_top_down(app: &PhotocraftApp) -> Vec<u64> {
    let Some(st) = app.session.active() else { return Vec::new() };
    let selected = st.selected_layers();
    let mut rows: Vec<_> = st.doc.walk().into_iter().filter(|(_, _, l)| selected.contains(&l.id)).collect();
    // Top sibling first, a group above its own layers: the path with each index reversed, a prefix sorting first.
    rows.sort_by_key(|(path, _, _)| path.iter().map(|i| std::cmp::Reverse(*i)).collect::<Vec<_>>());
    rows.into_iter().map(|(_, _, l)| l.id.0).collect()
}

/// Opens the dialog when two or more layers are selected, pre-filled with the active layer's name; `None` otherwise.
pub fn open(app: &mut PhotocraftApp) -> Option<DialogId> {
    let layers = selected_top_down(app);
    if layers.len() < 2 {
        return None;
    }
    let st = app.session.active()?;
    let name = st.active_layer.and_then(|id| st.doc.layer(id)).map(|l| l.name.clone()).unwrap_or_default();
    // The layer ids mean something only in the document activation that opened it.
    let captured = json!({"layers": layers, "gen": app.session.active_generation(), "document": st.doc.id.0});
    Some(params::open_param_unsaved(app, KIND, DialogFields::new(), captured, move |fields: &mut DialogFields| {
        let rows = vec![
            Param::new("name", tl!("Name:"), ParamKind::text(name.clone())),
            Param::new("number", tl!("Number Layers"), ParamKind::bool(false)),
            Param::new("start", tl!("Start At:"), ParamKind::int(Some(0), Some(999_999_999), 1)).enabled_when("number", true),
            Param::new("digits", tl!("Digits:"), ParamKind::int(Some(1), Some(9), 3)).enabled_when("number", true),
        ];
        ParamDialog::command(KIND, tl!("Rename Layers"), rows).values(Bind::bound(fields))
    }))
}

/// The document the dialog was opened on: it closes with that document.
pub(crate) fn document(captured: &Value) -> Option<DocId> {
    captured.get("document").and_then(Value::as_u64).map(DocId)
}

/// Refuses OK once another document has been activated since the dialog opened.
pub(crate) fn check(app: &mut PhotocraftApp, result: &ParamResult) -> Result<(), Label> {
    let captured = params::captured(app, &result.key);
    if captured.get("gen").and_then(Value::as_u64) != Some(app.session.active_generation()) {
        return Err(Label::from(tl!("The document changed. Open Rename Layers again.")));
    }
    Ok(())
}

/// The command OK runs: every captured layer renamed, numbered when asked.
pub(crate) fn command(captured: &Value, fields: &DialogFields) -> Value {
    let mut params = json!({"layers": captured.get("layers"), "name": fields.text("name").unwrap_or_default()});
    if fields.bool("number") == Some(true) {
        params["number"] = json!(true);
        params["start"] = json!(fields.int("start").unwrap_or(1));
        params["digits"] = json!(fields.int("digits").unwrap_or(3));
    }
    params
}

/// OK: runs the command; an engine refusal goes to the status line.
pub(crate) fn run(app: &mut PhotocraftApp, _ctx: &egui::Context, result: ParamResult) {
    let params = command(&params::captured(app, &result.key), &result.fields);
    let outcome = app.run("layer.renameLayer", params);
    crate::dialogs::alerts::report(app, outcome);
}
