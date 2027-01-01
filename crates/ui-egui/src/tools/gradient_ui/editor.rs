//! The Gradient tool's Gradient Editor (#28934): a click on the options bar's gradient preview opens the Layer Style
//! dialog's Gradient Editor ([`GradientEditorDialog::for_tool`]) over the gradient the tool paints with. The dialog is
//! modal and resizable and keeps its size for the next opening. OK stores the edited gradient in the tool with one
//! `gradient.presets.stop {action: "set"}`, Cancel and Escape leave the tool's gradient as it was; neither adds a
//! history state. Save As Preset adds the gradient as edited to the Gradients panel and leaves the dialog open.
//!
//! A colour other than the one it shows, picked for a stop that follows the foreground or background colour, stays
//! that colour: the dialog drops the link of a live stop whose colour changed, and its live stops follow the current colours while it is open. OK with
//! nothing edited runs nothing, even when automation changed the tool's gradient while the dialog was open. An edit
//! is stored only over the gradient the dialog opened on: when the tool's gradient changed meanwhile, OK stores
//! nothing and says so, rather than mix the edit with the other gradient's name and midpoints.
//!
//! With a gradient fill layer selected the preview shows the Properties panel instead, which holds that layer's rows.
//!
//! While the dialog is open, `open_dialog` finds it and [`GradientEditorDialog::current`] holds the gradient as edited.
//!
//! While a colour stop is selected in it, the toolbar and the options bar show the Eyedropper and a click on the image
//! gives the stop the colour there with the Eyedropper's Sample Size and Sample (#28959,
//! `canvas_input::DialogPick::GradientStop`). The selected tool stays the Gradient tool underneath, so it shows again
//! however the dialog closes; the foreground colour and the history stay as they are, and Cancel drops the sample.

use craft::color_ui::ui::gradient::GradientStops;
use craft::ui::dialog::{DialogId, DialogResult, dialog_id};
use photocraft_engine::presets::PresetsExt;
use photocraft_engine::presets::gradients::GradientPreset;
use serde_json::{Value, json};

use super::{selected_gradient, stops};
use crate::dialogs::layer_style::gradient_field::{GradientEditorDialog, TOOL_EDITOR_KEY};
use crate::{PhotocraftApp, panel_docking};

/// What the Gradient tool's Gradient Editor opened on: the stops shown and the tool's gradient they show, whose hidden
/// opaque transparency stops OK and Save As Preset keep.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Opening {
    stops: GradientStops,
    preset: GradientPreset,
}

impl Opening {
    /// Whether `edited` is the gradient the dialog opened on, up to what the command grammar tells apart: a live stop
    /// counts as its word whatever colour it shows.
    fn unchanged(&self, edited: &GradientStops) -> bool {
        // Stops at one location may come back in another order: compare them sorted.
        let sorted = |stops: &GradientStops| {
            let mut params = stops::preset_params(stops, &self.preset);
            if let Some(list) = params.get_mut("stops").and_then(Value::as_array_mut) {
                list.sort_by_key(|entry| entry.to_string());
            }
            params
        };
        sorted(edited) == sorted(&self.stops)
    }
}

/// The id of the Gradient tool's Gradient Editor dialog.
pub(crate) fn dialog() -> DialogId {
    dialog_id(TOOL_EDITOR_KEY)
}

/// The Gradient tool's Gradient Editor dialog while it is open.
pub(crate) fn open_dialog(app: &PhotocraftApp) -> Option<&GradientEditorDialog> {
    app.framework.dialogs.get_by_id::<GradientEditorDialog>(dialog())
}

/// The options bar's preview click: with a gradient fill layer selected, the Properties panel with that layer's rows;
/// otherwise the Gradient Editor dialog over the tool's current gradient. An open editor stays as it is.
pub(crate) fn open(app: &mut PhotocraftApp) {
    if selected_gradient(app).is_some() {
        if let Err(error) = panel_docking::show_panel(app, "properties", Some(true)) {
            report(app, error);
        }
        return;
    }
    if open_dialog(app).is_some() {
        return;
    }
    let (fg, bg) = (app.session.tools.foreground, app.session.tools.background);
    let preset = app.session.presets().gradient.clone();
    let shown = stops::of_preset(&preset, fg, bg);
    app.gradient.tool_editor = Some(Opening { stops: shown.clone(), preset });
    app.gradient.refocus_picker = app.gradient.picker_focused;
    app.gradient.editor_doc = app.session.active().map(|st| st.doc.id);
    // A click on the document's canvas samples into the selected colour stop (#28959).
    let canvas = app.session.active_index().map(|idx| crate::canvas::document_display::CanvasHost::primary(app, idx).canvas_id());
    app.framework.dialogs.open(GradientEditorDialog::for_tool(shown, fg, bg).sampling(canvas));
}

