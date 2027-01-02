//! The shape layer's contextual task bar (#16755), in the framework's shared `TaskBar`, left-aligned under the
//! shape's bounds as in the reference application. Left to right:
//!
//! 1. the grip (the bar's);
//! 2. `Fill` and `Stroke` with their paint chips: the shape options bar's chips (`shape_paint_ui`), editing the layer
//!    with `shape.edit`;
//! 3. the stroke width and the stroke type button (the framework's `StrokeCells`, which the options bar shows too);
//! 4. Corner radius, for a shape that has one ([`Corners`]): a popover with the radius of all corners, then for a
//!    rectangle Top Left, Top Right, Bottom Left and Bottom Right;
//! 5. Duplicate layer (`layer.duplicate`) and More properties (`window.panel.properties`, shown);
//! 6. the ⋯ menu (the bar's: Hide bar, Reset bar position, Pin bar position).
//!
//! Shown while exactly one layer is selected and it is a shape layer, Window › Contextual Task Bar is ticked, and no
//! Crop tool, transform, canvas gesture or dialog is running. A custom shape is a plain path once drawn, so every path
//! shows its bar, except the one the Pen is still drawing (#29033). The bar gives way to the selection's while a selection
//! has pixels on the canvas (#29026). The reference also has buttons for a line's arrowheads
//! and a polygon's sides and star ratio; what they open was not measured, so the bar leaves them out.

use craft::behavior::kurbo::Point;
use craft::behavior::overlay::{Align, Side};
use craft::behavior::{ColumnWidth, EditEvent, IconId};
use craft::color_ui::ui::{Paint, PaintChip, PaintChipOutput};
use craft::draw::ui::shape::{ShapeChange, ShapePaint, ShapeWords, StrokeCells};
use craft::ui::buttons::IconButton;
use craft::ui::canvas_controls::{TaskBar, TaskBarHang};
use craft::ui::contract::{Bind, LabelScheme, PopupKind, Props as _, Show as _, ShowContainer as _, clicked};
use craft::ui::form::{Field, FieldGroup};
use craft::ui::layout_components::{Grid, Row};
use craft::ui::popover::Popover;
use craft::ui::runtime::env::{Env, Label, UnitKind};
use craft::ui::text::{NumberField, RangeAlert};
use photocraft_doc::vector::LiveShape;
use photocraft_doc::{LayerContent, LayerId, ShapeLayer};
use photocraft_engine::presets::PresetsExt as _;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::shape_paint_ui::{ChipLibrary, decorate_chip, fill_param, solid_rgb, srgba};
use crate::shape_stroke_ui::StrokeOptions;
use crate::state::{TaskBarContext, Tool};

/// The id the screen eyedropper's sample is kept under for this bar's chips.
const PICKER: &str = "shape-task-bar";

/// Whether the Corner radius popover is open, kept by the framework per viewer.
#[derive(Clone, Copy, Default)]
struct CornersOpen(bool);

/// Whether the stroke type popover is open, kept by the framework per viewer.
#[derive(Clone, Copy, Default)]
struct StrokeOpen(bool);

/// Where the bar showed, for the layer it showed for.
#[derive(Clone, Copy)]
struct ShownRect {
    layer: u64,
    rect: [f32; 4],
}

/// What the target layer's fill and stroke were when a drag of the bar's control `field` began, for the gesture,
/// document and layer it runs on. A cancelled drag puts this back, not the preview the control showed.
#[derive(Clone)]
struct GestureStart {
    field: String,
    gesture: u64,
    doc: u64,
    layer: u64,
    fill: Option<photocraft_doc::Fill>,
    stroke: Option<photocraft_doc::ShapeStroke>,
}

/// The most gestures whose start is kept at once; a gesture that never ends (its control went away) is dropped first.
const GESTURE_STARTS_KEPT: usize = 8;

fn shown_id() -> egui::Id {
    egui::Id::unique("shape-layer-task-bar-rect")
}

