//! Edit › Stroke…: a Photoshop-style options dialog for the existing `edit.stroke` command.
//! The engine remains directly callable with parameters by CLI, MCP and Actions.

use std::borrow::Cow;

use craft::ui::contract::Bind;
use craft::ui::dialog::{DialogId, StackDialog as _};
use craft::ui::patterns::form_dialogs::{DialogFields, FieldValue, HostedParamDialog, Param, ParamDialog, ParamKind, ParamResult};
use craft::ui::runtime::env::{Label, UnitKind};
use craft::ui::runtime::memory::SaveKey;
use photocraft_color::BlendMode;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::dialogs::blend_options::{
    BEHIND, CLEAR, blending_params, blending_rows, forced_preserve_transparency, opening_fields, remember_blending, with_painting_modes,
};
use crate::dialogs::params::{captured, open_param};

/// The command of the dialog, which is also its dialog key.
pub const COMMAND: &str = "edit.stroke";
const REMEMBER: &str = "photocraft.dialog.edit.stroke";
const LOCATIONS: [(&str, &str); 3] = [("inside", "Inside"), ("center", "Center"), ("outside", "Outside")];

/// The dialog's rows, with the Preserve Transparency the target forces.
fn rows(app: &PhotocraftApp, foreground: [f32; 3], preserve: Option<bool>) -> Vec<Param> {
    let locations = LOCATIONS.iter().map(|(k, l)| (k.to_string(), Label::from(tl!(l)))).collect();
    let mut rows = vec![
        Param::new("width", tl!("Width:"), ParamKind::number(Some(1.0), Some(250.0), 1.0, 1.0, 0)).unit(UnitKind::Pixels),
        Param::new("color", tl!("Color:"), ParamKind::color(Some(foreground))),
        Param::new("location", tl!("Location:"), ParamKind::radio(locations, Some("center".into()))),
    ];
    // Background and transparency locks force Preserve off and on respectively. A mask or
    // channel leaves the box editable but has no transparency of its own.
    let transparency = preserve.is_none()
        && crate::canvas::paint_target(app).as_str() == Some("pixels")
        && app.session.active().is_some_and(|st| !photocraft_engine::fill_cmds::normal_is_threshold(st.doc.mode));
    rows.extend(blending_rows(app, preserve, false).into_iter().map(|row| match row.key.as_str() {
        "mode" => with_painting_modes(row, transparency),
        "preserveTransparency" if preserve.is_none() => row.enabled_when_in("mode", BlendMode::LAYER_MODES.map(|m| m.key())),
        _ => row,
    }));
    rows
}

/// Open Stroke with the current editing target captured, retaining the command's channel-view behavior.
pub fn open(app: &mut PhotocraftApp) -> DialogId {
    let target = app.with_mask_target(COMMAND, json!({}));
    let target = target.get("target").cloned().unwrap_or_else(|| crate::canvas::paint_target(app));
    let preserve = forced_preserve_transparency(app, &target);
    let mut held = json!({ "target": target });
    if let Some(st) = app.session.active() {
        held["document"] = json!(st.doc.id.0);
        held["exactRgb"] = json!(st.doc.depth == photocraft_doc::SampleType::F32);
        held["layer"] = json!(st.active_layer);
    }
    let [r, g, b, _] = app.session.tools.foreground;
    // Even a colour saved by an older version must give way to the current Foreground.
    let rows: Vec<_> = rows(app, [r, g, b], preserve).into_iter().map(|row| if row.key == "color" { row.not_remembered() } else { row }).collect();
    let mut defaults = DialogFields::new();
    for row in &rows {
        if let Some(value) = row.kind.default_value() {
            defaults.set(row.key.clone(), value);
        }
    }
    let title = Label::from(tl!("Stroke"));
    let fields = opening_fields(app.ctx(), COMMAND);
    open_param(app, COMMAND, fields, held, move |fields| {
        // Alt+Reset keeps the swatch shown now, even after a pick in this dialog.
        let mut reset = defaults.clone();
        if let Some(color) = fields.get("color") {
            reset.set("color", color.clone());
        }
        ParamDialog::new(COMMAND, title.clone(), Cow::Owned(rows.clone())).values(Bind::bound(fields)).remember(SaveKey::named(REMEMBER)).reset_to(reset)
    })
}

