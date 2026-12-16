//! The gradient fill layer's contextual task bar (#19545), in the framework's shared `TaskBar`, centred under the
//! on-canvas gradient control as in the reference application. Left to right:
//!
//! 1. the grip (the bar's);
//! 2. the gradient swatch (reversed when Reverse is on) and the arrow that opens the gradient preset picker under it;
//!    a pick runs `gradient.presets.select` on the layer, which changes its colour and opacity stops in one history
//!    state and keeps its style, angle, scale and offset (labelled "Change gradient preset"; "Change Gradient Fill" in
//!    32-bit, Lab and Indexed documents, where the pick is not measured);
//! 3. the display type select (Linear, Radial, Angle, Reflected, Diamond): `gradient.fill.set` with the style;
//! 4. Reverse: `gradient.fill.set` with `reverse` toggled;
//! 5. Properties: `window.panel.properties`, shown (no history state);
//! 6. the ⋯ menu (the bar's: Hide bar, Pin bar position, Reset bar position).
//!
//! The stop colour circle and the colour/opacity stop toggle are a separate item (#19546).
//!
//! Shown while the active layer is a gradient fill layer that is shown (with its groups), not Lock All, and has its
//! content targeted (with a mask, channel or the Quick Mask targeted no bar shows: the layer mask's own bar, #16753, has
//! not landed), whatever the tool, as long as Window › Contextual Task Bar is ticked and no Crop tool, Adjustment Brush
//! (it has its own bar), transform, canvas gesture, dialog or Tab chrome hiding is running, and no frame around the
//! layer shows its own bar (one bar at a time: the frame's, as before).
//!
//! Placement: centred under the bounds of what the Gradient tool's overlay draws (the line, the Radial/Angle circle,
//! the diamond, the mirrored half of Reflected; during a drag in Properties or of the overlay's handles, its preview),
//! a little below it, kept
//! inside the view rather than flipped above the whole control. While no overlay shows (another tool), the bar keeps
//! the place of the last line it showed under.

use craft::behavior::IconId;
use craft::behavior::kurbo::Point;
use craft::color_ui::ui::gradient::GradientStops;
use craft::draw::ui::gradient::{GradientFillWords, GradientStyle as StyleChoice, GradientSwatch};
use craft::theme::Srgba;
use craft::ui::buttons::IconButton;
use craft::ui::canvas::canvas_space;
use craft::ui::canvas_controls::{TaskBar, TaskBarHang};
use craft::ui::contract::{Bind, Entry, PopupKind, Props as _, Show as _};
use craft::ui::pickers::Select;
use craft::ui::runtime::{access, env::Env};
use egui::{Pos2, Rect, pos2, vec2};
use photocraft_doc::{Fill, GradientStyle, LayerId};
use photocraft_engine::channel_cmds::ChannelTarget;
use photocraft_engine::gradient_fill_cmds as cmds;
use serde_json::json;

use crate::PhotocraftApp;
use crate::state::{TaskBarContext, Tool};
use crate::tools::gradient_ui::stops;

/// Where the bar showed, for the document and layer it showed for, and the bar's widget.
#[derive(Clone, Copy)]
struct ShownRect {
    doc: u64,
    layer: u64,
    rect: [f32; 4],
    widget: egui::Id,
}

fn shown_id() -> egui::Id {
    egui::Id::unique("gradient-fill-task-bar-rect")
}

/// The gradient line the bar hangs under: its start and end in document pixels and the style the overlay draws.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Line {
    start: [f32; 2],
    end: [f32; 2],
    style: GradientStyle,
}

impl Line {
    /// The line the Gradient tool's overlay draws for `t`: of the fill it draws, the Properties panel's preview included.
    fn of(t: &Target) -> Option<Line> {
        let (start, end) = photocraft_compose::gradient_fill::fill_handles(&t.drawn, t.frame)?;
        let Fill::Gradient { style, .. } = &t.drawn else { return None };
        Some(Line { start, end, style: *style })
    }
}

/// The line the bar last hung under, for one layer: kept while no overlay shows, so the bar stays where it was.
#[derive(Clone, Copy)]
struct KeptLine {
    doc: u64,
    layer: u64,
    line: Line,
}

fn kept_id() -> egui::Id {
    egui::Id::unique("gradient-fill-task-bar-line")
}