/// The shape layer the bar is for and its bounds `[x0, y0, x1, y1]` in document pixels.
struct Target {
    doc: u64,
    layer: LayerId,
    shape: ShapeLayer,
    bounds: [f64; 4],
    locked: bool,
}

/// The corner radii a shape has, which the bar's Corner radius popover edits.
#[derive(Clone, Copy)]
enum Corners {
    /// A rectangle's, one per corner: top left, top right, bottom right, bottom left.
    Each([f64; 4]),
    /// One radius for every corner: a triangle's, a polygon's or a star's.
    Uniform(f64),
}

impl Corners {
    /// `None` for a shape without corners to round: an ellipse, a line or a path.
    fn of(shape: &ShapeLayer) -> Option<Self> {
        match shape.live.as_ref()? {
            LiveShape::Rect { radii, .. } => Some(Self::Each(*radii)),
            LiveShape::Polygon { corner_radius, .. } | LiveShape::Triangle { corner_radius, .. } => Some(Self::Uniform(*corner_radius)),
            LiveShape::Ellipse { .. } | LiveShape::Line { .. } | LiveShape::ArrowLine { .. } => None,
        }
    }

    /// Whether the radius of `corner` (`None`: every corner) is already `r`.
    fn shows(self, corner: Option<usize>, r: f64) -> bool {
        let same = |a: f64| (a - r).abs() < f64::EPSILON;
        match (self, corner) {
            (Self::Each(radii), None) => radii.iter().all(|a| same(*a)),
            (Self::Each(radii), Some(i)) => radii.get(i).is_some_and(|a| same(*a)),
            (Self::Uniform(a), None) => same(a),
            (Self::Uniform(_), Some(_)) => true,
        }
    }

    /// The `shape.edit` patch that sets the radius of `corner` (`None`: every corner) to `r`.
    fn patch(self, corner: Option<usize>, r: f64) -> Option<Value> {
        match (self, corner) {
            (Self::Each(_), None) => Some(json!({"radii": [r, r, r, r]})),
            (Self::Each(mut radii), Some(i)) => {
                *radii.get_mut(i)? = r;
                Some(json!({"radii": radii}))
            }
            (Self::Uniform(_), None) => Some(json!({"cornerRadius": r})),
            (Self::Uniform(_), Some(_)) => None,
        }
    }
}

fn target(app: &PhotocraftApp) -> Option<Target> {
    target_with(app, crate::view_cmds::chrome_hiding(app))
}

/// [`target`] with whether the shell hides the task bars, as the caller read it.
fn target_with(app: &PhotocraftApp, chrome_hiding: bool) -> Option<Target> {
    if !app.ui.panels.context_task_bar
        || app.ui.tool == Tool::Crop
        || app.ui.transform.is_some()
        || app.transform_preview.is_some()
        || app.dialog_open()
        || crate::canvas::tools::in_gesture(app)
        // Tab in Standard Screen Mode takes the task bar down with the chrome (#16841), Shift+Tab with the dock.
        || chrome_hiding
    {
        return None;
    }
    let st = app.session.active()?;
    let [id] = st.selected_layers() else { return None };
    let layer = st.doc.layer(*id)?;
    // As in the reference, a hidden shape layer keeps its bar and one that Lock All or Lock Position holds, by itself or
    // by a group around it, has none (#29097). A shape in a hidden group was not measured: it has none.
    let path = st.doc.path_of(*id)?;
    let locks = st.doc.locks_at(&path);
    if locks.all || locks.position || !path.split_last().is_some_and(|(_, groups)| st.doc.shown_at(groups)) {
        return None;
    }
    let LayerContent::Shape(shape) = &layer.content else { return None };
    // A path the Pen is drawing would have the bar in the way of its next anchors. A refused draft waits in `ui.pen`
    // under other tools and documents too.
    let drawing =
        app.ui.pen_doc.is_none_or(|doc| doc == st.doc.id) && app.ui.pen.as_ref().is_some_and(|pen| pen.owns_undo(app.ui.tool) && !pen.draft.knots.is_empty());
    if drawing && !matches!(shape.live, Some(LiveShape::Rect { .. })) {
        return None;
    }
    // A selection on the canvas brings its own bar instead (#29026). Checked only once the layer is a shape, as it may
    // scan the selection's bounds.
    if crate::tools::selection_task_bar::selected_on_canvas(app) {
        return None;
    }
    let (x0, y0, x1, y1) = shape.path.control_bounds()?;
    let bounds = [x0, y0, x1, y1];
    if !bounds.iter().all(|v| v.is_finite()) || x1 < x0 || y1 < y0 {
        return None;
    }
    Some(Target { doc: st.doc.id.0, layer: *id, shape: shape.clone(), bounds, locked: locks.pixels })
}

