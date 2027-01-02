//! A gradient fill layer's contextual task bar, in the framework's shared `TaskBar`, centred under the on-canvas
//! gradient control. Left to right:
//!
//! 1. the grip (the bar's);
//! 2. the gradient's swatch (reversed when Reverse is on) and the arrow that opens the gradient preset picker under
//!    it; a click on a preset applies its stops to the layer (`gradient.fill.set`), and `+` asks for a name and makes a
//!    new preset of the layer's gradient (`gradient.presets.new`);
//! 3. the gradient style (Linear, Radial, Angle, Reflected, Diamond), through `gradient.fill.set`;
//! 4. the stop circle (#19546), while a stop of the kind the toggle edits is selected on the canvas or in Properties:
//!    a colour stop's colour, whose click opens the Color Picker on it (`gradient.fill.stop {action: "color"}`, one
//!    step named Change color stop color), or an opacity stop's opacity as grey (black for 100 %), whose click opens a
//!    vertical slider in 1/255 steps (`gradient.fill.stop {kind: "opacity", action: "opacity"}`, one step per drag
//!    named Change opacity stop opacity);
//! 5. Reverse, through `gradient.fill.set`; it looks the same on and off, as in the reference, and reports its state
//!    to assistive technology;
//! 6. the colour/opacity stop toggle (#19546): on, the circle and the canvas's gradient line edit the opacity stops
//!    (`UiState::gradient_opacity_stops`, kept across tools and layers; no history step). The selected stop goes to
//!    the other kind's stop at the same location, or none;
//! 7. Properties (`window.panel.properties`, shown);
//! 8. the ⋯ menu (the bar's: Hide bar, Reset bar position, Pin bar position).
//!
//! Shown while the active layer is a gradient fill layer that is on the canvas (shown through its groups), not Lock
//! All, with its content targeted (not its mask, a channel or the Quick Mask), whatever the tool, while Window ›
//! Contextual Task Bar is ticked and no Crop tool, transform, canvas gesture or dialog is running. The bar hangs under
//! the bounds of the gradient line the Gradient tool's overlay draws, kept inside the canvas view; while the line is
//! not on the canvas (another tool) it keeps the place of the line last shown.

use craft::behavior::kurbo::Point;
use craft::behavior::{Axis, EditEvent, IconId};
use craft::color_ui::ui::gradient::{GradientStops, StopRef};
use craft::color_ui::ui::{Paint, PaintChip, PaintChipSize};
use craft::draw::ui::gradient::{GradientFillWords, GradientStyle, GradientSwatch};
use craft::theme::Srgba;
use craft::ui::buttons::{ActiveLook, IconButton};
use craft::ui::canvas::canvas_space;
use craft::ui::canvas_controls::{TaskBar, TaskBarHang};
use craft::ui::contract::{Bind, Entry, LabelKind, PopupKind, Props as _, Show as _, ShowContainer as _, SideLabel};
use craft::ui::form::Field;
use craft::ui::pickers::Select;
use craft::ui::popover::Popover;
use craft::ui::runtime::env::{Env, Label, with_env};
use craft::ui::value_drag::Slider;
use egui::{Pos2, Rect, vec2};
use photocraft_doc::{Fill, GradientStyle as DocStyle, LayerContent, LayerId};
use photocraft_engine::gradient_fill_cmds as cmds;
use photocraft_engine::presets::PresetsExt as _;
use serde_json::json;

use crate::PhotocraftApp;
use crate::gradient_ui::live_overlay::{current_selection, keep_selection, opacity_grey, peek_selection};
use crate::gradient_ui::stops;
use crate::panels::preset_browser::{FillPicker, GradientPickerFor, gradient_picker_at};
use crate::state::{TaskBarContext, Tool};

/// Where the bar showed, for the layer it showed for.
#[derive(Clone, Copy)]
struct ShownRect {
    layer: u64,
    rect: [f32; 4],
}

fn shown_id() -> egui::Id {
    egui::Id::unique("gradient-fill-task-bar-rect")
}

/// The gradient line the bar hangs under, as the overlay last drew it for `layer`.
#[derive(Clone, Copy, PartialEq)]
struct KeptLine {
    layer: u64,
    line: Line,
}

fn line_id() -> egui::Id {
    egui::Id::unique("gradient-fill-task-bar-line")
}

/// A gradient fill's on-canvas control: its style and its start and end handles in document pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Line {
    style: DocStyle,
    start: [f32; 2],
    end: [f32; 2],
}

