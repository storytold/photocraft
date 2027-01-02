//! Photoshop's New Group dialog (Name, Color, Mode, Opacity), opened by Layer › New › Group… and
//! Group from Layers…, the Layers panel menu's New Group… / New Group from Layers… and ⌥-click on
//! the panel's New Group button. OK runs `layer.new.group` / `layer.new.groupFromLayers` with the
//! options as one history step; explicit params from Actions, CLI and MCP run the engine directly.

use craft::ui::contract::Bind;
use craft::ui::dialog::{ButtonPlace, DialogId};
use craft::ui::patterns::form_dialogs::{DialogFields, Param, ParamDialog, ParamKind, ParamResult};
use photocraft_color::BlendMode;
use serde_json::{Map, Value, json};

use crate::PhotocraftApp;
use crate::dialogs::params;

/// Layer › New › Group…; also the key of its dialog.
pub const NEW_GROUP: &str = "layer.new.group";
/// Layer › New › Group from Layers…; also the key of its dialog.
pub const FROM_LAYERS: &str = "layer.new.groupFromLayers";

/// Whether the dialog fronts command `id`.
pub fn fronts(id: &str) -> bool {
    id == NEW_GROUP || id == FROM_LAYERS
}

/// Whether the hosted dialog with `key` is a New Group dialog.
pub(crate) fn owns(key: &str) -> bool {
    fronts(key)
}

/// Open the dialog for `command` with Photoshop's defaults: the next "Group N", no colour, Pass
/// Through, 100 %. Unlike Stroke the choices are not remembered, as in Photoshop.
pub fn open(app: &mut PhotocraftApp, command: &str) -> DialogId {
    let command = if command == FROM_LAYERS { FROM_LAYERS } else { NEW_GROUP };
    let name = app.session.active().map(|st| st.doc.next_numbered_layer_name("Group")).unwrap_or_else(|| "Group 1".into());
    // The window title, as in Photoshop.
    let title = if command == FROM_LAYERS { tl!("New Group from Layers") } else { tl!("New Group") };
    let greyed = greyed_keys(app);
    params::open_param(app, command, DialogFields::new(), Value::Null, move |fields: &mut DialogFields| {
        // The rows of the reference application (#26474): Name and Color, then Mode and Opacity, with OK over Cancel
        // in a column on the right.
        let rows = vec![
            Param::new("name", tl!("Name:"), ParamKind::text(name.clone())).beside_next(),
            super::new_layer_ui::color_param(),
            mode_param(&greyed).beside_next(),
            // New Layer's Opacity row, with the arrow that opens a 0-100 % slider; its range reads as the reference's
            // New Group dialog words it (#25807).
            super::new_layer_ui::layer_opacity_param().tooltip(tl!("Minimum: 0, Maximum: 100")),
        ];
        ParamDialog::command(command, title, rows).values(Bind::bound(fields)).shaped(|dialog| dialog.button_place(ButtonPlace::Side))
    })
}

/// The keys of the modes the active document greys for a new group (#18278).
fn greyed_keys(app: &PhotocraftApp) -> Vec<String> {
    let greyed = app.session.active().map(|st| photocraft_engine::pixel_fill::group_greyed_modes(st.doc.mode, st.doc.depth)).unwrap_or(&[]);
    greyed.iter().map(|m| m.key().to_string()).collect()
}

/// The Mode row, Pass Through alone in the first of its seven groups, with the `greyed` modes listed but not choosable.
fn mode_param(greyed: &[String]) -> Param {
    let mut row = super::blend_options::blend_param("mode", tl!("Mode:"), true, BlendMode::PassThrough).disabled_options(greyed.iter().cloned());
    if let ParamKind::Blend { modes, .. } = &mut row.kind
        && let Some((entry, _)) = modes.iter_mut().find(|(entry, _)| entry.key == BlendMode::Normal.key())
    {
        entry.group_head = true;
    }
    row
}

/// Only the New Group params are passed to the engine.
pub fn params(f: &DialogFields) -> Value {
    let mut p = Map::new();
    if let Some(name) = f.text("name") {
        p.insert("name".into(), json!(name.trim_matches(' ')));
    }
    for key in ["color", "mode"] {
        if let Some(text) = f.text(key) {
            p.insert(key.into(), json!(text));
        }
    }
    if let Some(opacity) = f.number("opacity") {
        p.insert("opacity".into(), json!(opacity));
    }
    Value::Object(p)
}

/// OK: runs the command the dialog's key names.
pub(crate) fn run(app: &mut PhotocraftApp, _ctx: &egui::Context, result: ParamResult) {
    let outcome = app.run(&result.key, params(&result.fields));
    super::alerts::report(app, outcome);
}

#[cfg(test)]
#[path = "new_group_layout_tests.rs"]
mod new_group_layout_tests;

#[cfg(test)]
mod tests;

#[cfg(test)]
#[path = "new_group_opacity_slider_tests.rs"]
mod new_group_opacity_slider_tests;