/// Whether the one selected layer is a shape, whose bar a selection on the canvas hides.
fn one_shape_selected(app: &PhotocraftApp) -> bool {
    let Some(st) = app.session.active() else { return false };
    let [id] = st.selected_layers() else { return false };
    st.doc.layer(*id).is_some_and(|layer| matches!(layer.content, LayerContent::Shape(_)))
}

/// Whether the bar can show now.
pub fn eligible(app: &PhotocraftApp) -> bool {
    target(app).is_some()
}

/// The bar's rect on screen as last shown, while it can still show for the same layer.
pub(crate) fn shown_rect(app: &PhotocraftApp, ctx: &egui::Context) -> Option<[f32; 4]> {
    let layer = target(app)?.layer.0;
    let shown = ctx.data(|data| data.get_temp::<ShownRect>(shown_id()))?;
    (shown.layer == layer).then_some(shown.rect)
}

/// One change the bar's members asked for in a run of its body.
enum Change {
    Fill(EditEvent<Paint>),
    Stroke(EditEvent<Paint>),
    Cells(EditEvent<ShapeChange>),
    /// The radius of every corner (`None`) or of one corner, in the radii order top left, top right, bottom right,
    /// bottom left.
    Radius(Option<usize>, EditEvent<Option<f64>>),
    Duplicate,
    Properties,
}

/// What one run of the body reports.
#[derive(Default)]
struct Run {
    changes: Vec<Change>,
    screen_pick: Option<(ShapePaint, craft::color_ui::ui::ScreenPickGesture)>,
    pick_color: Option<ShapePaint>,
    out_of_range: Option<RangeAlert>,
}

impl Run {
    fn chip(&mut self, which: ShapePaint, out: PaintChipOutput) {
        if let Some(gesture) = out.screen_pick {
            self.screen_pick = Some((which, gesture));
        }
        if out.pick_color.is_some() {
            self.pick_color = Some(which);
        }
        for event in out.edit.events {
            self.changes.push(match which {
                ShapePaint::Stroke => Change::Stroke(event),
                _ => Change::Fill(event),
            });
        }
    }
}