/// The preset picker's open state between passes, kept in egui's memory: it is the bar's popup, not a setting.
#[derive(Clone, Copy, Default)]
struct PresetPopup {
    /// The picker is open.
    open: bool,
    /// The start time of the press on the swatch or the arrow that closed the open picker: the click it ends in must
    /// not open it again.
    closed_by_press: Option<f64>,
}

fn popup_id() -> egui::Id {
    egui::Id::unique("gradient-fill-task-bar-presets")
}

/// The gradient fill layer the bar is for.
struct Target {
    doc: u64,
    layer: LayerId,
    fill: Fill,
    /// Its on-canvas control as the document holds it.
    line: Option<Line>,
}

fn target(app: &PhotocraftApp) -> Option<Target> {
    if !app.ui.panels.context_task_bar
        || app.ui.tool == Tool::Crop
        || app.ui.transform.is_some()
        || app.transform_preview.is_some()
        || app.dialog_open()
        || crate::canvas::tools::in_gesture(app)
        // Tab in Standard Screen Mode takes the task bar down with the chrome (#16841).
        || crate::view_cmds::chrome_hiding(app)
        // The Adjustment Brush shows its own bar for the document.
        || crate::tools::adjustment_brush::task_bar_eligible(app)
    {
        return None;
    }
    let st = app.session.active()?;
    let id = st.active_layer?;
    let layer = st.doc.layer(id)?;
    let LayerContent::Fill(fill @ Fill::Gradient { .. }) = &layer.content else { return None };
    // Hidden by itself or by a group around it: the gradient is not on the canvas.
    if !st.doc.shown_at(&st.doc.path_of(id)?) || st.doc.effective_locks(id).all {
        return None;
    }
    // The layer's content, not its mask (which has a bar of its own), a channel or the Quick Mask.
    if crate::canvas::paint_target(app).as_str() != Some("pixels") || app.ui.vector_mask_target {
        return None;
    }
    let frame = photocraft_compose::fill_frame(layer, st.doc.bounds());
    let line = photocraft_compose::gradient_fill::fill_handles(fill, frame).and_then(|(start, end)| {
        let Fill::Gradient { style, .. } = fill else { return None };
        [start, end].iter().flatten().all(|v| v.is_finite()).then_some(Line { style: *style, start, end })
    });
    Some(Target { doc: st.doc.id.0, layer: id, fill: fill.clone(), line })
}

/// The bar's rect on screen as last shown, while it can still show for the same layer.
pub(crate) fn shown_rect(app: &PhotocraftApp, ctx: &egui::Context) -> Option<[f32; 4]> {
    let layer = target(app)?.layer.0;
    let shown = ctx.data(|data| data.get_temp::<ShownRect>(shown_id()))?;
    (shown.layer == layer).then_some(shown.rect)
}

/// The screen bounds of what the overlay draws for `line`: the line, and the circle (Radial, Angle), the diamond or
/// the mirrored half (Reflected) its style adds. The overlay draws them in screen space, so they are measured there.
fn screen_bounds(line: &Line, to_screen: impl Fn([f32; 2]) -> Pos2) -> Rect {
    let (start, end) = (to_screen(line.start), to_screen(line.end));
    let d = end - start;
    let points = match line.style {
        DocStyle::Radial | DocStyle::Angle => {
            let r = d.length();
            vec![start - vec2(r, r), start + vec2(r, r)]
        }
        DocStyle::Diamond => {
            let turned = vec2(-d.y, d.x);
            vec![start + d, start + turned, start - d, start - turned]
        }
        DocStyle::Reflected => vec![start - d, end],
        DocStyle::Linear | DocStyle::ShapeBurst => vec![start, end],
    };
    Rect::from_points(&points)
}

/// The bottom edge the bar hangs from for a control whose screen bounds are `bounds`: their bottom, raised where a bar
/// `height` tall hung `gap` below it would leave `area`, so the bar stays below its anchor inside the view instead of
/// flipping above the control.
fn hang_bottom(bounds: Rect, area: Rect, gap: f32, height: f32) -> f32 {
    bounds.max.y.min(area.max.y - gap - height)
}

