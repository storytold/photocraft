//! The layer mask's contextual task bar (#16753), in the framework's shared `TaskBar`, centred under the canvas as the
//! image bar is. Left to right, as in the reference application:
//!
//! 1. the grip (the bar's);
//! 2. `Subtract from mask` and `Add to mask`: the Brush tool with black over white, or white over black, as the
//!    colour pair; no history step;
//! 3. Mask properties: a popover with Density (0–100 %) and Feather (0–1000 px) through `layer.layerMask.edit`, one
//!    step per gesture, then `Select and Mask…`;
//! 4. Disable mask (a crossed-out mask) / Enable mask (a plain one) through `layer.layerMask.enabled`;
//! 5. Mask view: a menu of On Layers, Black and White and Overlay through `view.layerMask`, no history step;
//! 6. the ••• menu: Reset layer mask, Invert Mask, Load as selection and More Properties, then a rule and the
//!    bar's own Hide bar, Reset bar position and Pin bar position (#23457).
//!
//! Shown while Window › Contextual Task Bar is ticked, exactly one pixel, adjustment or pattern fill layer, artboard
//! (#28375) or group (#28518) is selected and the Layers panel targets its pixel mask (not a vector or filter mask,
//! an alpha channel or Quick Mask), nothing is selected, and no Crop tool, transform, canvas gesture, type edit,
//! dialog or other tool's bar is up. A video layer keeps the image bar with its mask targeted (#19743). Enhance edge
//! is left out until the shared AI layer offers it. Frames, smart objects and the other fill kinds with a targeted
//! mask were not measured in the reference, so they keep the bar they had.

use craft::behavior::IconId;
use craft::behavior::kurbo::Point;
use craft::keymap::CommandRef;
use craft::ui::buttons::{Button, IconButton};
use craft::ui::canvas_controls::TaskBar;
use craft::ui::contract::{Bind, Entry, PopupKind, Props as _, Show as _, ShowContainer as _, Trigger, clicked};
use craft::ui::display::Divider;
use craft::ui::form::SliderField;
use craft::ui::menu::Menu;
use craft::ui::popover::Popover;
use craft::ui::primitives::IconSpec;
use craft::ui::runtime::env::{Label, UnitKind};
use craft::ui::value_drag::SliderScale;
use photocraft_doc::{Fill, LayerContent, LayerId};
use photocraft_engine::mask_view_cmds::MaskViewMode;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::state::{TaskBarContext, Tool};

/// The pixel mask's edit command, which the Properties panel's Density and Feather run too.
const EDIT: &str = "layer.layerMask.edit";

/// The layer whose mask the bar is for, and what the bar shows of that mask.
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
        // The Crop tool, a transform, the Adjustment Brush and a selected frame have bars of their own.
        || crate::crop_task_bar::eligible(app)
        || crate::transform_task_bar::eligible(app)
        || crate::tools::adjustment_brush::task_bar_eligible(app)
        || crate::frame_tool::task_bar::wanted(app).is_some()
    {
        return None;
    }
    // The Layers panel targets the pixel mask, and no alpha channel, Quick Mask or filter mask takes over.
    if !app.ui.mask_target || app.ui.vector_mask_target || app.filter_mask_targeted() || !app.layer_mask_targeted() {
        return None;
    }
    let st = app.session.active()?;
    // A selection has its own bar.
    if st.doc.selection.is_some() {
        return None;
    }
    let [id] = st.selected_layers() else { return None };
    if st.active_layer != Some(*id) {
        return None;
    }
    let layer = st.doc.layer(*id)?;
    // Only these kinds were measured in the reference. A video layer keeps the image bar, mask targeted or not (#19743).
    let measured = match &layer.content {
        LayerContent::Raster(_) | LayerContent::Adjustment(_) | LayerContent::Fill(Fill::Pattern { .. }) => true,
        // Artboards and plain groups; a frame is a group too.
        LayerContent::Group(_) => layer.frame.is_none(),
        _ => false,
    };
    if !measured || layer.video.is_some() {
        return None;
    }
    let mask = layer.mask.as_ref()?;
    let view = view_of(st, *id);
    Some(Target { doc: st.doc.id.0, layer: *id, enabled: mask.enabled, density: mask.density, feather: mask.feather, view })
}

/// How `layer`'s pixel mask is shown now: `None` on the layers (no mask view, or another mask's).
pub(crate) fn view_of(st: &photocraft_engine::DocState, layer: LayerId) -> Option<MaskViewMode> {
    photocraft_engine::mask_view_cmds::current(st).filter(|v| !v.filter && v.layer == layer).map(|v| v.mode)
}

/// Whether the bar can show now; `ui.inspect` asks so a bar hidden before the next draw is not reported.
pub fn eligible(app: &PhotocraftApp) -> bool {
    target(app).is_some()
}

/// The mask view menu's value for `view`: `view.layerMask`'s mode.
pub(crate) fn view_mode(view: Option<MaskViewMode>) -> &'static str {
    match view {
        None => "off",
        Some(MaskViewMode::Gray) => "gray",
        Some(MaskViewMode::Overlay) => "overlay",
    }
}

