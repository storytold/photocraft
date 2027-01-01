//! The Gradient tool's Gradient Editor (#28934): a click on the options bar's gradient preview opens the Layer Style
//! dialog's Gradient Editor ([`GradientEditorDialog::for_tool`]) over the gradient the tool paints with. The dialog is
//! modal and resizable and keeps its size for the next opening. OK stores the edited gradient in the tool with one
//! `gradient.presets.stop {action: "set"}`, Cancel and Escape leave the tool's gradient as it was; neither adds a
//! history state. Save As Preset adds the gradient as edited to the Gradients panel and leaves the dialog open.
//!
//! A colour picked for a stop that follows the foreground or background colour stays that colour: OK and Save As
//! Preset drop the link of every live stop whose colour changed. OK with nothing edited runs nothing, even when
//! automation changed the tool's gradient while the dialog was open.
//!
//! With a gradient fill layer selected the preview shows the Properties panel instead, which holds that layer's rows.
//!
//! While the dialog is open, `open_dialog` finds it and [`GradientEditorDialog::current`] holds the gradient as edited.

use craft::color_ui::ui::gradient::GradientStops;
use craft::ui::dialog::{DialogId, DialogResult, dialog_id};
use photocraft_engine::presets::PresetsExt;
use serde_json::{Value, json};

use super::{selected_gradient, stops};
use crate::dialogs::layer_style::gradient_field::{GradientEditorDialog, TOOL_EDITOR_KEY};
use crate::{PhotocraftApp, panel_docking};

/// What the Gradient tool's Gradient Editor opened on: the stops shown and the foreground and background colours its
/// live stops showed.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Opening {
    stops: GradientStops,
    fg: [f32; 4],
    bg: [f32; 4],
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
    let shown = stops::of_preset(&app.session.presets().gradient, fg, bg);
    app.gradient.tool_editor = Some(Opening { stops: shown.clone(), fg, bg });
    app.framework.dialogs.open(GradientEditorDialog::for_tool(shown, fg, bg));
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
    let opening = app.gradient.tool_editor.take();
    if let Some(DialogResult::Ok(edited)) = app.framework.dialogs.take_by_id::<GradientEditorDialog>(dialog())
        && let Some(opening) = opening
    {
        store(app, &edited.stops, &opening);
    }
}

/// Stores `edited` as the Gradient tool's gradient. A gradient the dialog did not change from `opening` runs nothing.
fn store(app: &mut PhotocraftApp, edited: &GradientStops, opening: &Opening) {
    if *edited == opening.stops {
        return;
    }
    let edited = stops::unlink_recoloured(edited, opening.fg, opening.bg);
    let preset = app.session.presets().gradient.clone();
    if let Err(error) = app.run(photocraft_engine::presets::gradients::STOP, stops::preset_params(&edited, &preset)) {
        report(app, error);
    }
}

/// Adds `edited` to the Gradients panel as a new preset and names it in the status bar. A gradient the dialog did not
/// change is the tool's own, which the command copies with what the dialog does not show (imported midpoints).
fn save(app: &mut PhotocraftApp, edited: &GradientStops) {
    let Some(opening) = app.gradient.tool_editor.clone() else { return };
    let preset = app.session.presets().gradient.clone();
    let unchanged = *edited == opening.stops && stops::of_preset(&preset, opening.fg, opening.bg) == opening.stops;
    let params = if unchanged {
        json!({})
    } else {
        let mut params = stops::preset_params(&stops::unlink_recoloured(edited, opening.fg, opening.bg), &preset);
        if let Value::Object(fields) = &mut params {
            fields.remove("action");
        }
        params
    };
    match app.run("gradient.presets.new", params) {
        Ok(reply) => {
            let name = reply.get("name").and_then(Value::as_str).unwrap_or_default();
            app.ui.status_error = false;
            app.ui.status = crate::i18n::fmt(tl!("Gradient {name} saved"), &[("name", name)]);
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