/// Shows the bar under the selected shape layer, inside `area` (the canvas body's rect).
pub fn show(app: &mut PhotocraftApp, ui: &mut egui::Ui, area: egui::Rect) -> bool {
    let ctx = ui.ctx().clone();
    if app.ui.panels.context_task_bar && one_shape_selected(app) {
        crate::tools::selection_task_bar::cache_selection_bounds(app);
    }
    let Some(t) = target_with(app, crate::view_cmds::chrome_hiding_in(app, ui)) else {
        ctx.data_mut(|data| data.remove::<ShownRect>(shown_id()));
        return false;
    };
    app.ui.enter_task_bar_context(TaskBarContext::Shape { doc: t.doc, layer: t.layer.0 });
    let [x0, y0, x1, y1] = t.bounds;
    let anchor = [Point::new(x0, y0), Point::new(x1, y0), Point::new(x1, y1), Point::new(x0, y1)];
    let appearance = crate::shape_paint_ui::appearance_of(&t.shape, t.locked);
    let corners = Corners::of(&t.shape);
    let ppi = app.session.active().map_or(72.0, |st| f64::from(st.doc.resolution_dpi));
    let (fg, bg) = (app.session.tools.foreground, app.session.tools.background);
    let sampled = [ShapePaint::Fill, ShapePaint::Stroke].into_iter().find_map(|p| crate::screen_picker::take(app, (PICKER, p)).map(|c| (p, c)));
    let recent_colors: Vec<craft::theme::Srgba> =
        crate::paint_picker::recent_colors(&app.session).into_iter().map(|c| srgba([c[0], c[1], c[2], 1.0])).collect();
    let groups = crate::shape_gradient_ui::ShapeGradients::groups_of(&app.session.presets().gradients, fg, bg);
    let gradients = crate::shape_gradient_ui::ShapeGradients { groups, current: &app.session.presets().gradient, recent: &mut app.ui.recent_gradients, fg, bg };
    let current = [t.shape.fill.clone(), t.shape.stroke.as_ref().map(|s| s.paint.clone())];
    let cmyk_document = app.session.active().is_some_and(|st| st.doc.mode == photocraft_doc::ColorMode::Cmyk);
    let mut library =
        ChipLibrary::new(&recent_colors, &app.session.presets().swatches, &mut app.ui.paint_folders, gradients, &mut app.ui.shape_gradient_state, current);
    let mut place = app.ui.panels.task_bar;
    let shown = TaskBar::new(tl!("Contextual Task Bar"), &anchor, Bind::bound(&mut place))
        .side(Side::Below, Align::Start)
        .hang_gap(TaskBarHang::ClearOfHandles)
        .show(ui, area, |ui, cx| {
            let mut run = Run::default();
            let words = Env::of(ui).words::<ShapeWords>();
            Row::new().enabled(!appearance.locked).show(ui, |ui, row| {
                for (which, name, paint, fallback) in
                    [(ShapePaint::Fill, &words.fill, &appearance.fill, fg), (ShapePaint::Stroke, &words.stroke, &appearance.stroke, bg)]
                {
                    let (chip_name, tip) = match which {
                        ShapePaint::Stroke => (&words.stroke_color, &words.set_stroke_type),
                        _ => (&words.fill_color, &words.set_fill_type),
                    };
                    let out = Field::new(name.clone()).id_salt(("shape-task-bar-paint", name.as_str())).show(ui, |ui, _| {
                        let mut chip = PaintChip::new(chip_name.clone(), Bind::given(paint.clone()), srgba(fallback)).tooltip(tip.clone());
                        if let Some((_, color)) = sampled.filter(|(on, _)| *on == which) {
                            chip = chip.sampled(color);
                        }
                        decorate_chip(chip, which, &mut library, ui)
                    });
                    if let Some(out) = out.inner {
                        run.chip(which, out);
                    }
                }
                let stroke_open = &mut row.memory.shown::<StrokeOpen>(row.id).0;
                let cells = StrokeCells::new(&appearance, ppi).stroke_open(Bind::bound(stroke_open)).show(ui);
                run.changes.extend(cells.events.into_iter().map(Change::Cells));
                run.out_of_range = cells.out_of_range.or(run.out_of_range.take());
                let corners_open = &mut row.memory.shown::<CornersOpen>(row.id).0;
                match corners {
                    Some(corners) => corner_radius(ui, &words, corners, (t.doc, t.layer.0), corners_open, &mut run),
                    // Else the popover would open by itself on the next shape with corners.
                    None => *corners_open = false,
                }
            });
            if IconButton::new(IconId::new("copy")).label(Label::from(tl!("Duplicate layer").to_owned())).show(ui).clicked() {
                run.changes.push(Change::Duplicate);
            }
            if IconButton::new(IconId::new("adjustments")).label(Label::from(tl!("More properties").to_owned())).show(ui).clicked() {
                run.changes.push(Change::Properties);
            }
            cx.more_menu(ui);
            run
        });
    let inks = library.inks(cmyk_document);
    let gradients = [library.gradient(ShapePaint::Fill), library.gradient(ShapePaint::Stroke)];
    app.ui.panels.task_bar = place;
    if shown.output.hide {
        app.ui.panels.context_task_bar = false;
    }
    let r = shown.output.rect;
    ctx.data_mut(|data| data.insert_temp(shown_id(), ShownRect { layer: t.layer.0, rect: [r.min.x, r.min.y, r.max.x, r.max.y] }));
    let Some(run) = shown.inner else { return true };
    apply(app, &ctx, &t, &gradients, inks, run.changes);
    if let Some(which) = run.pick_color {
        // The Color Picker starts from the layer's own paint.
        let which = match which {
            ShapePaint::Stroke => crate::shape_fill_ui::Paint::Stroke,
            _ => crate::shape_fill_ui::Paint::Fill,
        };
        let _ = crate::shape_fill_ui::open_paint(app, which, Some(t.layer), false, fg);
    }
    if let Some((which, gesture)) = run.screen_pick {
        crate::screen_picker::hold(app, &ctx, (PICKER, which), gesture);
    }
    if let Some(alert) = run.out_of_range {
        crate::option_cells::range_alert(app, ui, &alert);
    }
    true
}