/// The document points the bar hangs from: the bottom edge of the control's screen bounds, kept so the bar fits below
/// it inside `area`. `None` outside a canvas.
fn anchor(ui: &egui::Ui, line: &Line, area: Rect, height: f32) -> Option<[Point; 2]> {
    let env = Env::of(ui);
    let space = canvas_space(&env.view())?;
    let tokens = env.tokens.tokens();
    let gap = tokens.space.gap.section + tokens.size.handle.ring;
    let view = space.view;
    let bounds = screen_bounds(line, |p| view.to_screen(Point::new(f64::from(p[0]), f64::from(p[1]))));
    if !bounds.is_finite() {
        return None;
    }
    let bottom = hang_bottom(bounds, area, gap, height);
    Some([view.to_doc(Pos2::new(bounds.min.x, bottom)), view.to_doc(Pos2::new(bounds.max.x, bottom))])
}

/// The line the bar hangs under this pass: the document's while the Gradient tool's overlay shows it (kept for later
/// passes), else the one kept for the layer, so the bar stays where it was while the line is off the canvas.
fn hung_line(app: &PhotocraftApp, ctx: &egui::Context, t: &Target) -> Option<Line> {
    let kept = ctx.data(|data| data.get_temp::<KeptLine>(line_id())).filter(|kept| kept.layer == t.layer.0).map(|kept| kept.line);
    if crate::gradient_ui::live_mode(app) || kept.is_none() {
        if let Some(line) = t.line {
            ctx.data_mut(|data| data.insert_temp(line_id(), KeptLine { layer: t.layer.0, line }));
        }
        return t.line.or(kept);
    }
    kept
}

/// The stop circle: the selected stop of the kind the toggle edits.
#[derive(Clone, Copy)]
struct Circle {
    /// The stop, as the shared selection names it.
    stop: StopRef,
    /// What the circle shows: the colour stop's colour, or the opacity stop's grey.
    shown: Srgba,
    /// The opacity stop's opacity, 0..=1; `None` for a colour stop.
    opacity: Option<f32>,
}

/// The circle for the stop `held` selected on `stops`, when it is of the kind the toggle edits (`opacity`).
fn circle(held: Option<StopRef>, stops: &GradientStops, opacity: bool) -> Option<Circle> {
    let stop = held?;
    match (stop, opacity) {
        (StopRef::Color(i), false) => {
            let c = stops.color.get(i)?.color;
            Some(Circle { stop, shown: Srgba::rgb(c.r, c.g, c.b), opacity: None })
        }
        (StopRef::Opacity(i), true) => {
            let o = stops.opacity_stops().get(i)?.opacity;
            Some(Circle { stop, shown: opacity_grey(o), opacity: Some(o) })
        }
        _ => None,
    }
}

/// The selection after the toggle switches to opacity stops (`to_opacity`) or back: the other kind's stop at the
/// selected stop's location, none where there is none. The reference keeps the end stop selected across the switch.
fn toggled_selection(stops: &GradientStops, selection: Option<StopRef>, to_opacity: bool) -> Option<StopRef> {
    let near = |a: f32, b: f32| (a - b).abs() < 1e-4;
    let opacities = stops.opacity_stops();
    match (selection?, to_opacity) {
        (StopRef::Color(i), true) => {
            let at = stops.color.get(i)?.location;
            opacities.iter().position(|s| near(s.location, at)).map(StopRef::Opacity)
        }
        (StopRef::Opacity(i), false) => {
            let at = opacities.get(i)?.location;
            stops.color.iter().position(|s| near(s.location, at)).map(StopRef::Color)
        }
        (StopRef::Color(_), false) | (StopRef::Opacity(_), true) => selection,
        _ => None,
    }
}

/// Whether the opacity slider is open, kept in egui's memory for the layer: it is the circle's popup, not a setting.
fn slider_id(layer: LayerId) -> egui::Id {
    egui::Id::unique(("gradient-fill-task-bar-opacity", layer.0))
}

/// The opacity slider's steps: the reference snaps a stop's opacity to 1/255.
const OPACITY_STEPS: f64 = 255.0;

/// One change the bar's members asked for in a run of its body.
enum Change {
    Preset(String),
    Style(GradientStyle),
    Reverse,
    Properties,
    /// The circle asked for the Color Picker on colour stop `.0`.
    StopColor(usize),
    /// The slider set opacity stop `index` to `percent`, in the history step `coalesce` keys (`None`: one of its own).
    StopOpacity {
        index: usize,
        percent: f64,
        coalesce: Option<String>,
    },
    /// The colour/opacity stop toggle was clicked.
    OpacityToggle,
}