/// The preset picker's open state between passes, kept in egui's memory: it is the bar's popup, not a setting.
#[derive(Clone, Copy, Default)]
struct PresetPopup {
    /// The picker is open.
    open: bool,
    /// The start time of the press on the swatch or arrow that closed the open picker: the click it ends in must not
    /// open it again.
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
    /// The fill the overlay draws: `fill`, or the Properties panel's pending preview of it during a drag there.
    drawn: Fill,
    /// The frame the fill lays out in (`photocraft_compose::fill_frame`).
    frame: photocraft_geom::Rect,
}

fn target(app: &PhotocraftApp) -> Option<Target> {
    if !app.ui.panels.context_task_bar
        || app.ui.tool == Tool::Crop
        // The Adjustment Brush shows its own bar.
        || app.ui.tool == Tool::AdjustmentBrush
        || app.ui.transform.is_some()
        || app.transform_preview.is_some()
        || app.dialog_open()
        || crate::canvas::tools::in_gesture(app)
        // Tab in Standard Screen Mode takes the task bar down with the chrome (#16841).
        || crate::view_cmds::chrome_hiding(app)
        // A fill inside a frame whose bar shows keeps that bar alone: two bars would each take the shared placement.
        || crate::frame_tool::task_bar::wanted(app).is_some()
    {
        return None;
    }
    // The content, not the mask, a channel or the Quick Mask: no bar for those (the layer mask's own bar, #16753, has
    // not landed).
    // `paint_target` reads a colour channel targeted on a layer without pixels as the layer's own pixels; the bar
    // checks the Channels panel's target itself.
    let composite = app.session.active().is_some_and(|st| st.channel_view.target == ChannelTarget::Composite);
    if !composite || crate::canvas::paint_target(app).as_str() != Some("pixels") {
        return None;
    }
    // The active layer, so the bar stays for the fill layer with other layers selected too.
    let (layer, frame, canvas) = crate::tools::gradient_ui::active_gradient(app)?;
    let st = app.session.active()?;
    // Hidden by a group around it, or Lock All (its own or a group's): no bar, as no on-canvas line.
    if !st.doc.shown_at(&st.doc.path_of(layer.id)?) || st.doc.effective_locks(layer.id).all {
        return None;
    }
    let fill = crate::tools::gradient_ui::fill_of(&layer)?.clone();
    let drawn = crate::tools::gradient_ui::drawn_fill(app, &layer, canvas, fill.clone());
    Some(Target { doc: st.doc.id.0, layer: layer.id, fill, drawn, frame })
}

/// The bar's rect on screen as last shown, while it can still show for the same document and layer and its widget was
/// drawn in the last pass (a memo replay draws it too; Home in place of the canvas does not).
pub(crate) fn shown_rect(app: &PhotocraftApp, ctx: &egui::Context) -> Option<[f32; 4]> {
    let t = target(app)?;
    let shown = ctx.data(|data| data.get_temp::<ShownRect>(shown_id()))?;
    (shown.doc == t.doc && shown.layer == t.layer.0 && access::bounds(ctx, shown.widget).is_some()).then_some(shown.rect)
}

fn point(p: [f32; 2]) -> Point {
    Point::new(f64::from(p[0]), f64::from(p[1]))
}

/// Points on screen whose bounds are the bounds of what the overlay draws for a line from `start` to `end` in `style`
/// (`live_overlay`, the framework's `GradientOverlay`): the line; the circle of Radial and Angle; the diamond; the
/// line and its mirrored half for Reflected.
fn outline(style: GradientStyle, start: Pos2, end: Pos2) -> [Pos2; 4] {
    let d = end - start;
    match style {
        GradientStyle::Radial | GradientStyle::Angle => {
            let r = d.length();
            [start - vec2(r, 0.0), start + vec2(r, 0.0), start - vec2(0.0, r), start + vec2(0.0, r)]
        }
        GradientStyle::Diamond => {
            let turned = vec2(-d.y, d.x);
            [start + d, start + turned, start - d, start - turned]
        }
        GradientStyle::Reflected => [start - d, start, end, end],
        GradientStyle::Linear | GradientStyle::ShapeBurst => [start, end, start, end],
    }
}