/// The Corner radius button and its popover: the radius of all corners, then for a rectangle one field per corner.
/// A radius typed for one layer and not yet committed is dropped when the bar moves to another: `target` is the
/// document and layer the fields edit.
fn corner_radius(ui: &mut egui::Ui, words: &ShapeWords, corners: Corners, target: (u64, u64), open: &mut bool, run: &mut Run) {
    let button =
        IconButton::new(IconId::new("stroke_join_round")).label(words.corner_radius.clone()).popup(PopupKind::Dialog).expanded(*open).show(ui).response;
    if clicked(&button) {
        *open = !*open;
    }
    let all = match corners {
        Corners::Each(radii) => radii.iter().all(|r| (r - radii[0]).abs() < f64::EPSILON).then_some(radii[0]),
        Corners::Uniform(r) => Some(r),
    };
    let mut rows = vec![(&words.corner_radius, all, None)];
    if let Corners::Each([tl, tr, br, bl]) = corners {
        // The reference's order: Top Left, Top Right, Bottom Left, Bottom Right.
        rows.extend([
            (&words.top_left, Some(tl), Some(0)),
            (&words.top_right, Some(tr), Some(1)),
            (&words.bottom_left, Some(bl), Some(3)),
            (&words.bottom_right, Some(br), Some(2)),
        ]);
    }
    let _ = Popover::new(words.corner_radius.clone(), Bind::bound(open)).opened_by(&button).show(ui, |ui, _| {
        radius_fields(ui, &words.corner_radius, &rows, target, run);
    });
}

/// The popover's fields, one per row: the caption, the radius and the corner it sets (`None`: every corner).
fn radius_fields(ui: &mut egui::Ui, name: &Label, rows: &[(&Label, Option<f64>, Option<usize>)], target: (u64, u64), run: &mut Run) {
    FieldGroup::new(name.clone()).labels(LabelScheme::Inspector).show(ui, |ui, _| {
        // A group caps its captions at half its width, and the popover is only as wide as the group: a caption wider
        // than its field would wrap (#29094). In a grid's cell the captions still share one column, with no cap.
        Grid::new(&[ColumnWidth::Content]).show(ui, |ui, _| {
            for &(caption, value, corner) in rows {
                let events = Field::new(caption.clone())
                    .id_salt(("shape-task-bar-radius", corner))
                    .show(ui, |ui, _| {
                        NumberField::new(caption.clone(), Bind::given(value)).unit_kind(UnitKind::Pixels).edit_target(target).show(ui).edit.events
                    })
                    .inner
                    .unwrap_or_default();
                run.changes.extend(events.into_iter().map(|event| Change::Radius(corner, event)));
            }
        });
    });
}