/// What one run of the body reports.
#[derive(Default)]
struct Run {
    changes: Vec<Change>,
    /// The swatch's rect, which the picker hangs under.
    swatch: Option<Rect>,
    /// The swatch or the arrow was clicked.
    toggle: bool,
    /// The pointer is over the swatch or the arrow.
    over_toggle: bool,
}

/// Shows the bar under the active gradient fill layer's on-canvas control, inside `area` (the canvas body's rect).
pub fn show(app: &mut PhotocraftApp, ui: &mut egui::Ui, area: Rect) -> bool {
    let ctx = ui.ctx().clone();
    // Shift+Tab hides the dock in this pass: the stored shell state lags a pass behind (#20092).
    let hidden = crate::view_cmds::chrome_hiding_in(app, ui);
    let Some(t) = target(app).filter(|_| !hidden) else {
        ctx.data_mut(|data| data.remove::<ShownRect>(shown_id()));
        return false;
    };
    app.ui.enter_task_bar_context(TaskBarContext::GradientFill { doc: t.doc, layer: t.layer.0 });
    let last = ctx.data(|data| data.get_temp::<ShownRect>(shown_id()));
    let height = last.map_or(0.0, |shown| shown.rect[3] - shown.rect[1]);
    let Some(anchor) = hung_line(app, &ctx, &t).and_then(|line| anchor(ui, &line, area, height)) else {
        ctx.data_mut(|data| data.remove::<ShownRect>(shown_id()));
        return false;
    };
    let (fg, bg) = (app.session.tools.foreground, app.session.tools.background);
    let value = stops::fill_value(&t.fill);
    let (style, reverse) = (value.style, value.reverse);
    let sample = stops::sampler(fg, bg);
    // The swatch shows the gradient as the canvas does: reversed when Reverse is on.
    let sampler = move |stops: &GradientStops, at: f32| -> Srgba { sample(stops, if reverse { 1.0 - at } else { at }) };
    let held = app.session.active().and_then(|st| peek_selection(&ctx, st.doc.id, t.layer, &value.stops, st.revision));
    let opacity_mode = app.ui.gradient_opacity_stops;
    let circle = circle(held, &value.stops, opacity_mode);
    let mut slider_open = circle.is_some_and(|c| c.opacity.is_some()) && ctx.data(|data| data.get_temp::<bool>(slider_id(t.layer))).unwrap_or(false);
    let words = Env::of(ui).words::<GradientFillWords>();
    let styles: Vec<Entry<GradientStyle>> = GradientStyle::ALL.iter().map(|s| Entry::new(*s, s.label(&words)).icon(s.icon()).checked(*s == style)).collect();
    let mut popup = ui.data(|data| data.get_temp::<PresetPopup>(popup_id())).unwrap_or_default();
    let mut place = app.ui.panels.task_bar;
    let shown = TaskBar::new(tl!("Contextual Task Bar"), &anchor, Bind::bound(&mut place)).hang_gap(TaskBarHang::ClearOfHandles).show(ui, area, |ui, cx| {
        let mut run = Run::default();
        let swatch = GradientSwatch::new(Label::from(tl!("Gradient preset").to_owned()), &value.stops)
            .sampler(&sampler)
            .has_popup()
            .tooltip(tl!("Gradient preset: the layer's gradient; click to choose a preset").to_owned())
            .show(ui);
        let presets = tl!("Gradient presets").to_owned();
        let arrow = IconButton::new(IconId::new("chevron_down"))
            .label(presets.clone())
            .tooltip(tl!("Gradient presets: choose a gradient preset").to_owned())
            .popup(PopupKind::Listbox)
            .expanded(popup.open)
            .show(ui);
        run.swatch = Some(swatch.response.rect);
        run.toggle = swatch.clicked || arrow.clicked();
        run.over_toggle = swatch.response.contains_pointer() || arrow.response.contains_pointer();
        let style_label = tl!("Gradient style").to_owned();
        Field::new(style_label.clone()).id_salt("gradient-fill-task-bar-style").side(SideLabel::new().kind(LabelKind::Hidden)).show(ui, |ui, _| {
            let picked = Select::new(Label::from(style_label.clone()), Bind::given(style), &styles)
                .tooltip(tl!("Gradient style: how the gradient runs from its start").to_owned())
                .show(ui)
                .value()
                .copied();
            if let Some(next) = picked.filter(|next| *next != style) {
                run.changes.push(Change::Style(next));
            }
        });
        if let Some(circle) = circle {
            stop_circle(ui, circle, &mut slider_open, &mut run.changes, t.layer);
        }
        // No "on" plate: the swatch and the canvas show the state (#23451).
        let reverse_button = with_env(
            ui,
            |set| {
                set.values.set(ActiveLook::Bare);
            },
            |ui| {
                IconButton::new(IconId::new("flip_horizontal"))
                    .label(Label::from(tl!("Reverse").to_owned()))
                    .tooltip(tl!("Reverse the order of the gradient's colours").to_owned())
                    .selected(reverse)
                    .show(ui)
            },
        );
        if reverse_button.clicked() {
            run.changes.push(Change::Reverse);
        }
        if IconButton::new(IconId::new("grid_small"))
            .label(Label::from(tl!("Opacity stops").to_owned()))
            .tooltip(tl!("Opacity stops: edit the gradient's opacity stops instead of its colour stops").to_owned())
            .selected(opacity_mode)
            .show(ui)
            .clicked()
        {
            run.changes.push(Change::OpacityToggle);
        }
        if IconButton::new(IconId::new("adjustments"))
            .label(Label::from(tl!("Properties").to_owned()))
            .tooltip(tl!("Properties: show the layer's settings in the Properties panel").to_owned())
            .show(ui)
            .clicked()
        {
            run.changes.push(Change::Properties);
        }
        cx.more_menu(ui);
        run
    });
    app.ui.panels.task_bar = place;
    if shown.output.hide {
        app.ui.panels.context_task_bar = false;
    }
    let r = shown.output.rect;
    ctx.data_mut(|data| data.insert_temp(shown_id(), ShownRect { layer: t.layer.0, rect: [r.min.x, r.min.y, r.max.x, r.max.y] }));
    let Some(mut run) = shown.inner else { return true };
    // The picker would read a press on the swatch or the arrow as a press outside and close, and the click would open
    // it again: the press closes it here, and its click is swallowed. Another press forgets it; the same press seen
    // again, in a frame egui lays out twice, keeps it.
    let (pressed, press_time) = ui.input(|input| (input.pointer.primary_pressed(), input.pointer.press_start_time()));
    if pressed {
        if popup.open && run.over_toggle {
            popup.open = false;
            popup.closed_by_press = press_time;
        } else if popup.closed_by_press != press_time {
            popup.closed_by_press = None;
        }
    }
    if run.toggle && popup.closed_by_press.take().is_none() {
        popup.open = !popup.open;
    }
    if popup.open
        && let Some(swatch) = run.swatch
    {
        let picker = GradientPickerFor::Fill(FillPicker { layer: t.layer.0, stops: preset_stops(&value.stops) });
        let mut open = true;
        if let Some(name) = gradient_picker_at(app, ui, swatch.left_bottom(), &mut open, &picker) {
            run.changes.insert(0, Change::Preset(name));
        }
        popup.open = open;
    }
    ui.data_mut(|data| data.insert_temp(popup_id(), popup));
    ctx.data_mut(|data| data.insert_temp(slider_id(t.layer), slider_open));
    apply(app, &ctx, &t, reverse, run.changes);
    true
}