/// What one run of the bar's body asked for.
#[derive(Default)]
struct Run {
    /// `Some(true)` for Subtract from mask, `Some(false)` for Add to mask.
    paint: Option<bool>,
    /// `layer.layerMask.edit` params, one per landed Density or Feather value.
    edits: Vec<Value>,
    /// Disable mask / Enable mask was clicked.
    toggle: bool,
    /// The mask view picked: `view.layerMask`'s mode.
    view: Option<&'static str>,
}

/// The id the Mask properties popover's open state is kept under: the document and layer whose mask it is open for.
fn properties_open_id() -> egui::Id {
    egui::Id::unique("mask-task-bar-properties-open")
}

/// Shows the bar under the canvas inside `area` (the canvas body's rect) while a layer mask is targeted; whether it
/// showed.
pub fn show(app: &mut PhotocraftApp, ui: &mut egui::Ui, area: egui::Rect) -> bool {
    // Shift+Tab hides the dock in this pass: the stored shell state lags a pass behind (#20092).
    let hidden = crate::view_cmds::chrome_hiding_in(app, ui);
    let Some(t) = target(app).filter(|_| !hidden) else {
        // A popover open when the bar went stays closed when it comes back.
        ui.ctx().data_mut(|data| data.remove::<(u64, u64)>(properties_open_id()));
        return false;
    };
    let Some(b) = app.session.active().map(|st| st.doc.bounds()) else { return false };
    // Centred under the canvas's bottom edge, as the image bar.
    let (x0, y0, x1, y1) = (f64::from(b.x0), f64::from(b.y0), f64::from(b.x1), f64::from(b.y1));
    let corners = [Point::new(x0, y0), Point::new(x1, y0), Point::new(x1, y1), Point::new(x0, y1)];
    // Another layer or document is a new context: an unpinned bar goes back to automatic placement.
    app.ui.enter_task_bar_context(TaskBarContext::Mask { doc: t.doc, layer: t.layer.0 });
    let ctx = ui.ctx().clone();
    let layer = t.layer.0;
    let more = more_rows(layer);
    let labels: Vec<Label> = more.iter().map(|(label, ..)| Label::from((*label).to_owned())).collect();
    // Open only for the mask it was opened on: another layer or document starts closed.
    let mut props_open = ctx.data(|data| data.get_temp::<(u64, u64)>(properties_open_id())) == Some((t.doc, layer));
    let mut place = app.ui.panels.task_bar;
    let shown = TaskBar::new(tl!("Contextual Task Bar"), &corners, Bind::bound(&mut place)).leading_more_actions(labels).show(ui, area, |ui, cx| {
        let mut run = Run::default();
        if Button::new(tl!("Subtract from mask")).icon(IconSpec::svg(IconId::new("minus"))).show(ui).clicked() {
            run.paint = Some(true);
        }
        if Button::new(tl!("Add to mask")).icon(IconSpec::svg(IconId::new("plus"))).show(ui).clicked() {
            run.paint = Some(false);
        }
        mask_properties(ui, &t, &mut props_open, &mut run);
        let (icon, toggle) = toggle_look(t.enabled);
        if IconButton::new(icon).label(toggle).tooltip(toggle).show(ui).clicked() {
            run.toggle = true;
        }
        let current = view_mode(t.view);
        let view_button = IconButton::new(IconId::new("eye")).label(tl!("Mask view")).tooltip(tl!("Mask view")).popup(PopupKind::Menu).show(ui).response;
        let entries = [
            Entry::new("off", tl!("On Layers").to_string()).checked(current == "off"),
            Entry::new("gray", tl!("Black and White").to_string()).checked(current == "gray"),
            Entry::new("overlay", tl!("Overlay").to_string()).checked(current == "overlay"),
        ];
        if let Some(picked) = Menu::new(tl!("Mask view").to_string()).opened_by(&view_button, Trigger::Click).pick(ui, &entries).picked
            && picked != current
        {
            run.view = Some(picked);
        }
        cx.more_menu(ui);
        run
    });
    app.ui.panels.task_bar = place;
    ctx.data_mut(|data| {
        if props_open {
            data.insert_temp(properties_open_id(), (t.doc, layer));
        } else {
            data.remove::<(u64, u64)>(properties_open_id());
        }
    });
    if shown.output.hide {
        app.ui.panels.context_task_bar = false;
        return true;
    }
    let r = shown.output.rect;
    app.ui.task_bar_shown = Some([r.min.x, r.min.y, r.max.x, r.max.y]);
    if let Some(run) = shown.inner {
        apply(app, &ctx, &t, run);
    }
    if let Some((_, id, params)) = shown.output.leading_action_index.and_then(|index| more.into_iter().nth(index)) {
        let result = crate::menus::invoke(app, &ctx, id, params).map(|_| ());
        report(app, result);
    }
    true
}

/// The mask switch's icon and name, both for what a click does: a crossed-out mask while the mask is on, a plain one
/// while it is off, as in the reference application (#29092).
fn toggle_look(enabled: bool) -> (IconId, &'static str) {
    if enabled { (IconId::new("layer-mask-slash"), tl!("Disable mask")) } else { (IconId::new("layer_mask"), tl!("Enable mask")) }
}