/// The document points the bar hangs under: the bottom edge of the bounds of `line`'s outline on screen. A flat anchor
/// keeps the bar below, where the framework would flip it above the whole circle of a Radial gradient that runs past
/// the view's bottom; with no room below the edge, the framework keeps the bar inside the view next to it. Outside a
/// canvas, the line's own ends.
fn anchor(ui: &egui::Ui, line: &Line) -> [Point; 2] {
    let env = Env::of(ui);
    let Some(space) = canvas_space(&env.view()) else { return [point(line.start), point(line.end)] };
    let view = space.view;
    let bounds = Rect::from_points(&outline(line.style, view.to_screen(point(line.start)), view.to_screen(point(line.end))));
    if !bounds.is_finite() {
        return [point(line.start), point(line.end)];
    }
    [view.to_doc(pos2(bounds.min.x, bounds.max.y)), view.to_doc(pos2(bounds.max.x, bounds.max.y))]
}

/// One change the bar's members asked for in a run of its body.
enum Change {
    Style(StyleChoice),
    Reverse,
    Properties,
}

/// What one run of the body reports.
#[derive(Default)]
struct Run {
    changes: Vec<Change>,
    /// The swatch's rect: the preset picker opens under it.
    swatch: Option<Rect>,
    /// The swatch or the arrow was clicked: the picker opens or closes.
    toggle_presets: bool,
    /// The pointer is over the swatch or the arrow.
    over_opener: bool,
}