/// Runs each change the bar asked for on the target layer, one history step per change.
fn apply(app: &mut PhotocraftApp, ctx: &egui::Context, t: &Target, gradients: &[photocraft_doc::Fill; 2], inks: [Option<[f32; 4]>; 2], changes: Vec<Change>) {
    let mut recent = None;
    let mut remembered = Vec::new();
    for change in changes {
        let (mut patch, key) = match &change {
            Change::Duplicate => {
                // The engine command, not the menu item: Layer › Duplicate Layer… asks for a name first, the bar does not.
                let result = app.run("layer.duplicate", json!({})).map(|_| ());
                report(app, result);
                continue;
            }
            Change::Properties => {
                let result = crate::menus::invoke(app, ctx, "window.panel.properties", json!({"show": true})).map(|_| ());
                report(app, result);
                continue;
            }
            // A cancelled drag (Escape) carries the value the gesture began with: restore it
            // through the same coalesced step, so the layer ends where the drag started. A
            // cancel with no shared start value (the target changed) has nothing to restore, and
            // neither has one that would restore what the layer already holds (no edit reached
            // it, so a restore would add an empty history step) or that ends a gesture which
            // began on another layer or document.
            Change::Fill(event) => {
                // Read first: a cancel with no start value still ends the gesture's remembered start.
                let start = gesture_start(ctx, t, "fill", event);
                let Some(paint) = event.landed() else { continue };
                if matches!(event, EditEvent::Cancel { .. }) {
                    let Some(start) = start else { continue };
                    if live_shape(app, t).is_none_or(|live| live.fill == start.fill) {
                        continue;
                    }
                    (json!({"fill": restored_param(start.fill.as_ref(), paint, &gradients[0])}), coalesce(t, "fill", event))
                } else {
                    if committed(event) {
                        recent = solid_rgb(paint).or(recent);
                        remembered.extend(picked_gradient(paint, &gradients[0]));
                    }
                    (json!({"fill": fill_param(paint, &gradients[0], inks[0].filter(|_| committed(event)))}), coalesce(t, "fill", event))
                }
            }
            Change::Stroke(event) => {
                let start = gesture_start(ctx, t, "stroke", event);
                let Some(paint) = event.landed() else { continue };
                if matches!(event, EditEvent::Cancel { .. }) {
                    let Some(start) = start else { continue };
                    if live_shape(app, t).is_none_or(|live| live.stroke == start.stroke) {
                        continue;
                    }
                    // The whole stroke as it began: its colour and the width the first edit may have
                    // changed (a width-0 stroke stays invisible, no stroke stays none).
                    let stroke = match &start.stroke {
                        Some(s) => match restored_param(Some(&s.paint), paint, &gradients[1]) {
                            Value::Null => Value::Null,
                            color => json!({"color": color, "width": s.width}),
                        },
                        None => Value::Null,
                    };
                    (json!({"stroke": stroke}), coalesce(t, "stroke", event))
                } else {
                    if committed(event) {
                        recent = solid_rgb(paint).or(recent);
                        remembered.extend(picked_gradient(paint, &gradients[1]));
                    }
                    let color = fill_param(paint, &gradients[1], inks[1].filter(|_| committed(event)));
                    // Every edit turns a 0 width into the visible default.
                    let width = crate::vector_ui::enabled_stroke_width(t.shape.stroke.as_ref().map_or(0.0, |s| s.width));
                    let stroke = if color.is_null() { Value::Null } else { json!({"color": color, "width": width}) };
                    (json!({"stroke": stroke}), coalesce(t, "stroke", event))
                }
            }
            Change::Cells(event) => {
                let start = gesture_start(ctx, t, "stroke-cells", event);
                let Some(change) = event.landed() else { continue };
                if matches!(event, EditEvent::Cancel { .. }) {
                    let Some(start) = start else { continue };
                    let Some(live) = live_shape(app, t) else { continue };
                    let patch = match (&start.stroke, &live.stroke) {
                        (None, None) => continue,
                        // The first edit made the stroke: put back the shape without one.
                        (None, Some(_)) => json!({"stroke": null}),
                        (Some(_), _) if cell_shown(change, &live) => continue,
                        (Some(_), _) => match cell_patch(change, &live) {
                            Some(patch) => patch,
                            None => continue,
                        },
                    };
                    (patch, coalesce(t, "stroke-cells", event))
                } else {
                    let Some(patch) = cell_patch(change, &t.shape) else { continue };
                    (patch, coalesce(t, "stroke-cells", event))
                }
            }
            Change::Radius(corner, event) => {
                let field = match corner {
                    None => "radius-all".to_owned(),
                    Some(i) => format!("radius-{i}"),
                };
                let start = gesture_start(ctx, t, &field, event);
                let Some(r) = event.landed().copied().flatten().filter(|r| r.is_finite()).map(|r| r.max(0.0)) else { continue };
                if matches!(event, EditEvent::Cancel { .. }) {
                    if start.is_none() {
                        continue;
                    }
                    let Some(corners) = live_shape(app, t).as_ref().and_then(Corners::of) else { continue };
                    if corners.shows(*corner, r) {
                        continue;
                    }
                    let Some(patch) = corners.patch(*corner, r) else { continue };
                    (patch, coalesce(t, &field, event))
                } else {
                    let Some(patch) = Corners::of(&t.shape).and_then(|corners| corners.patch(*corner, r)) else { continue };
                    (patch, coalesce(t, &field, event))
                }
            }
        };
        patch["layer"] = json!(t.layer.0);
        if let Some(key) = key {
            patch["coalesce"] = json!(key);
        }
        if let Err(e) = app.run("shape.edit", patch) {
            app.ui.status = e;
            app.ui.status_error = true;
        }
    }
    if let Some(rgb) = recent {
        crate::paint_picker::remember(app, rgb);
    }
    for g in &remembered {
        crate::shape_gradient_ui::remember_recent(&mut app.ui.recent_gradients, g);
    }
}

