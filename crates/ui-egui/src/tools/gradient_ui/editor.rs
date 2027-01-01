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
use crate::dialogs::layer_style::gradient_field::{GradientEditorDialog, TOOL_EDITOR_KEY, take_accepted_name};
use crate::{PhotocraftApp, panel_docking};

#[path = "editor_presets.rs"]
pub(crate) mod editor_presets;

use editor_presets::PresetsBox;

/// What the Gradient tool's Gradient Editor opened on: the stops shown and the tool's gradient they show, whose hidden
/// opaque transparency stops OK keeps.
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
    let (shown, name) = (stops::of_preset(&preset, fg, bg), preset.name.clone());
    app.gradient.tool_editor = Some(Opening { stops: shown.clone(), preset });
    app.gradient.refocus_picker = app.gradient.picker_focused;
    app.gradient.editor_doc = app.session.active().map(|st| st.doc.id);
    // A click on the document's canvas samples into the selected colour stop (#28959).
    let canvas = app.session.active_index().map(|idx| crate::canvas::document_display::CanvasHost::primary(app, idx).canvas_id());
    let presets = PresetsBox::new(app);
    app.framework.dialogs.open(GradientEditorDialog::for_tool(shown, fg, bg).sampling(canvas).with_presets(name, presets));
}

/// Once per pass, among the dialog results: the open editor takes the current foreground and background colours, its
/// Presets box takes the library as it is now and its actions run (#28939, #28940); an editor closed with OK stores its
/// gradient and Name in the tool. A cancelled editor changes nothing.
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
        let ran = editor_presets::run(app, ctx, dialog(), actions);
        if let Some(open) = app.framework.dialogs.get_mut_by_id::<GradientEditorDialog>(dialog()) {
            if let Some(name) = ran.saved {
                open.saved_as(name);
            }
            if let Some(presets) = open.presets_mut() {
                if let Some(folder) = ran.open {
                    presets.open_folder(folder);
                }
                if let Some(key) = ran.select {
                    presets.select(key);
                }
            }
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
    if let Some(DialogResult::Ok(edited)) = app.framework.dialogs.take_by_id::<GradientEditorDialog>(dialog()) {
        let name = take_accepted_name(ctx);
        if let Some(opening) = opening {
            store(app, &edited.stops, name, &opening);
        }
    }
}

/// Stores `edited` as the Gradient tool's gradient, named `name` when given (#28940); an empty Name stores "Custom" for
/// an edited gradient (as New does), or the name of the preset whose stops it shows. A gradient the dialog did not change from `opening`, under the same name, runs nothing.
fn store(app: &mut PhotocraftApp, edited: &GradientStops, name: Option<String>, opening: &Opening) {
    let custom = crate::dialogs::layer_style::gradient_field::CUSTOM;
    // An empty Name means Custom for an edited gradient; an unedited one keeps the name it has.
    let unchanged = opening.unchanged(edited);
    let name = name
        .map(|name| match (name.trim().is_empty(), unchanged) {
            (false, _) => name,
            (true, true) => opening.preset.name.clone(),
            (true, false) => shown_preset(app, edited).unwrap_or_else(|| custom.to_owned()),
        })
        .filter(|name| name.trim() != opening.preset.name);
    if unchanged && name.is_none() {
        return;
    }
    if app.session.presets().gradient != opening.preset {
        report(app, tl!("The Gradient tool's gradient changed while the Gradient Editor was open; the edit was not stored").to_string());
        return;
    }
    // A preset loaded into the editor and not edited is selected as the tool's gradient as it is (its own midpoints
    // too), so the Gradients panel and the picker mark it (#28939).
    let (fg, bg) = (app.session.tools.foreground, app.session.tools.background);
    let loaded = name.as_deref().and_then(|name| {
        let library = &app.session.presets().gradients;
        // Only a name the library holds once: a name shared by an imported subfolder's preset would select the first.
        let mut same_name = library.iter().flat_map(|group| group.all_items()).filter(|preset| preset.name == name);
        same_name.next().filter(|preset| same_name.next().is_none() && stops::of_preset(preset, fg, bg) == *edited)
    });
    if let Some(preset) = loaded.map(|preset| preset.name.clone()) {
        if let Err(error) = app.run("gradient.presets.select", json!({"preset": preset, "applyToLayer": false})) {
            report(app, error);
        }
        return;
    }
    let mut params = stops::preset_params(edited, &opening.preset);
    if let (Some(name), Value::Object(fields)) = (name, &mut params) {
        fields.insert("name".into(), json!(name));
    }
    if let Err(error) = app.run(photocraft_engine::presets::gradients::STOP, params) {
        report(app, error);
    }
}

/// The name of the one preset of the library whose stops are `edited`, as a loaded and unedited preset shows.
fn shown_preset(app: &PhotocraftApp, edited: &GradientStops) -> Option<String> {
    let (fg, bg) = (app.session.tools.foreground, app.session.tools.background);
    let mut same = app.session.presets().gradients.iter().flat_map(|group| group.all_items()).filter(|preset| stops::of_preset(preset, fg, bg) == *edited);
    same.next().filter(|_| same.next().is_none()).map(|preset| preset.name.clone())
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