/// Shows the bar under the selected gradient fill layer's gradient control, inside `area` (the canvas body's rect).
/// `live` is the fill a drag of the overlay's own handles proposes this pass (`live_overlay::show`): the bar follows it,
/// as it follows a Properties drag's preview, instead of staying under the committed line until the release.
pub fn show(app: &mut PhotocraftApp, ui: &mut egui::Ui, area: Rect, live: Option<&(LayerId, Fill)>) -> bool {
    let ctx = ui.ctx().clone();
    let Some(mut t) = target(app) else {
        ctx.data_mut(|data| {
            data.remove::<ShownRect>(shown_id());
            data.remove::<PresetPopup>(popup_id());
        });
        return false;
    };
    if let Some((_, proposed)) = live.filter(|(id, _)| *id == t.layer) {
        t.drawn = proposed.clone();
    }
    // While the overlay draws the line the bar follows it; otherwise it stays under the line it last showed under.
    let current = Line::of(&t);
    let kept = ctx.data(|data| data.get_temp::<KeptLine>(kept_id())).filter(|k| k.doc == t.doc && k.layer == t.layer.0).map(|k| k.line);
    let line = if crate::tools::gradient_ui::live_mode(app) { current } else { kept.or(current) };
    let Some(line) = line else {
        ctx.data_mut(|data| data.remove::<ShownRect>(shown_id()));
        return false;
    };
    ctx.data_mut(|data| data.insert_temp(kept_id(), KeptLine { doc: t.doc, layer: t.layer.0, line }));
    app.ui.enter_task_bar_context(TaskBarContext::GradientFill { doc: t.doc, layer: t.layer.0 });
    let hung = anchor(ui, &line);

    let value = stops::fill_value(&t.fill);
    let (style, reverse) = (value.style, value.reverse);
    // The swatch shows the fill's own colours: no stop follows the foreground or background colour.
    let mut swatch_stops: GradientStops = value.stops.clone();
    for stop in &mut swatch_stops.color {
        stop.tag = 0;
    }
    let ramp = stops::sampler(app.session.tools.foreground, app.session.tools.background);
    let sampler = move |stops: &GradientStops, at: f32| -> Srgba { ramp(stops, if reverse { 1.0 - at } else { at }) };
    let words = Env::of(ui).words::<GradientFillWords>();
    let styles: Vec<Entry<StyleChoice>> = StyleChoice::ALL.iter().map(|s| Entry::new(*s, s.label(&words)).icon(s.icon())).collect();
    // Named for the layer's own gradient, so they differ from the options bar's "Gradient presets" and "Gradient style"
    // (which change the tool's settings) and from each other by more than a letter.
    let swatch_name = tl!("Fill layer gradient").to_string();
    let swatch_tip = tl!("Choose a preset for the fill layer gradient").to_string();
    let presets_name = tl!("Fill layer gradient presets").to_string();
    let style_name = tl!("Fill layer gradient style").to_string();
    let reverse_name = tl!("Reverse gradient").to_string();
    let properties_name = tl!("Gradient properties").to_string();

    let mut popup = ctx.data(|data| data.get_temp::<PresetPopup>(popup_id())).unwrap_or_default();
    let expanded = popup.open;
    let mut place = app.ui.panels.task_bar;
    let shown = TaskBar::new(tl!("Contextual Task Bar"), &hung, Bind::bound(&mut place)).hang_gap(TaskBarHang::ClearOfHandles).show(ui, area, |ui, cx| {
        let mut run = Run::default();
        let swatch = GradientSwatch::new(swatch_name.clone(), &swatch_stops).sampler(&sampler).has_popup().tooltip(swatch_tip.clone()).show(ui);
        run.swatch = Some(swatch.response.rect);
        let arrow = IconButton::new(IconId::new("chevron_down"))
            .label(presets_name.clone())
            .tooltip(presets_name.clone())
            .popup(PopupKind::Listbox)
            .expanded(expanded)
            .show(ui);
        run.over_opener = swatch.response.contains_pointer() || arrow.response.contains_pointer();
        run.toggle_presets = swatch.clicked || arrow.clicked();
        if let Some(next) = Select::new(style_name.clone(), Bind::given(style), &styles).tooltip(style_name.clone()).show(ui).value().copied()
            && next != style
        {
            run.changes.push(Change::Style(next));
        }
        if IconButton::new(IconId::new("swap_horizontal")).label(reverse_name.clone()).tooltip(reverse_name.clone()).selected(reverse).show(ui).clicked() {
            run.changes.push(Change::Reverse);
        }
        if IconButton::new(IconId::new("adjustments")).label(properties_name.clone()).tooltip(properties_name.clone()).show(ui).clicked() {
            run.changes.push(Change::Properties);
        }
        cx.more_menu(ui);
        run
    });
    app.ui.panels.task_bar = place;
    if shown.output.hide {
        app.ui.panels.context_task_bar = false;
    }
    // The framework gives a closed layer when the area has no room or the anchor is not finite: nothing is drawn.
    let Some(run) = shown.inner else {
        ctx.data_mut(|data| {
            data.remove::<ShownRect>(shown_id());
            data.insert_temp(popup_id(), popup);
        });
        return false;
    };
    let r = shown.output.rect;
    ctx.data_mut(|data| {
        data.insert_temp(shown_id(), ShownRect { doc: t.doc, layer: t.layer.0, rect: [r.min.x, r.min.y, r.max.x, r.max.y], widget: shown.output.response.id })
    });
    for change in run.changes {
        let result = match change {
            Change::Style(next) => app.run(cmds::SET, json!({"layer": t.layer.0, "style": stops::style_name(next)})).map(|_| ()),
            Change::Reverse => app.run(cmds::SET, json!({"layer": t.layer.0, "reverse": !reverse})).map(|_| ()),
            Change::Properties => crate::menus::invoke(app, &ctx, "window.panel.properties", json!({"show": true})).map(|_| ()),
        };
        report(app, result);
    }
    // The picker would read a press on the swatch or the arrow as a press outside and close, and the click would open
    // it again: the press closes it here, and its click is swallowed (as the options bar's arrow, `gradient_ui::bar`).
    let (pressed, press_time) = ui.input(|input| (input.pointer.primary_pressed(), input.pointer.press_start_time()));
    if pressed {
        if popup.open && run.over_opener {
            popup.open = false;
            popup.closed_by_press = press_time;
        } else if popup.closed_by_press != press_time {
            popup.closed_by_press = None;
        }
    }
    if run.toggle_presets && popup.closed_by_press.take().is_none() {
        popup.open = !popup.open;
    }
    // A press that closed the picker and was released off the swatch and arrow made no click: the mark ends with the
    // press, so a later keyboard activation is not swallowed.
    if !ui.input(|input| input.pointer.primary_down()) {
        popup.closed_by_press = None;
    }
    if popup.open
        && let Some(swatch) = run.swatch
    {
        let mut open = true;
        crate::panels::preset_browser::gradient_picker_at(app, ui, swatch.left_bottom(), &mut open, true);
        if !open {
            popup.open = false;
        }
    }
    ctx.data_mut(|data| data.insert_temp(popup_id(), popup));
    true
}

fn report(app: &mut PhotocraftApp, result: Result<(), String>) {
    if let Err(e) = result {
        app.ui.status = e;
        app.ui.status_error = true;
    }
}

#[cfg(test)]
#[path = "gradient_task_bar_tests.rs"]
mod tests;