/// The stop circle and, for an opacity stop, the vertical slider its click opens.
fn stop_circle(ui: &mut egui::Ui, circle: Circle, slider_open: &mut bool, changes: &mut Vec<Change>, layer: LayerId) {
    let (name, tip) = match circle.opacity {
        None => (tl!("Stop color"), tl!("Stop color: the selected colour stop's colour; click to pick another")),
        Some(_) => (tl!("Stop opacity"), tl!("Stop opacity: the selected opacity stop's opacity as grey, black for opaque; click to change it")),
    };
    let chip = PaintChip::new(Label::from(name.to_owned()), Bind::given(Paint::Solid(circle.shown)), circle.shown)
        .chip_size(PaintChipSize::Compact)
        .popover(false)
        .tooltip(tip.to_owned())
        .show(ui);
    let clicked = chip.clicked.is_some();
    let response = chip.edit.response;
    match (circle.stop, circle.opacity) {
        (StopRef::Color(i), None) if clicked => changes.push(Change::StopColor(i)),
        (StopRef::Opacity(index), Some(opacity)) => {
            if clicked {
                *slider_open = !*slider_open;
            }
            let steps = (f64::from(opacity) * OPACITY_STEPS).round();
            let prefix = format!("gradient-task-bar-opacity:{}:{index}", layer.0);
            let _ = Popover::new(Label::from(name.to_owned()), Bind::bound(slider_open)).opened_by(&response).show(ui, |ui, _| {
                // No readout on screen, as in the reference; assistive technology reads the percentage.
                let percent = (steps / OPACITY_STEPS * 100.0).round();
                let slid = Slider::new(Bind::given(steps), 0.0..=OPACITY_STEPS)
                    .step(1.0)
                    .axis(Axis::Y)
                    .label(Label::from(name.to_owned()))
                    .value_text(format!("{percent} %"))
                    .show(ui);
                for event in &slid.events {
                    let Some(value) = event.landed().copied().filter(|v| v.is_finite()) else { continue };
                    // One step per drag (a cancel lands on the value from before it, in the same step); a key is one.
                    let coalesce = match event {
                        EditEvent::Set { .. } => None,
                        _ => event.id().map(|gesture| format!("{prefix}:{}", gesture.0)),
                    };
                    let percent = value.round().clamp(0.0, OPACITY_STEPS) / OPACITY_STEPS * 100.0;
                    changes.push(Change::StopOpacity { index, percent, coalesce });
                }
            });
        }
        _ => {}
    }
}

