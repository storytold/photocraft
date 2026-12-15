//! A targeted layer mask's contextual task bar (#16753), in the framework's shared `TaskBar`, centred under the
//! canvas like the image bar whose place it takes. Left to right:
//!
//! 1. the grip (the bar's);
//! 2. `Subtract from mask` and `Add to mask`: the Brush tool with black on white or white on black as the colour pair,
//!    no history step;
//! 3. Mask properties: a popover with Density and Feather (`layer.layerMask.edit`, one step per gesture) and
//!    Select and Mask…;
//! 4. Disable mask: a toggle running `layer.layerMask.enabled`;
//! 5. Mask view: On Layers, Black and White (`view.layerMask`) and Overlay (`layer.toggleMaskOverlay`), no history
//!    step;
//! 6. the ⋯ menu: the bar's Hide bar, Pin bar position and Reset bar position, then Reset layer mask, Invert Mask,
//!    Load as selection and More Properties.
//!
//! Shown while exactly one shown pixel or adjustment layer is selected and its layer mask (not a vector or filter
//! mask) is targeted, nothing is selected, Window › Contextual Task Bar is ticked, and no Crop tool, transform, canvas
//! gesture, type edit, dialog or other tool bar is running. The reference's Enhance edge is left out: no AI
//! refinement is available to it.

use craft::behavior::IconId;
use craft::behavior::kurbo::Point;
use craft::keymap::CommandRef;
use craft::ui::buttons::{Button, IconButton, ToggleButton};
use craft::ui::canvas_controls::TaskBar;
use craft::ui::contract::{Bind, Entry, LabelScheme, PopupKind, Props as _, Show as _, ShowContainer as _, Trigger, clicked};
use craft::ui::display::Divider;
use craft::ui::form::{FieldGroup, SliderField};
use craft::ui::menu::{Menu, PanelRow};
use craft::ui::popover::Popover;
use craft::ui::primitives::IconSpec;
use craft::ui::runtime::env::{Label, UnitKind};
use craft::ui::value_drag::SliderScale;
use photocraft_doc::{LayerContent, LayerId};
use photocraft_engine::mask_view_cmds::{self, MaskViewMode};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::state::{TaskBarContext, Tool};

/// How the mask shows: the Mask view menu's entries.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum View {
    /// The composite, the mask applied (no mask view).
    OnLayers,
    /// The mask alone, in grey.
    BlackAndWhite,
    /// The composite with the mask as a red overlay.
    Overlay,
}

/// The layer whose targeted mask the bar is for.
struct Target {
    doc: u64,
    layer: LayerId,
    enabled: bool,
    density: f32,
    feather: f32,
    view: View,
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
    if !app.layer_mask_targeted() || app.vector_mask_targeted() || app.filter_mask_targeted() {
        return None;
    }
    let st = app.session.active()?;
    // With a selection the reference shows the selection's bar, not this one.
    if st.doc.selection.is_some() {
        return None;
    }
    let [id] = st.selected_layers() else { return None };
    if st.active_layer != Some(*id) {
        return None;
    }
    let layer = st.doc.layer(*id)?;
    // Hidden by itself or by a group around it: the layer is not on the canvas.
    if !st.doc.shown_at(&st.doc.path_of(*id)?) {
        return None;
    }
    // Only pixel and adjustment layers were measured in the reference; other layers keep their bars.
    if !matches!(layer.content, LayerContent::Raster(_) | LayerContent::Adjustment(_)) {
        return None;
    }
    let mask = layer.mask.as_ref()?;
    let view = view_of(st)?;
    Some(Target { doc: st.doc.id.0, layer: *id, enabled: mask.enabled, density: mask.density, feather: mask.feather, view })
}

/// How the layer mask shows now; `None` while a filter mask is shown instead.
pub(crate) fn view_of(st: &photocraft_engine::DocState) -> Option<View> {
    Some(match mask_view_cmds::current(st) {
        Some(v) if v.filter => return None,
        Some(v) if v.mode == MaskViewMode::Gray => View::BlackAndWhite,
        Some(_) => View::Overlay,
        None => View::OnLayers,
    })
}

/// Whether the bar can show now.
pub fn eligible(app: &PhotocraftApp) -> bool {
    target(app).is_some()
}

