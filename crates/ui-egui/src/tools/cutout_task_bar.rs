//! The contextual task bar for the layer Remove Background has just masked (#19674), in the framework's shared
//! `TaskBar`, centred under the canvas like the mask bar whose place it takes. Left to right:
//!
//! 1. the grip (the bar's);
//! 2. `Fill background with color`: the Color Picker with the foreground colour; OK adds a Solid Color fill layer
//!    `Background N` directly below the layer in one step (`layer.fillBehind`), Cancel adds nothing;
//! 3. `Subtract from mask` and `Add to mask`: the Brush tool with black on white or white on black, no history step;
//! 4. Settings: a popover with Density and Feather (`layer.layerMask.edit`), the Overlay choices Show overlay, Black
//!    and white and On layers (the View Layer Mask and overlay commands, no history step) and Select and Mask…;
//! 5. the ⋯ menu: Reset layer mask, Invert Mask, Load as selection, Disable Mask, More Properties, then the bar's
//!    Hide bar, Reset bar position and Pin bar position.
//!
//! The cut-out state starts when the current history state is Remove Background (right after it or after returning to
//! that History row) with its masked pixel layer alone selected and active. It lasts while the bar's own edits change
//! the mask (Density, Feather, Disable Mask, strokes with its brushes) and ends with another layer or document, another
//! bar's context, or the mask gone. Switching back to a layer or document alone does not resume the old context. The
//! bar shows in that state while nothing is selected, Window › Contextual Task Bar is ticked,
//! and no Crop tool, transform, canvas gesture, type edit, dialog or other tool bar is running. The reference's
//! generative and cloud controls before these are left out: AI features come only through the shared layer (#1199).

use craft::behavior::IconId;
use craft::behavior::kurbo::Point;
use craft::keymap::CommandRef;
use craft::ui::buttons::{Button, IconButton};
use craft::ui::canvas_controls::TaskBar;
use craft::ui::choice::{Radio, RadioGroup};
use craft::ui::contract::{Bind, PopupKind, Props as _, Show as _, ShowContainer as _, clicked};
use craft::ui::display::Divider;
use craft::ui::popover::Popover;
use craft::ui::runtime::env::Label;
use photocraft_doc::{LayerContent, LayerId};
use photocraft_engine::mask_view_cmds::{self, MaskViewMode};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::state::{TaskBarContext, Tool};
use crate::tools::mask_task_bar;

/// The history state Remove Background records (`layer.removeBackground`).
const REMOVE_BACKGROUND: &str = "Remove Background";

/// The layer the bar is for and its mask's state.
struct Target {
    doc: u64,
    layer: LayerId,
    enabled: bool,
    density: f32,
    feather: f32,
    /// How the mask is shown: `None` on the layers (no mask view).
    view: Option<MaskViewMode>,
}

fn target(app: &PhotocraftApp) -> Option<Target> {
    if !app.ui.panels.context_task_bar
        || app.ui.tool == Tool::Crop
        || app.ui.transform.is_some()
        || app.transform_preview.is_some()
        || app.dialog_open()
        || app.ui.text_edit.is_some()
        || crate::canvas::tools::in_gesture(app)
        // Tab in Standard Screen Mode takes the task bar down with the chrome (#16841).
        || crate::view_cmds::chrome_hiding(app)
        // The Adjustment Brush and a selected frame keep their own bars.
        || crate::tools::adjustment_brush::task_bar_eligible(app)
        || crate::frame_tool::task_bar::wanted(app).is_some()
    {
        return None;
    }
    let st = app.session.active()?;
    // With a selection the reference shows the selection's bar.
    if st.doc.selection.is_some() {
        return None;
    }
    let id = cutout_layer(app)?;
    let layer = st.doc.layer(id)?;
    // Hidden by itself or by a group around it: the layer is not on the canvas.
    if !st.doc.shown_at(&st.doc.path_of(id)?) {
        return None;
    }
    let mask = layer.mask.as_ref()?;
    // A filter mask's view takes the canvas over.
    if mask_view_cmds::current(st).is_some_and(|v| v.filter) {
        return None;
    }
    let view = mask_task_bar::view_of(st, id);
    Some(Target { doc: st.doc.id.0, layer: id, enabled: mask.enabled, density: mask.density, feather: mask.feather, view })
}

