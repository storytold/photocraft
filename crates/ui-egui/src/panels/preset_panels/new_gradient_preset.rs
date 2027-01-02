//! The name dialog of the gradient fill task bar's picker (#23451): its New button and New Gradient Preset… ask for the
//! preset's name before anything is added. Name starts with the current gradient's name; OK runs
//! `gradient.presets.new` with the layer's gradient and rings the new preset in the picker, Cancel adds nothing.
//!
//! `gradient.presets.new` over the control channel and MCP adds the preset at once, without a dialog.

use craft::ui::contract::Bind;
use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::{DialogFields, Param, ParamDialog, ParamKind, ParamResult};
use craft::ui::runtime::env::Label;
use serde_json::{Value, json};

use super::super::preset_browser::{FillPicker, ring_fill_preset};
use super::run;
use crate::PhotocraftApp;
use crate::dialogs::{alerts, params};

/// The key of the dialog.
pub const KEY: &str = "gradientPresets.new";

/// Whether the hosted dialog with `key` is this one.
pub(crate) fn owns(key: &str) -> bool {
    key == KEY
}

/// Opens the dialog for a preset of `fill`'s gradient, with `name` filled in.
pub(crate) fn open(app: &mut PhotocraftApp, fill: &FillPicker, name: String) -> DialogId {
    let captured = json!({"layer": fill.layer, "stops": fill.stops});
    params::open_param_unsaved(app, KEY, DialogFields::new(), captured, move |fields: &mut DialogFields| {
        // Before the first pass opens the values the name is the suggestion.
        let named = if fields.contains("name") { !typed(fields).is_empty() } else { !name.trim().is_empty() };
        let rows = vec![Param::new("name", tl!("Name:"), ParamKind::text(name.clone())).max_chars(photocraft_engine::brush_preset_cmds::MAX_NAME)];
        let dialog = ParamDialog::command(KEY, tl!("Gradient Name"), rows).values(Bind::bound(fields)).ok_enabled(named);
        if named { dialog } else { dialog.ok_reason(Label::from(tl!("Enter a name for the gradient"))) }
    })
}

fn typed(fields: &DialogFields) -> &str {
    fields.text("name").unwrap_or("").trim()
}

/// OK: adds the preset under the typed name (numbered when another gradient has it) and rings it in the layer's picker.
pub(crate) fn run_ok(app: &mut PhotocraftApp, _ctx: &egui::Context, result: ParamResult) {
    let name = typed(&result.fields);
    if name.is_empty() {
        return alerts::report_error(app, tl!("Enter a name for the gradient"));
    }
    let captured = params::captured(app, KEY);
    let mut p = captured["stops"].clone();
    if !p.is_object() {
        return;
    }
    p["name"] = json!(name);
    if let Some(reply) = run(app, "gradient.presets.new", p)
        && let (Some(layer), Some(added)) = (captured["layer"].as_u64(), reply.get("name").and_then(Value::as_str))
    {
        ring_fill_preset(app, layer, reply.get("group").and_then(Value::as_str).unwrap_or_default(), added);
    }
}