/// Take the foreground press only for Stroke. As in Fill, an empty sample consumes
/// the press. A successful pick changes Foreground but leaves the swatch (and the
/// colour its picker starts from) alone.
pub(crate) fn pick_on_canvas(app: &mut PhotocraftApp, at: [f64; 2]) -> bool {
    let dialogs = &app.framework.dialogs;
    let Some(dialog) = dialogs.stack().top().and_then(|id| dialogs.get_by_id::<HostedParamDialog>(id)).filter(|d| d.key() == Some(COMMAND)) else {
        return false;
    };
    let swatch = dialog.fields().color("color");
    let options = app.ui.tool_options.eyedropper;
    let Some([r, g, b]) = crate::canvas::sampling::pick(app, at, options.size, options.source) else { return true };
    if let Err(e) = app.run("tools.setColors", json!({"foreground": [r, g, b, 1.0]})) {
        crate::notices::error(app, e);
    } else if let Some(held) = app.framework.captured.get_mut(COMMAND) {
        held["canvasPick"] = json!({"swatch": swatch, "color": [r, g, b]});
    }
    true
}

/// The `edit.stroke` params of the dialog's fields and the captured editing target.
pub fn params(f: &DialogFields, held: &Value) -> Value {
    let mut p = blending_params(f);
    if matches!(f.text("mode"), Some(BEHIND | CLEAR)) {
        p.remove("preserveTransparency");
    }
    if let Some(width) = f.number("width") {
        p.insert("width".into(), json!(width));
    }
    if let Some(color) = f.color("color") {
        p.insert("color".into(), crate::color_picker_ui::PickerDomain::for_form(held).color_value(craft::theme::Srgba::from_rgb_array(color)));
    }
    if let Some(location) = f.text("location") {
        p.insert("location".into(), json!(location));
    }
    if let Some(target) = held.get("target") {
        p.insert("target".into(), target.clone());
    }
    Value::Object(p)
}

/// Whether the dialog `key` is the Stroke dialog.
pub(crate) fn owns(key: &str) -> bool {
    key == COMMAND
}

/// OK is held until the document and layer are the ones the dialog opened on.
pub(crate) fn check(app: &mut PhotocraftApp, result: &ParamResult) -> Result<(), Label> {
    let captured = &captured(app, &result.key);
    let st = app.session.active().ok_or_else(|| Label::from(tl!("The document is closed")))?;
    if captured.get("document").and_then(Value::as_u64) != Some(st.doc.id.0) || captured.get("layer") != Some(&json!(st.active_layer)) {
        return Err(Label::from(tl!("The document or active layer changed. Open Stroke again.")));
    }
    Ok(())
}

/// Stroke with the confirmed choices and, when it succeeds, remember them for the next open.
pub(crate) fn run(app: &mut PhotocraftApp, ctx: &egui::Context, mut result: ParamResult) {
    let captured = captured(app, &result.key);
    // A later picker edit wins. Otherwise apply the last canvas pick to OK only.
    if let Some(pick) = captured.get("canvasPick")
        && pick["swatch"] == json!(result.fields.color("color"))
        && let Ok(color) = serde_json::from_value(pick["color"].clone())
    {
        result.fields.set("color", FieldValue::Color(color));
    }
    match app.run(COMMAND, params(&result.fields, &captured)) {
        Ok(_) => {
            remember_blending(ctx, &result);
            if let Some(color) = result.fields.color("color")
                && app.session.tools.foreground[..3] != color
                && let Err(e) = app.run("tools.setColors", json!({"foreground": color}))
            {
                crate::notices::error(app, e);
            }
        }
        Err(e) if e == photocraft_engine::extra_cmds::NOTHING_TO_STROKE => {
            crate::dialogs::alerts::alert(app, tl!(photocraft_engine::extra_cmds::NOTHING_TO_STROKE));
        }
        Err(e) => crate::notices::error(app, e),
    }
}

#[cfg(test)]
mod alt_reset_tests;
#[cfg(test)]
mod color_source_tests;
#[cfg(test)]
mod eyedropper_tests;
#[cfg(test)]
mod remember_scripted_tests;
#[cfg(test)]
mod tests;