/// The layer in the cut-out state: the active pixel layer, alone selected and with a layer mask, while the current
/// history state is Remove Background or since the bar showed for it (the task bar's context is still its own).
fn cutout_layer(app: &PhotocraftApp) -> Option<LayerId> {
    let st = app.session.active()?;
    let [id] = st.selected_layers() else { return None };
    let layer = st.doc.layer(*id)?;
    if st.active_layer != Some(*id) || !matches!(layer.content, LayerContent::Raster(_)) || layer.mask.is_none() {
        return None;
    }
    let ours = app.ui.task_bar_track.context == TaskBarContext::Cutout { doc: st.doc.id.0, layer: id.0 };
    let history = &st.history;
    // Undo names the click while it is pending and has no label when History States = 1 leaves no past state.
    let label = if history.selected_from().is_some() { history.current_label() } else { history.undo_label().unwrap_or(history.current_label()) };
    (ours || label == REMOVE_BACKGROUND).then_some(*id)
}

/// Whether the bar can show now.
pub fn eligible(app: &PhotocraftApp) -> bool {
    target(app).is_some()
}

/// One change the bar's members asked for in a run of its body.
enum Change {
    /// Fill behind the layer, through the Color Picker.
    FillBehind,
    /// The Brush tool, with this foreground and background.
    Paint { foreground: &'static str, background: &'static str },
    /// `layer.layerMask.edit` params: one landed Density or Feather value.
    Property(Value),
    /// `view.layerMask`'s mode picked.
    View(&'static str),
    /// The ⋯ menu's row of [`MORE`] at this index.
    More(usize),
}

/// The ⋯ menu's rows above the bar's own, in order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum More {
    Reset,
    Invert,
    Load,
    Enabled,
    Properties,
}

const MORE: [More; 5] = [More::Reset, More::Invert, More::Load, More::Enabled, More::Properties];

fn more_label(t: &Target, row: More) -> &'static str {
    match row {
        More::Reset => tl!("Reset layer mask"),
        More::Invert => tl!("Invert Mask"),
        More::Load => tl!("Load as selection"),
        More::Enabled if t.enabled => tl!("Disable Mask"),
        More::Enabled => tl!("Enable Mask"),
        More::Properties => tl!("More Properties"),
    }
}

/// Shows the bar under the canvas, inside `area` (the canvas body's rect); whether it showed.
pub fn show(app: &mut PhotocraftApp, ui: &mut egui::Ui, area: egui::Rect) -> bool {
    // Another layer or document, or the mask gone, ends the state: coming back to the layer does not resume it.
    if matches!(app.ui.task_bar_track.context, TaskBarContext::Cutout { .. }) && cutout_layer(app).is_none() {
        app.ui.task_bar_track.context = TaskBarContext::None;
    }
    // Shift+Tab hides the dock in this pass: the stored shell state lags a pass behind (#20092).
    let hidden = crate::view_cmds::chrome_hiding_in(app, ui);
    let Some(t) = target(app).filter(|_| !hidden) else { return false };
    let Some(st) = app.session.active() else { return false };
    let b = st.doc.bounds();
    let (x0, y0, x1, y1) = (f64::from(b.x0), f64::from(b.y0), f64::from(b.x1), f64::from(b.y1));
    let corners = [Point::new(x0, y0), Point::new(x1, y0), Point::new(x1, y1), Point::new(x0, y1)];
    // Another layer or document is a new context: an unpinned bar goes back to automatic placement.
    app.ui.enter_task_bar_context(TaskBarContext::Cutout { doc: t.doc, layer: t.layer.0 });
    let ctx = ui.ctx().clone();
    let mut place = app.ui.panels.task_bar;
    let more: Vec<Label> = MORE.iter().map(|row| Label::from(more_label(&t, *row).to_owned())).collect();
    let shown = TaskBar::new(tl!("Contextual Task Bar"), &corners, Bind::bound(&mut place)).leading_more_actions(more).show(ui, area, |ui, cx| {
        let mut changes = Vec::new();
        let fill = tl!("Fill background with color");
        if IconButton::new(IconId::new("paint_bucket")).label(fill).tooltip(fill).show(ui).clicked() {
            changes.push(Change::FillBehind);
        }
        let paint = [(tl!("Subtract from mask"), "minus", "#000000", "#ffffff"), (tl!("Add to mask"), "plus", "#ffffff", "#000000")];
        for (name, icon, foreground, background) in paint {
            if IconButton::new(IconId::new(icon)).label(name).tooltip(name).show(ui).clicked() {
                changes.push(Change::Paint { foreground, background });
            }
        }
        settings(ui, &t, &mut changes);
        cx.more_menu(ui);
        changes
    });
    app.ui.panels.task_bar = place;
    if shown.output.hide {
        app.ui.panels.context_task_bar = false;
        return true;
    }
    let r = shown.output.rect;
    app.ui.task_bar_shown = Some([r.min.x, r.min.y, r.max.x, r.max.y]);
    let mut changes = shown.inner.unwrap_or_default();
    changes.extend(shown.output.leading_action_index.map(Change::More));
    apply(app, &ctx, &t, changes);
    true
}