/// Once per pass, among the dialog results: the open editor takes the current foreground and background colours, and
/// Save As Preset picked in it adds its gradient as a preset; an editor closed with OK stores its gradient in the
/// tool. A cancelled editor changes nothing.
pub(crate) fn take(app: &mut PhotocraftApp, ctx: &egui::Context) {
    let (fg, bg) = (app.session.tools.foreground, app.session.tools.background);
    // The canvas of the document the editor opened on, while that one is active: its id follows the document's index.
    let active = app.session.active().map(|st| st.doc.id);
    let canvas = if active.is_some() && active == app.gradient.editor_doc {
        app.session.active_index().map(|idx| crate::canvas::document_display::CanvasHost::primary(app, idx).canvas_id())
    } else {
        None
    };
    if let Some(open) = app.framework.dialogs.get_mut_by_id::<GradientEditorDialog>(dialog()) {
        open.set_colors(fg, bg);
        open.set_sampling_canvas(canvas);
        if open.take_save() {
            let edited = open.current().stops.clone();
            save(app, &edited);
        }
        return;
    }
    let opening = app.gradient.tool_editor.take();
    if opening.is_some() {
        // The picker takes the focus back in the few passes after the close: a hidden bar must not take it later.
        app.gradient.refocus_until = ctx.cumulative_pass_nr() + 20;
    }
    app.gradient.editor_doc = None;
    // The picker takes the focus back only while the Gradient tool's bar is the one to show it.
    app.gradient.refocus_picker &= app.ui.tool == crate::Tool::Gradient;
    if let Some(DialogResult::Ok(edited)) = app.framework.dialogs.take_by_id::<GradientEditorDialog>(dialog())
        && let Some(opening) = opening
    {
        store(app, &edited.stops, &opening);
    }
}

/// Stores `edited` as the Gradient tool's gradient. A gradient the dialog did not change from `opening` runs nothing.
fn store(app: &mut PhotocraftApp, edited: &GradientStops, opening: &Opening) {
    if opening.unchanged(edited) {
        return;
    }
    if app.session.presets().gradient != opening.preset {
        report(app, tl!("The Gradient tool's gradient changed while the Gradient Editor was open; the edit was not stored").to_string());
        return;
    }
    if let Err(error) = app.run(photocraft_engine::presets::gradients::STOP, stops::preset_params(edited, &opening.preset)) {
        report(app, error);
    }
}

/// Adds `edited` to the Gradients panel as a new preset and names it in the status bar. A gradient the dialog did not
/// change, while the tool still holds it, is copied by the command with what the dialog does not show (imported
/// midpoints); otherwise it is saved with centred midpoints, and the status bar says so when it had others.
fn save(app: &mut PhotocraftApp, edited: &GradientStops) {
    let Some(opening) = app.gradient.tool_editor.clone() else { return };
    let copy = opening.unchanged(edited) && app.session.presets().gradient == opening.preset;
    let params = if copy {
        json!({})
    } else {
        let mut params = stops::preset_params(edited, &opening.preset);
        if let Value::Object(fields) = &mut params {
            fields.remove("action");
        }
        params
    };
    let off_centre = |m: &[f32]| m.iter().any(|m| (m - 0.5).abs() > 1e-6);
    let dropped = !copy && (off_centre(&opening.preset.color_midpoints) || off_centre(&opening.preset.opacity_midpoints));
    match app.run("gradient.presets.new", params) {
        Ok(reply) => {
            let name = reply.get("name").and_then(Value::as_str).unwrap_or_default();
            app.ui.status_error = false;
            let message = if dropped {
                tl!("Gradient {name} saved without its imported midpoints")
            } else {
                tl!("Gradient {name} saved")
            };
            app.ui.status = crate::i18n::fmt(message, &[("name", name)]);
        }
        Err(error) => report(app, error),
    }
}

fn report(app: &mut PhotocraftApp, error: String) {
    app.ui.status_error = true;
    app.ui.status = error;
}

#[cfg(test)]
#[path = "editor_dialog_tests.rs"]
mod editor_dialog_tests;

#[cfg(test)]
#[path = "editor_eyedropper_tests.rs"]
mod editor_eyedropper_tests;

#[cfg(test)]
#[path = "editor_stops_group_tests.rs"]
mod editor_stops_group_tests;