/// The `gradient.presets.new` stops of the layer's `stops`: every colour as it shows (none follows the foreground or
/// background colour), and the opacity stops.
fn preset_stops(stops: &GradientStops) -> serde_json::Value {
    let mut plain = stops.clone();
    for stop in &mut plain.color {
        stop.tag = 0;
    }
    let mut params = stops::new_preset_params(&plain);
    if let Some(params) = params.as_object_mut() {
        params.remove("action");
    }
    params
}

/// Runs each change the bar asked for on the target layer, one history step per change. `reverse` is the layer's
/// Reverse as the bar showed it.
fn apply(app: &mut PhotocraftApp, ctx: &egui::Context, t: &Target, reverse: bool, changes: Vec<Change>) {
    for change in changes {
        let mut params = match change {
            Change::Properties => {
                let result = crate::menus::invoke(app, ctx, "window.panel.properties", json!({"show": true})).map(|_| ());
                report(app, result);
                continue;
            }
            // The preset's stops, opacity stops and midpoints; the style, angle, scale and offset stay.
            Change::Preset(name) => {
                let (fg, bg) = (app.session.tools.foreground, app.session.tools.background);
                // A legacy gradient's row key names its subgroup (#23542).
                let preset = crate::panels::preset_browser::gradient_of_key(&app.session.presets().gradients, &name);
                let Some(preset) = preset else { continue };
                // The engine notes the preset the stops came from, as for a click in the Gradients panel, so the next
                // preset step starts from it (#32956).
                let mut params = stops::fill_params(&stops::of_preset(preset, fg, bg));
                params["preset"] = json!(preset.name);
                params["presetPath"] = crate::panels::preset_browser::gradient_path(&name);
                params
            }
            Change::StopColor(i) => {
                crate::gradient_ui::edit_canvas_stop_color(app, t.layer, i);
                continue;
            }
            Change::StopOpacity { index, percent, coalesce } => {
                let gesture = cmds::Gesture::ChangeOpacityStopOpacity.param();
                let mut params = json!({"layer": t.layer.0, "kind": "opacity", "action": "opacity", "index": index, "opacity": percent, "gesture": gesture});
                if let Some(key) = coalesce {
                    params["coalesce"] = json!(key);
                }
                // The slider's own edit keeps the selected stop: an opaque gradient's first opacity edit gives it its
                // opacity stops.
                let selected = current_selection(app, t.layer);
                let result = app.run(cmds::STOP, params).map(|_| ());
                report(app, result);
                keep_selection(app, t.layer, selected);
                continue;
            }
            Change::OpacityToggle => {
                let on = !app.ui.gradient_opacity_stops;
                let stops = stops::of_fill(&t.fill);
                keep_selection(app, t.layer, toggled_selection(&stops, current_selection(app, t.layer), on));
                app.ui.gradient_opacity_stops = on;
                continue;
            }
            Change::Style(style) => json!({"style": stops::style_name(style)}),
            Change::Reverse => json!({"reverse": !reverse}),
        };
        params["layer"] = json!(t.layer.0);
        let result = app.run(cmds::SET, params).map(|_| ());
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
#[path = "gradient_task_bar_stop_tests.rs"]
mod gradient_task_bar_stop_tests;
