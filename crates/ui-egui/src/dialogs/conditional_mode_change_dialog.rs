//! File › Automate › Conditional Mode Change… (#13676), laid out like Photoshop's dialog: a
//! Source Mode section of eight independent checkboxes in two columns with All and None, and a
//! Target Mode section whose Mode list holds the modes the command converts to.
//!
//! The checkboxes are one custom row of the command's form: `from` is the list of ticked source
//! ids and `to` the target id, so OK, Reset and `ui.dialog.set` work as for every form.

use craft::behavior::ColumnWidth;
use craft::ui::buttons::Button;
use craft::ui::choice::Checkbox;
use craft::ui::contract::{Bind, Props as _, Show as _, ShowContainer as _};
use craft::ui::layout::GridFit;
use craft::ui::layout_components::{Grid, Row, Stack};
use craft::ui::patterns::form_dialogs::{DialogFields, FieldValue, Param, ParamDialog, ParamKind, ParamResult};
use craft::ui::runtime::env::Label;
use serde_json::{Value, json};

use crate::PhotocraftApp;

pub(crate) const COMMAND: &str = "file.automate.conditionalModeChange";

/// Photoshop's mode order. The checkboxes fill the left column, then the right one, and the
/// ticked ones go to `from` in this order.
const SOURCES: [(&str, &str); 8] = [
    ("bitmap", "Bitmap"),
    ("grayscale", "Grayscale"),
    ("duotone", "Duotone"),
    ("indexed", "Indexed Color"),
    ("rgb", "RGB Color"),
    ("cmyk", "CMYK Color"),
    ("lab", "Lab Color"),
    ("multichannel", "Multichannel"),
];

/// The targets the command converts to, in the same order.
const TARGETS: [(&str, &str); 4] = [("grayscale", "Grayscale"), ("rgb", "RGB Color"), ("cmyk", "CMYK Color"), ("lab", "Lab Color")];

/// The rows of the dialog. They open with the sources and target of the last run that converted a document (#13680),
/// else Photoshop's first open, RGB Color to Grayscale. Neither follows the document's mode, and the engine's
/// preferences keep them, so the rows opt out of the dialog's own remembered values.
pub(crate) fn rows(app: &PhotocraftApp) -> Vec<Param> {
    let saved = app.session.prefs().dialogs.get(COMMAND).and_then(Value::as_object).and_then(|s| settings(s.get("from"), s.get("to")));
    let (from, to) =
        saved.map_or_else(|| (json!(["rgb"]), "grayscale".to_owned()), |s| (s["from"].clone(), s["to"].as_str().unwrap_or("grayscale").to_owned()));
    let targets = TARGETS.iter().map(|(id, label)| ((*id).to_owned(), Label::from(tl!(label)))).collect();
    source_target_rows(from, ParamKind::choice(targets, Some(to)))
}

fn source_target_rows(from: Value, target: ParamKind) -> Vec<Param> {
    vec![
        Param::section(tl!("Source Mode")),
        Param::custom("from", Label::Empty, sources_row).opens_with(FieldValue::Json(from)).full_width(),
        Param::section(tl!("Target Mode")),
        Param::new("to", tl!("Mode"), target).not_remembered(),
    ]
}

/// A recorded step owns its source set; omission means every source, independently of menu memory.
/// Keep explicit values verbatim, as the engine accepts legacy source forms and decides whether they match.
pub(crate) fn open_recorded(app: &mut PhotocraftApp, values: &Value) -> Result<craft::ui::dialog::DialogId, String> {
    // Keep the old schema editor's target choices/default and validation, independent of menu memory.
    let spec = photocraft_engine::commands::find(COMMAND).ok_or_else(|| "Conditional Mode Change has no command".to_owned())?;
    let target = Param::parse_list(spec.params).into_iter().find(|p| p.key == "to").ok_or_else(|| "Conditional Mode Change has no target field".to_owned())?;
    let params = source_target_rows(json!("any"), target.kind);
    let mut fields = DialogFields::new();
    fields.set("from", FieldValue::Json(values.get("from").cloned().unwrap_or_else(|| json!("any"))));
    Ok(crate::dialogs::params::open_param(app, COMMAND, fields, Value::Null, move |fields| {
        ParamDialog::command(COMMAND, tl!("Conditional Mode Change"), params.clone()).values(Bind::bound(fields))
    }))
}

/// The `ParamFamily::run` of the dialog: OK runs the command and, when it converted the document, keeps its sources and
/// target for the next open. Cancel never reaches here, and a run that converted nothing keeps the settings from
/// before, as in Photoshop.
pub(crate) fn run(app: &mut PhotocraftApp, ctx: &egui::Context, result: ParamResult) {
    let params = crate::filter_dialog::command_params(COMMAND, &result.fields);
    let record_again = crate::actions::record_again::owns_dialog(app, result.id);
    // To Grayscale with one channel active discards the rest, so an ordinary OK asks first, as Image › Mode › Grayscale
    // does (#29064). A playing action and Record Again go on from the reply and are not asked.
    if !record_again
        && crate::actions::token_of(app, result.id).is_none()
        && converts_to_grayscale(app, &params)
        && let Some(asked) = super::grayscale_mode_prompt::ask_channel(app, Some(params.clone()))
    {
        if let Err(error) = asked {
            crate::notices::error(app, error);
        }
        return;
    }
    match crate::filter_dialog::run_command(app, ctx, COMMAND, result) {
        // An ordinary OK is remembered by `filter_dialog::finish`, before a playing action resumes. Record Again never
        // reaches it and wraps the executed command reply.
        Ok(r) if record_again => remember(app, &params, r.get("result").unwrap_or(&Value::Null)),
        Ok(_) => {}
        Err(error) => crate::notices::error(app, error),
    }
}