/// The Settings button and its popover: Density and Feather, the Overlay choices, then Select and Mask….
fn settings(ui: &mut egui::Ui, t: &Target, changes: &mut Vec<Change>) {
    let name = tl!("Settings");
    // Whether the popover is open, kept for the layer it opened on.
    let open_id = egui::Id::unique(("cutout-task-bar-settings", t.doc, t.layer.0));
    let mut open = ui.ctx().data(|d| d.get_temp::<bool>(open_id)).unwrap_or(false);
    let button = IconButton::new(IconId::new("settings")).label(name).tooltip(name).popup(PopupKind::Dialog).expanded(open).show(ui).response;
    if clicked(&button) {
        open = !open;
    }
    let _ = Popover::new(name, Bind::bound(&mut open)).opened_by(&button).show(ui, |ui, _| {
        let fields = mask_task_bar::density_feather(ui, "cutout-task-bar", t.doc, t.layer, t.density, t.feather);
        changes.extend(fields.into_iter().map(Change::Property));
        Divider::horizontal().show(ui);
        let current = mask_task_bar::view_mode(t.view);
        let choices = [("overlay", tl!("Show overlay")), ("gray", tl!("Black and white")), ("off", tl!("On layers"))];
        let group = RadioGroup::new(tl!("Overlay").to_owned(), Bind::given(current.to_owned())).show(ui, |ui, _| {
            for (mode, label) in choices {
                Radio::new(mode.to_owned()).label(label.to_owned()).show(ui);
            }
        });
        if let Some((mode, _)) = group.output.value().and_then(|picked| choices.into_iter().find(|(mode, _)| *mode == picked.as_str()))
            && mode != current
        {
            changes.push(Change::View(mode));
        }
        Divider::horizontal().show(ui);
        Button::command(CommandRef::new("select.selectAndMask")).label(tl!("Select and Mask…")).show(ui);
    });
    ui.ctx().data_mut(|d| d.insert_temp(open_id, open));
}

/// Runs each change the bar asked for on the target layer, each through its registered command.
fn apply(app: &mut PhotocraftApp, ctx: &egui::Context, t: &Target, changes: Vec<Change>) {
    let layer = t.layer.0;
    for change in changes {
        let result = match change {
            Change::FillBehind => crate::menus::invoke(app, ctx, photocraft_engine::solid_fill_cmds::FILL_BEHIND, json!({})),
            Change::Paint { foreground, background } => crate::menus::invoke(app, ctx, "tools.select.brush", json!({}))
                .and_then(|_| app.run("tools.setColors", json!({"foreground": foreground, "background": background}))),
            Change::Property(params) => app.run(photocraft_engine::layer_mask_props_cmds::EDIT, params),
            // The View Layer Mask command, no history step.
            Change::View(mode) => crate::menus::invoke(app, ctx, mask_view_cmds::ID, json!({"layer": layer, "mode": mode})),
            Change::More(index) => {
                let (id, params) = match MORE.get(index) {
                    Some(More::Reset) => (photocraft_engine::layer_mask_props_cmds::RESET, json!({"layer": layer, "document": t.doc})),
                    // Invert names its target, so it inverts the mask and never the layer's pixels (#1137).
                    Some(More::Invert) => ("image.adjustments.invert", json!({"target": "mask"})),
                    Some(More::Load) => ("select.loadSelection", json!({"channel": "mask", "layer": layer})),
                    Some(More::Enabled) => ("layer.layerMask.enabled", json!({"layer": layer, "enabled": !t.enabled})),
                    Some(More::Properties) => ("window.panel.properties", json!({"show": true})),
                    None => continue,
                };
                crate::menus::invoke(app, ctx, id, params)
            }
        };
        if let Err(e) = result {
            crate::notices::error(app, e);
        }
    }
}

#[cfg(test)]
#[path = "../task_bar_after_remove_background_tests.rs"]
mod task_bar_after_remove_background_tests;