/// The start of the gesture `event` belongs to on control `field`: the target's fill and stroke as the gesture's first
/// `Begin` or `Update` saw them. `t` is rebuilt from the shape every frame, so the start is kept per field, gesture,
/// document and layer across frames; a `Commit` or `Cancel` returns it and forgets it. `None` for an event of no
/// gesture (`Set`), and for a `Commit` or `Cancel` of a gesture that began on another layer or document, or was never
/// seen begin: its cancel must not write to the layer it finds now.
fn gesture_start<T>(ctx: &egui::Context, t: &Target, field: &str, event: &EditEvent<T>) -> Option<GestureStart> {
    let gesture = event.id()?.0;
    let key = egui::Id::unique("shape-task-bar-gesture-start");
    let mut starts = ctx.data(|data| data.get_temp::<Vec<GestureStart>>(key)).unwrap_or_default();
    let ends = matches!(event, EditEvent::Commit { .. } | EditEvent::Cancel { .. });
    let found = starts.iter().position(|s| s.field == field && s.gesture == gesture && s.doc == t.doc && s.layer == t.layer.0);
    let start = match found {
        Some(i) if ends => Some(starts.remove(i)),
        Some(i) => Some(starts[i].clone()),
        None if ends => None,
        None => {
            let start =
                GestureStart { field: field.to_owned(), gesture, doc: t.doc, layer: t.layer.0, fill: t.shape.fill.clone(), stroke: t.shape.stroke.clone() };
            if starts.len() >= GESTURE_STARTS_KEPT {
                starts.remove(0);
            }
            starts.push(start.clone());
            Some(start)
        }
    };
    ctx.data_mut(|data| data.insert_temp(key, starts));
    start
}

/// The target layer's shape as the document holds it now, which is newer than `t` when an earlier change of this pass
/// edited it; `None` when the active document is another one or the layer is gone or no shape.
fn live_shape(app: &PhotocraftApp, t: &Target) -> Option<ShapeLayer> {
    let st = app.session.active().filter(|st| st.doc.id.0 == t.doc)?;
    match &st.doc.layer(t.layer)?.content {
        LayerContent::Shape(shape) => Some(shape.clone()),
        _ => None,
    }
}