/// The ••• menu's rows above the bar's own, in the reference's order: each one's label, command and params.
fn more_rows(layer: u64) -> [(&'static str, &'static str, Value); 4] {
    [
        (tl!("Reset layer mask"), photocraft_engine::layer_mask_props_cmds::RESET, json!({"layer": layer})),
        // Invert names its target, so it inverts the mask and never the layer's pixels.
        (tl!("Invert Mask"), "image.adjustments.invert", json!({"target": "mask"})),
        (tl!("Load as selection"), "select.loadSelection", json!({"channel": "mask", "layer": layer})),
        // Shown, never toggled off.
        (tl!("More Properties"), "window.panel.properties", json!({"show": true})),
    ]
}

/// The Mask properties button and its popover: Density and Feather, a rule, then Select and Mask….
fn mask_properties(ui: &mut egui::Ui, t: &Target, open: &mut bool, run: &mut Run) {
    let button = IconButton::new(IconId::new("adjustments"))
        .label(tl!("Mask properties"))
        .tooltip(tl!("Mask properties"))
        .popup(PopupKind::Dialog)
        .expanded(*open)
        .show(ui)
        .response;
    if clicked(&button) {
        *open = !*open;
    }
    let _ = Popover::new(tl!("Mask properties"), Bind::bound(open)).opened_by(&button).show(ui, |ui, _| {
        run.edits.extend(density_feather(ui, "mask-task-bar", t.doc, t.layer, t.density, t.feather));
        Divider::horizontal().show(ui);
        Button::command(CommandRef::new("select.selectAndMask")).label(tl!("Select and Mask…")).show(ui);
    });
}

/// The mask's Density (%) and Feather (px) sliders, keyed by `salt` (the bar's name): the `layer.layerMask.edit`
/// params of each value landed in this pass. The Remove Background bar's Settings show them too (#19674).
pub(crate) fn density_feather(ui: &mut egui::Ui, salt: &'static str, doc: u64, layer: LayerId, density: f32, feather: f32) -> Vec<Value> {
    let layer = layer.0;
    let mut edits = Vec::new();
    // Feather's track is curved like the Properties panel's, so a few pixels can be dragged to (#6545).
    let rows = [
        ("density", tl!("Density"), f64::from(density) * 100.0, 100.0, 100.0, UnitKind::Percent, SliderScale::Linear),
        ("feather", tl!("Feather"), f64::from(feather), 1000.0, 0.0, UnitKind::Pixels, SliderScale::Power(3.0)),
    ];
    for (field, label, value, max, reset, unit, scale) in rows {
        // A value typed for one mask and not yet committed is dropped when the bar moves to another.
        let out = SliderField::new(label, Bind::given(value).reset(reset), 0.0..=max).scale(scale).unit_kind(unit).edit_target((salt, doc, layer)).show(ui);
        for event in &out.events {
            // A cancel lands on the value from before the drag, written into the same undo step.
            let Some(value) = event.landed() else { continue };
            let mut params = json!({"layer": layer, "document": doc});
            if let Some(gesture) = event.id() {
                params["coalesce"] = json!(format!("{salt}:{doc}:{layer}:{field}:{}", gesture.0));
            }
            // A typed value past the range lands at its end (Feather 5000 is 1000 px), as in the reference.
            params[field] = json!(value.clamp(0.0, max));
            edits.push(params);
        }
    }
    edits
}

/// Runs what the bar asked for on the target mask.
fn apply(app: &mut PhotocraftApp, ctx: &egui::Context, t: &Target, run: Run) {
    if let Some(subtract) = run.paint {
        // The reference selects the Brush and sets the colour pair, with no history step.
        crate::tool_memory::select(app, Tool::Brush);
        let (foreground, background) = if subtract { ("#000000", "#ffffff") } else { ("#ffffff", "#000000") };
        let result = app.run("tools.setColors", json!({"foreground": foreground, "background": background})).map(|_| ());
        report(app, result);
    }
    for params in run.edits {
        let result = app.run(EDIT, params).map(|_| ());
        report(app, result);
    }
    if run.toggle {
        let result = app.run("layer.layerMask.enabled", json!({"layer": t.layer.0, "enabled": !t.enabled})).map(|_| ());
        report(app, result);
    }
    if let Some(mode) = run.view {
        let result = crate::menus::invoke(app, ctx, photocraft_engine::mask_view_cmds::ID, json!({"layer": t.layer.0, "mode": mode})).map(|_| ());
        report(app, result);
    }
}

fn report(app: &mut PhotocraftApp, result: Result<(), String>) {
    if let Err(e) = result {
        app.ui.status = e;
        app.ui.status_error = true;
    }
}

#[cfg(test)]
#[path = "../task_bar_layer_mask_tests.rs"]
mod task_bar_layer_mask_tests;

#[cfg(test)]
#[path = "mask_task_bar_fill_artboard_tests.rs"]
mod mask_task_bar_fill_artboard_tests;
