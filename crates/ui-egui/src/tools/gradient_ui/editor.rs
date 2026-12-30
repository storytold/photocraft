//! The Gradient tool's Gradient Editor (#28934): a click on the options bar's gradient preview opens the Layer Style
//! dialog's Gradient Editor ([`GradientEditorDialog::for_tool`]) over the gradient the tool paints with. The dialog is
//! modal and resizable and keeps its size for the next opening. OK stores the edited gradient in the tool with one
//! `gradient.presets.stop {action: "set"}`, Cancel and Escape leave the tool's gradient as it was; neither adds a
//! history state. Save As Preset adds the gradient as edited to the Gradients panel and leaves the dialog open.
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
use serde_json::Value;

use super::{selected_gradient, stops};
use crate::dialogs::layer_style::gradient_field::{GradientEditorDialog, TOOL_EDITOR_KEY};
use crate::{PhotocraftApp, panel_docking};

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
    let shown = stops::of_preset(&app.session.presets().gradient, fg, bg);
    // A click on the document's canvas samples into the selected colour stop (#28959).
    let canvas = app.session.active_index().map(|idx| crate::canvas::document_display::CanvasHost::primary(app, idx).canvas_id());
    app.framework.dialogs.open(GradientEditorDialog::for_tool(shown).sampling(canvas));
}

/// Once per pass, among the dialog results: Save As Preset picked in the open editor adds its gradient as a preset; an
/// editor closed with OK stores its gradient in the tool. A cancelled editor changes nothing.
pub(crate) fn take(app: &mut PhotocraftApp, _ctx: &egui::Context) {
    if let Some(open) = app.framework.dialogs.get_mut_by_id::<GradientEditorDialog>(dialog()) {
        if open.take_save() {
            let edited = open.current().stops.clone();
            save(app, &edited);
        }
        return;
    }
    if let Some(DialogResult::Ok(edited)) = app.framework.dialogs.take_by_id::<GradientEditorDialog>(dialog()) {
        store(app, &edited.stops);
    }
}

/// Stores `edited` as the Gradient tool's gradient. A gradient that did not change runs nothing.
fn store(app: &mut PhotocraftApp, edited: &GradientStops) {
    let (fg, bg) = (app.session.tools.foreground, app.session.tools.background);
    let preset = app.session.presets().gradient.clone();
    if stops::of_preset(&preset, fg, bg) == *edited {
        return;
    }
    if let Err(error) = app.run(photocraft_engine::presets::gradients::STOP, stops::preset_params(edited, &preset)) {
        report(app, error);
    }
}

/// Adds `edited` to the Gradients panel as a new preset.
fn save(app: &mut PhotocraftApp, edited: &GradientStops) {
    let preset = app.session.presets().gradient.clone();
    let mut params = stops::preset_params(edited, &preset);
    if let Value::Object(fields) = &mut params {
        fields.remove("action");
    }
    if let Err(error) = app.run("gradient.presets.new", params) {
        report(app, error);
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