/// One change the bar's members asked for in a run of its body.
enum Change {
    /// The Brush tool, with this foreground and background.
    Paint {
        foreground: &'static str,
        background: &'static str,
    },
    /// `layer.layerMask.edit` params: one landed Density or Feather value.
    Property(Value),
    /// Enable (`true`) or disable the mask.
    Enabled(bool),
    View(View),
}

/// Shows the bar under the canvas, inside `area` (the canvas body's rect); whether it showed.
pub fn show(app: &mut PhotocraftApp, ui: &mut egui::Ui, area: egui::Rect) -> bool {
    let Some(t) = target(app) else { return false };
    let Some(st) = app.session.active() else { return false };
    let b = st.doc.bounds();
    let (x0, y0, x1, y1) = (f64::from(b.x0), f64::from(b.y0), f64::from(b.x1), f64::from(b.y1));
    let corners = [Point::new(x0, y0), Point::new(x1, y0), Point::new(x1, y1), Point::new(x0, y1)];
    // Another layer or document is a new context: an unpinned bar goes back to automatic placement.
    app.ui.enter_task_bar_context(TaskBarContext::Mask { doc: t.doc, layer: t.layer.0 });
    let ctx = ui.ctx().clone();
    let mut place = app.ui.panels.task_bar;
    let shown = TaskBar::new(tl!("Contextual Task Bar"), &corners, Bind::bound(&mut place)).more_rows(more_rows(&t)).show(ui, area, |ui, cx| {
        let mut changes = Vec::new();
        let paint = [(tl!("Subtract from mask"), "minus", "#000000", "#ffffff"), (tl!("Add to mask"), "plus", "#ffffff", "#000000")];
        for (name, icon, foreground, background) in paint {
            if Button::new(name).icon(IconSpec::svg(IconId::new(icon))).show(ui).clicked() {
                changes.push(Change::Paint { foreground, background });
            }
        }
        properties(ui, &t, &mut changes);
        // Pressed while the mask is disabled; a click runs the other way.
        let toggle = ToggleButton::new(tl!("Disable mask"), Bind::given(!t.enabled)).icon(IconSpec::svg(IconId::new("layer_mask"))).icon_only().show(ui);
        if let Some(off) = toggle.edit.events.committed().copied() {
            changes.push(Change::Enabled(!off));
        }
        let button = IconButton::new(IconId::new("eye")).label(tl!("Mask view")).tooltip(tl!("Mask view")).popup(PopupKind::Menu).show(ui);
        let entries = [
            Entry::new(View::OnLayers, tl!("On Layers")).checked(t.view == View::OnLayers),
            Entry::new(View::BlackAndWhite, tl!("Black and White")).checked(t.view == View::BlackAndWhite),
            Entry::new(View::Overlay, tl!("Overlay")).checked(t.view == View::Overlay),
        ];
        if let Some(view) = Menu::new(tl!("Mask view")).opened_by(&button, Trigger::Click).pick(ui, &entries).picked {
            changes.push(Change::View(view));
        }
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
    apply(app, &ctx, &t, shown.inner.unwrap_or_default());
    true
}

/// The ⋯ menu's rows after the bar's own: Reset layer mask, Invert Mask, Load as selection and More Properties.
fn more_rows(t: &Target) -> Vec<PanelRow> {
    let layer = t.layer.0;
    let row = |label: &str, id: &str, params: Value| PanelRow::Labelled(Label::from(label.to_owned()), CommandRef::with_params(id, params));
    vec![
        row(tl!("Reset layer mask"), photocraft_engine::layer_mask_props_cmds::RESET, json!({"layer": layer, "document": t.doc})),
        // Invert names its target, so it inverts the mask and never the layer's pixels (#1137).
        row(tl!("Invert Mask"), "image.adjustments.invert", json!({"target": "mask"})),
        row(tl!("Load as selection"), "select.loadSelection", json!({"channel": "mask", "layer": layer})),
        row(tl!("More Properties"), "window.panel.properties", json!({"show": true})),
    ]
}

/// The Mask properties button and its popover: Density and Feather, then Select and Mask….
fn properties(ui: &mut egui::Ui, t: &Target, changes: &mut Vec<Change>) {
    let name = tl!("Mask properties");
    // Whether the popover is open, kept for the layer it opened on.
    let open_id = egui::Id::unique(("mask-task-bar-properties", t.doc, t.layer.0));
    let mut open = ui.ctx().data(|d| d.get_temp::<bool>(open_id)).unwrap_or(false);
    let button = IconButton::new(IconId::new("adjustments")).label(name).tooltip(name).popup(PopupKind::Dialog).expanded(open).show(ui).response;
    if clicked(&button) {
        open = !open;
    }
    let _ = Popover::new(name, Bind::bound(&mut open)).opened_by(&button).show(ui, |ui, _| {
        changes.extend(density_feather(ui, name, "mask-task-bar", t.doc, t.layer, t.density, t.feather).into_iter().map(Change::Property));
        Divider::horizontal().show(ui);
        Button::command(CommandRef::new("select.selectAndMask")).show(ui);
    });
    ui.ctx().data_mut(|d| d.insert_temp(open_id, open));
}

/// The mask's Density (%) and Feather (px) sliders in a group named `name`, keyed by `salt`: the
/// `layer.layerMask.edit` params of each value landed in this pass.
pub(crate) fn density_feather(ui: &mut egui::Ui, name: &'static str, salt: &'static str, doc: u64, layer: LayerId, density: f32, feather: f32) -> Vec<Value> {
    let mut changes = Vec::new();
    FieldGroup::new(name).labels(LabelScheme::Inspector).show(ui, |ui, _| {
        // Feather's track is curved as in the Properties panel, so a few px can be dragged to (#6545).
        let rows = [
            ("density", tl!("Density"), f64::from(density) * 100.0, 100.0, 100.0, UnitKind::Percent, SliderScale::Linear),
            ("feather", tl!("Feather"), f64::from(feather), 1000.0, 0.0, UnitKind::Pixels, SliderScale::Power(3.0)),
        ];
        for (field, label, value, max, reset, unit, scale) in rows {
            // A typed value past the range is clamped into it, as the reference does.
            let out =
                SliderField::new(label, Bind::given(value).reset(reset), 0.0..=max).scale(scale).unit_kind(unit).id_salt((salt, doc, layer.0, field)).show(ui);
            for event in &out.edit.events {
                // A cancel lands on the value from before the drag, written into the same undo step.
                let Some(value) = event.landed().copied().filter(|v| v.is_finite()) else { continue };
                let mut params = json!({"layer": layer.0, "document": doc});
                // One step per gesture: its id keys the coalescing, so two drags are two steps.
                if let Some(gesture) = event.id() {
                    params["coalesce"] = json!(format!("{salt}:{doc}:{}:{field}:{}", layer.0, gesture.0));
                }
                params[field] = json!(value.clamp(0.0, max));
                changes.push(params);
            }
        }
    });
    changes
}

/// Runs each change the bar asked for on the target layer.
fn apply(app: &mut PhotocraftApp, ctx: &egui::Context, t: &Target, changes: Vec<Change>) {
    for change in changes {
        let result = match change {
            Change::Paint { foreground, background } => crate::menus::invoke(app, ctx, "tools.select.brush", json!({}))
                .and_then(|_| app.run("tools.setColors", json!({"foreground": foreground, "background": background}))),
            Change::Property(params) => app.run(photocraft_engine::layer_mask_props_cmds::EDIT, params),
            Change::Enabled(enabled) => app.run("layer.layerMask.enabled", json!({"layer": t.layer.0, "enabled": enabled})),
            Change::View(view) => set_view(app, t.layer, t.view, view),
        };
        if let Err(e) = result {
            crate::notices::error(app, e);
        }
    }
}

/// Shows `layer`'s mask as `view` picked, from `current`: the existing View Layer Mask and overlay commands, no
/// history step.
pub(crate) fn set_view(app: &mut PhotocraftApp, layer: LayerId, current: View, view: View) -> Result<Value, String> {
    let layer = layer.0;
    match view {
        View::OnLayers => app.run(mask_view_cmds::ID, json!({"layer": layer, "mode": "off"})),
        View::BlackAndWhite => app.run(mask_view_cmds::ID, json!({"layer": layer, "mode": "gray"})),
        View::Overlay if current == View::Overlay => Ok(Value::Null),
        View::Overlay => {
            // The overlay key's cycle goes from the black and white view back to the composite first.
            if current == View::BlackAndWhite {
                app.run(mask_view_cmds::ID, json!({"layer": layer, "mode": "off"}))?;
            }
            app.run(mask_view_cmds::OVERLAY_ID, json!({"layer": layer}))
        }
    }
}