/// The `shape.edit` parameter that puts a paint back to `start`, the layer's own fill as the gesture began: a solid
/// as its stored colour (a CMYK or Lab colour keeps its model, not the RGB preview the chip showed) and a gradient
/// with its stops as stored. A start the chip cannot show (none, a pattern) restores what the chip showed, `paint`.
fn restored_param(start: Option<&photocraft_doc::Fill>, paint: &Paint, base: &photocraft_doc::Fill) -> Value {
    match start {
        Some(photocraft_doc::Fill::Solid(color)) => json!(color),
        Some(fill @ photocraft_doc::Fill::Gradient { .. }) => crate::shape_paint_ui::paint_param(fill),
        _ => fill_param(paint, base, None),
    }
}

/// Whether the stroke of `shape` already has what a cancelled cell gesture would restore.
fn cell_shown(change: &ShapeChange, shape: &ShapeLayer) -> bool {
    let appearance = crate::shape_paint_ui::appearance_of(shape, false);
    match change {
        ShapeChange::StrokeWidth(w) => appearance.stroke_width == *w,
        ShapeChange::StrokeStyle { style, width, .. } => appearance.stroke_style == *style && width.is_none_or(|w| appearance.stroke_width == w),
        _ => false,
    }
}

/// Whether `event` ends an edit (not a step of a running gesture or its cancel).
fn committed<T>(event: &EditEvent<T>) -> bool {
    !matches!(event, EditEvent::Update { .. } | EditEvent::Cancel { .. })
}

/// The history key that folds a gesture's steps on `field` of the target layer into one step.
fn coalesce<T>(t: &Target, field: &str, event: &EditEvent<T>) -> Option<String> {
    crate::history_keys::coalesce(&format!("shape-task-bar-{}-{}-{field}", t.doc, t.layer.0), event)
}

/// The gradient a chip's `paint` stands for over `base`; `None` for a paint that is no gradient.
fn picked_gradient(paint: &Paint, base: &photocraft_doc::Fill) -> Option<photocraft_doc::Fill> {
    match paint {
        Paint::Gradient(preview) => Some(crate::shape_paint_ui::gradient_fill(preview, base)),
        _ => None,
    }
}

/// The `shape.edit` patch of a stroke width or stroke type change on `shape`; `None` for no edit.
fn cell_patch(change: &ShapeChange, shape: &ShapeLayer) -> Option<Value> {
    match change {
        // A step that clamps at 0 on a shape with no stroke is no change.
        ShapeChange::StrokeWidth(w) if shape.stroke.is_none() && *w <= 0.0 => None,
        ShapeChange::StrokeWidth(w) => Some(json!({"stroke": {"width": w}})),
        ShapeChange::StrokeStyle { style, width, .. } => {
            let mut stroke = StrokeOptions::from_style(style).params();
            if let Some(w) = width {
                stroke["width"] = json!(w);
            }
            Some(json!({"stroke": stroke}))
        }
        _ => None,
    }
}

fn report(app: &mut PhotocraftApp, result: Result<(), String>) {
    if let Err(e) = result {
        app.ui.status = e;
        app.ui.status_error = true;
    }
}

#[cfg(test)]
#[path = "../task_bar_shape_layer_hidden_locked_tests.rs"]
mod task_bar_shape_layer_hidden_locked_tests;

#[cfg(test)]
#[path = "../task_bar_shape_layer_tests.rs"]
mod task_bar_shape_layer_tests;

#[cfg(test)]
#[path = "../task_bar_corner_radius_label_tests.rs"]
mod task_bar_corner_radius_label_tests;

#[cfg(test)]
#[path = "../task_bar_shape_layer_selection_tests.rs"]
mod task_bar_shape_layer_selection_tests;

#[cfg(test)]
#[path = "../task_bar_shape_layer_escape_tests.rs"]
mod task_bar_shape_layer_escape_tests;