/// Whether `params` convert the active colour document to Grayscale.
fn converts_to_grayscale(app: &PhotocraftApp, params: &Value) -> bool {
    use photocraft_doc::ColorMode;
    let source = match app.session.active().map(|state| state.doc.mode) {
        Some(ColorMode::Rgb) => "rgb",
        Some(ColorMode::Cmyk) => "cmyk",
        Some(ColorMode::Lab) => "lab",
        Some(ColorMode::Indexed) => "indexed",
        _ => return false,
    };
    params["to"].as_str().is_some_and(|to| norm(to) == "grayscale") && ticked(&params["from"], source)
}

/// Keeps a run's sources and target in the preferences' dialogs map, when the run converted the document.
pub(crate) fn remember(app: &mut PhotocraftApp, params: &Value, result: &Value) {
    if result.get("changed").and_then(Value::as_bool) != Some(true) {
        return;
    }
    if let Some(saved) = settings(params.get("from"), params.get("to")) {
        app.session.prefs.edit(|p| p.dialogs.insert(COMMAND.into(), saved));
    }
}

/// `from` and `to` as stored settings: the known source ids in list order (`"any"` meaning every
/// one) and a known target id. Anything else (a hand-edited preferences file, a value set over the
/// control channel) is `None`, so the defaults are used instead of it.
fn settings(from: Option<&Value>, to: Option<&Value>) -> Option<Value> {
    let matches = |value: &str, id: &str| value.eq_ignore_ascii_case(id) || (id == "grayscale" && value.eq_ignore_ascii_case("gray"));
    let to = to?.as_str()?;
    let to = TARGETS.iter().find(|(id, _)| matches(to, id))?.0;
    let given = from?;
    let known = |value: &Value| value.as_str().is_some_and(|value| value.eq_ignore_ascii_case("any") || SOURCES.iter().any(|(id, _)| matches(value, id)));
    match given {
        Value::String(_) if known(given) => {}
        Value::Array(values) if values.iter().all(known) => {}
        _ => return None,
    }
    // Preferences and automation values are not trusted. Only the eight known ids are copied,
    // instead of allocating a normalized string for every input or its unbounded spelling.
    let selected = |id: &str| {
        let is = |value: &Value| value.as_str().is_some_and(|value| value.eq_ignore_ascii_case("any") || matches(value, id));
        match given {
            Value::Array(values) => values.iter().any(is),
            value => is(value),
        }
    };
    let from: Vec<&str> = SOURCES.iter().map(|(id, _)| *id).filter(|id| selected(id)).collect();
    (!from.is_empty()).then(|| json!({"from": from, "to": to}))
}

/// A mode id spelled as the command reads it.
fn norm(v: &str) -> String {
    let v = v.to_ascii_lowercase();
    if v == "gray" { "grayscale".into() } else { v }
}

/// `from` as JSON: the opening "any", the list the checkboxes write, or what `ui.dialog.set` gave.
fn from_value(fields: &DialogFields) -> Value {
    fields.get("from").and_then(|v| serde_json::to_value(v).ok()).unwrap_or(Value::Null)
}

/// Is source `id` ticked? `from` takes every form the command does ("any", one mode, a list),
/// and keeps it as it is until a checkbox changes.
fn ticked(from: &Value, id: &str) -> bool {
    let is = |v: &str| {
        let v = norm(v);
        v == "any" || v == id
    };
    match from {
        Value::Array(a) => a.iter().filter_map(Value::as_str).any(is),
        Value::String(v) => is(v),
        _ => true,
    }
}

/// The two columns of checkboxes, each as wide as its widest label.
const COLUMNS: &[ColumnWidth] = &[ColumnWidth::Content, ColumnWidth::Content];

/// The eight checkboxes in two columns, All and None under them. Laid out by the framework's grid and row: in an egui
/// `Grid` the framework's checkboxes took the whole height left in the dialog, one row each.
fn sources_row(ui: &mut egui::Ui, fields: &mut DialogFields, _: &mut craft::ui::patterns::form_dialogs::CustomContext) -> egui::Response {
    let from = from_value(fields);
    let mut on = SOURCES.map(|(id, _)| ticked(&from, id));
    let before = on;
    let response = Stack::new()
        .show(ui, |ui, _| {
            Grid::new(COLUMNS).fit(GridFit::Fixed).show(ui, |ui, _| {
                for row in 0..4 {
                    for i in [row, row + 4] {
                        Checkbox::new(Bind::bound(&mut on[i])).label(tl!(SOURCES[i].1)).show(ui);
                    }
                }
            });
            Row::new().show(ui, |ui, _| {
                for (label, all) in [(tl!("All"), true), (tl!("None"), false)] {
                    if Button::new(label).show(ui).clicked() {
                        on = [all; 8];
                    }
                }
            });
        })
        .output;
    if on != before {
        let ticked: Vec<&str> = SOURCES.iter().zip(on).filter(|(_, on)| *on).map(|((id, _), _)| *id).collect();
        fields.set("from", FieldValue::Json(json!(ticked)));
    }
    response
}

#[cfg(test)]
#[path = "../conditional_mode_change_controls_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "../conditional_mode_change_sticky_tests.rs"]
mod sticky_tests;
