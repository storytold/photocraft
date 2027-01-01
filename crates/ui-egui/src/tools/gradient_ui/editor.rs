//! The Gradient tool's Gradient Editor (#28934): a click on the options bar's gradient preview opens the Layer Style
//! dialog's Gradient Editor ([`GradientEditorDialog::for_tool`]) over the gradient the tool paints with. The dialog is
//! modal and resizable and keeps its size for the next opening. OK stores the edited gradient in the tool with one
//! `gradient.presets.stop {action: "set"}`, Cancel and Escape leave the tool's gradient as it was; neither adds a
//! history state.
//!
//! Its Presets box lists the Gradients panel's presets (#28939, `editor_presets`): a click loads a preset into the dialog.
//! The Name field shows the edited gradient's name, "Custom" once it is edited, and New adds the gradient as edited under
//! that name after the last folder, selected in the box, at once (#28940). OK stores the Name with the gradient.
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
use serde_json::{Value, json};

use super::{selected_gradient, stops};
use crate::dialogs::layer_style::gradient_field::{GradientEditorDialog, TOOL_EDITOR_KEY, take_accepted_name};
use crate::{PhotocraftApp, panel_docking};

#[path = "editor_presets.rs"]
pub(crate) mod editor_presets;

use editor_presets::PresetsBox;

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
    let current = &app.session.presets().gradient;
    let (shown, name) = (stops::of_preset(current, fg, bg), current.name.clone());
    // A click on the document's canvas samples into the selected colour stop (#28959).
    let canvas = app.session.active_index().map(|idx| crate::canvas::document_display::CanvasHost::primary(app, idx).canvas_id());
    let presets = PresetsBox::new(app);
    app.framework.dialogs.open(GradientEditorDialog::for_tool(shown).sampling(canvas).with_presets(name, presets));
}

/// Once per pass, among the dialog results: the open editor's Presets box takes the library as it is now and its
/// actions run (#28939, #28940); an editor closed with OK stores its gradient and Name in the tool. A cancelled editor
/// changes nothing.
pub(crate) fn take(app: &mut PhotocraftApp, ctx: &egui::Context) {
    if let Some(open) = app.framework.dialogs.get_mut_by_id::<GradientEditorDialog>(dialog()) {
        // The box is refreshed from the app, which the open dialog is part of: it travels out and back.
        let Some(mut presets) = open.take_presets() else { return };
        presets.refresh(app);
        let actions = presets.take_actions();
        if let Some(open) = app.framework.dialogs.get_mut_by_id::<GradientEditorDialog>(dialog()) {
            open.put_presets(presets);
        }
        if actions.is_empty() {
            return;
        }
        if let Some(key) = editor_presets::run(app, ctx, dialog(), actions)
            && let Some(presets) = app.framework.dialogs.get_mut_by_id::<GradientEditorDialog>(dialog()).and_then(GradientEditorDialog::presets_mut)
        {
            presets.select(key);
        }
        return;
    }
    if let Some(DialogResult::Ok(edited)) = app.framework.dialogs.take_by_id::<GradientEditorDialog>(dialog()) {
        let name = take_accepted_name(ctx);
        store(app, &edited.stops, name);
    }
}

/// Stores `edited` as the Gradient tool's gradient, named `name` when given (#28940). A gradient that did not change
/// runs nothing.
fn store(app: &mut PhotocraftApp, edited: &GradientStops, name: Option<String>) {
    let (fg, bg) = (app.session.tools.foreground, app.session.tools.background);
    let preset = app.session.presets().gradient.clone();
    let name = name.filter(|name| !name.trim().is_empty() && name.trim() != preset.name);
    if stops::of_preset(&preset, fg, bg) == *edited && name.is_none() {
        return;
    }
    let mut params = stops::preset_params(edited, &preset);
    if let (Some(name), Value::Object(fields)) = (name, &mut params) {
        fields.insert("name".into(), json!(name));
    }
    if let Err(error) = app.run(photocraft_engine::presets::gradients::STOP, params) {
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

#[cfg(test)]
#[path = "editor_presets_tests.rs"]
mod editor_presets_tests;

#[cfg(test)]
#[path = "editor_name_new_tests.rs"]
mod editor_name_new_tests;
