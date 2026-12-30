//! Shape toolbar edits share the engine commands used by the Properties panel.

use craft::behavior::{EditEvent, Mixed};
use craft::color_ui::ui::{Paint, PaintChip};
use craft::draw::stroke::StrokeStyle;
use craft::draw::ui::RADIUS_RANGE;
use craft::draw::ui::shape::{LINE_WEIGHT_RANGE, ShapeAppearance, ShapeBar, ShapeChange, ShapePaint, ShapeToolSettings, ShapeWords, StrokeCells};
use craft::draw::ui::shape_drag::ShapeKind;
use craft::ui::contract::{Bind, Props as _, Show as _, ShowContainer as _, bind_tracked};
use craft::ui::dialog::{Alert, HostedAlert};
use craft::ui::display::Divider;
use craft::ui::form::Field;
use craft::ui::runtime::env::{Env, Label, LengthUnits, UnitKind};
use craft::ui::text::RangeAlert;
use photocraft_doc::{Fill, LayerContent};
use photocraft_engine::presets::PresetsExt;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::shape_gradient_ui::{self as shape_gradient, ShapeGradients};
use crate::shape_paint_ui::{ChipLibrary, PaintChange, decorate_chip, fill_param_exact, gradient_fill, paint_of, paint_param, rgba, srgba};
use crate::shape_stroke_ui::StrokeOptions;
use crate::state::Tool;
use crate::vector_ui::enabled_stroke_width;

fn solid(color: [f32; 4]) -> photocraft_doc::Fill {
    photocraft_doc::Fill::Solid(photocraft_doc::Color::rgba(color[0], color[1], color[2], color[3]))
}

/// The shape layer the options bar edits.
struct SelectedShape {
    doc: photocraft_doc::DocId,
    layer: photocraft_doc::LayerId,
    fill: Option<photocraft_doc::Fill>,
    stroke: Option<photocraft_doc::ShapeStroke>,
    live: Option<photocraft_doc::LiveShape>,
}

fn selected_shape(session: &photocraft_engine::Session) -> Option<SelectedShape> {
    let st = session.active()?;
    let layer = st.active_layer?;
    match &st.doc.layer(layer)?.content {
        LayerContent::Shape(sh) => Some(SelectedShape { doc: st.doc.id, layer, fill: sh.fill.clone(), stroke: sh.stroke.clone(), live: sh.live.clone() }),
        _ => None,
    }
}

/// The geometry the bar shows: the tool's, or for Path and Direct Selection the selected live shape's.
/// `None` for a tool that has no shape options.
fn kind_of(tool: Tool, target: Option<&SelectedShape>) -> Option<ShapeKind> {
    Some(match tool {
        Tool::Rectangle => ShapeKind::Rectangle,
        Tool::EllipseShape => ShapeKind::Ellipse,
        Tool::Triangle => ShapeKind::Triangle,
        Tool::Polygon => ShapeKind::Polygon,
        Tool::Star => ShapeKind::Star,
        Tool::Line => ShapeKind::Line,
        Tool::CustomShape => ShapeKind::Custom,
        Tool::PathSelection | Tool::DirectSelection => match target.and_then(|s| s.live.as_ref()) {
            Some(photocraft_doc::LiveShape::Rect { .. }) => ShapeKind::Rectangle,
            Some(photocraft_doc::LiveShape::Ellipse { .. }) => ShapeKind::Ellipse,
            _ => ShapeKind::Custom,
        },
        _ => return None,
    })
}

/// The value an event proposes: a running gesture's, a committed or one-step value, or the value a
/// cancelled gesture restores.
fn proposal(event: &EditEvent<ShapeChange>) -> Option<&ShapeChange> {
    match event {
        EditEvent::Update { value, .. } => Some(value),
        EditEvent::Commit { after, .. } | EditEvent::Set { after, .. } => Some(after),
        EditEvent::Cancel { before: Some(Mixed::Same(value)), .. } => Some(value),
        _ => None,
    }
}

/// The history key part of a change: edits of one field in one gesture coalesce into one step.
fn field_of(change: &ShapeChange) -> &'static str {
    match change {
        ShapeChange::Fill(_) | ShapeChange::FillOn(_) => "fill",
        ShapeChange::Stroke { .. } => "stroke",
        ShapeChange::StrokeWidth(_) => "stroke-w",
        ShapeChange::StrokeStyle { .. } => "stroke-style",
        ShapeChange::Radii(_) | ShapeChange::CornerRadius(_) => "radius",
        ShapeChange::Sides(_) => "sides",
        ShapeChange::Weight(_) => "weight",
        _ => "other",
    }
}

/// Whether a cancelled gesture's restore value is already what the bar shows: no `Update` of the gesture
/// reached the document, so a restore would add an empty history step and a cancelled pick must not run.
fn already_shown(change: &ShapeChange, kind: ShapeKind, appearance: &ShapeAppearance, settings: &ShapeToolSettings) -> bool {
    match change {
        ShapeChange::Fill(p) => appearance.fill == *p,
        ShapeChange::Stroke { paint, .. } => appearance.stroke == *paint,
        ShapeChange::StrokeWidth(w) => appearance.stroke_width == *w,
        ShapeChange::StrokeStyle { style, .. } => appearance.stroke_style == *style,
        ShapeChange::CornerRadius(r) if kind == ShapeKind::Triangle => settings.triangle_corner_radius == *r,
        ShapeChange::CornerRadius(r) => settings.corner_radius == *r,
        ShapeChange::Sides(n) => settings.sides == *n,
        ShapeChange::Weight(w) => settings.line_weight == *w,
        _ => false,
    }
}

/// The paint change a chip's paint stands for; a gradient is [`gradient_fill`] over `gradient`, the chip's
/// [`ChipLibrary::gradient`].
fn paint_change(paint: &craft::color_ui::ui::Paint, gradient: &Fill) -> Option<PaintChange> {
    match paint {
        craft::color_ui::ui::Paint::None => Some(PaintChange::None),
        craft::color_ui::ui::Paint::Solid(c) => Some(PaintChange::Color(rgba(*c))),
        craft::color_ui::ui::Paint::Gradient(preview) => Some(PaintChange::Gradient(gradient_fill(preview, gradient))),
        _ => None,
    }
}

/// Applies a paint change to the tool defaults; false when the engine refused it.
fn apply_tool_paint(app: &mut PhotocraftApp, stroke: bool, change: &PaintChange, inks: Option<[f32; 4]>) -> bool {
    match set_tool_paint_with_inks(app, stroke, change.clone(), inks) {
        Ok(()) => true,
        Err(e) => {
            app.ui.status = e;
            app.ui.status_error = true;
            false
        }
    }
}

/// The `shape.edit` parameters for a paint change of the fill or the stroke (`width` the stroke width in force).
fn paint_edit(stroke: bool, change: &PaintChange, width: f32, inks: Option<[f32; 4]>) -> Value {
    match (stroke, change) {
        (false, PaintChange::None) => json!({"fill": null}),
        (false, PaintChange::Color(c)) => json!({"fill": crate::shape_paint_ui::solid_param(*c, inks)}),
        (false, PaintChange::Gradient(g)) => json!({"fill": paint_param(g)}),
        (true, PaintChange::None) => json!({"stroke": null}),
        (true, PaintChange::Color(c)) => json!({"stroke": {"color": crate::shape_paint_ui::solid_param(*c, inks), "width": enabled_stroke_width(width)}}),
        (true, PaintChange::Gradient(g)) => json!({"stroke": {"color": paint_param(g), "width": enabled_stroke_width(width)}}),
    }
}

/// Runs `shape.edit` with `p` on the selected shape layer `s`; the edits of one field in one gesture
/// are one History step. False, with the reason in the status bar, when the engine refused it.
fn edit_selected<T>(app: &mut PhotocraftApp, s: &SelectedShape, mut p: Value, field: &str, event: &EditEvent<T>) -> bool {
    p["layer"] = json!(s.layer.0);
    p["coalesce"] = json!(crate::history_keys::coalesce(&format!("shape-options-{:?}-{}-{field}", s.doc, s.layer.0), event));
    match app.run("shape.edit", p) {
        Ok(_) => true,
        Err(e) => {
            app.ui.status = e;
            app.ui.status_error = true;
            false
        }
    }
}

/// The selected layer's fill and stroke as a gesture began, kept so a `Cancel` can put back
/// exactly what the gesture found: a native CMYK ink the preview flattened to RGB, or the
/// absence of a stroke a preview added. The `before` value a `Cancel` carries restores only
/// the edited field, so it cannot restore either.
#[derive(Clone)]
struct GestureOrigin {
    /// `None` for a tool-defaults-only origin recorded with no selected shape.
    doc: Option<photocraft_doc::DocId>,
    layer: Option<photocraft_doc::LayerId>,
    fill: Option<Fill>,
    stroke: Option<photocraft_doc::ShapeStroke>,
    /// The slot (`true` the stroke) the gesture edits, recorded at `Begin` so a `Cancel`
    /// whose `before` is `None` or `Mixed::Different` still knows what to restore.
    slot: Option<bool>,
    /// The Shape bar's tool defaults a preview may have mutated, when the bar snapshots them.
    tool_defaults: Option<ToolDefaults>,
    /// Whether a preview (`Update`) has already named the slot, so only the first preview does.
    preview_slot_recorded: bool,
    /// The `field_of` of the gesture's first concrete paint/stroke `Update`, used for the
    /// cancel's coalesce key so it lands in the preview's history step (width is `stroke-w`,
    /// not the generic `stroke`).
    preview_field: Option<&'static str>,
    /// The `field_of` of the `Begin`'s `before`, the cancel's field when no preview named one.
    begin_field: Option<&'static str>,
}

/// Only the tool defaults the Shape bar's paint/stroke arms write during a gesture: the
/// next shape's fill/stroke on/off, colours, CMYK inks, gradients, stroke width and style.
#[derive(Clone)]
struct ToolDefaults {
    shape_fill: bool,
    shape_fill_color: [f32; 4],
    shape_fill_cmyk: Option<[f32; 4]>,
    shape_fill_gradient: Option<Fill>,
    shape_stroke_color: [f32; 4],
    shape_stroke_cmyk: Option<[f32; 4]>,
    shape_stroke_gradient: Option<Fill>,
    stroke_width: f32,
    shape_stroke: StrokeOptions,
}

fn tool_defaults_of(o: &crate::state::ToolOptions) -> ToolDefaults {
    ToolDefaults {
        shape_fill: o.shape_fill,
        shape_fill_color: o.shape_fill_color,
        shape_fill_cmyk: o.shape_fill_cmyk,
        shape_fill_gradient: o.shape_fill_gradient.clone(),
        shape_stroke_color: o.shape_stroke_color,
        shape_stroke_cmyk: o.shape_stroke_cmyk,
        shape_stroke_gradient: o.shape_stroke_gradient.clone(),
        stroke_width: o.stroke_width,
        shape_stroke: o.shape_stroke.clone(),
    }
}

fn restore_tool_defaults(o: &mut crate::state::ToolOptions, d: &ToolDefaults) {
    o.shape_fill = d.shape_fill;
    o.shape_fill_color = d.shape_fill_color;
    o.shape_fill_cmyk = d.shape_fill_cmyk;
    o.shape_fill_gradient = d.shape_fill_gradient.clone();
    o.shape_stroke_color = d.shape_stroke_color;
    o.shape_stroke_cmyk = d.shape_stroke_cmyk;
    o.shape_stroke_gradient = d.shape_stroke_gradient.clone();
    o.stroke_width = d.stroke_width;
    o.shape_stroke = d.shape_stroke.clone();
}

fn origin_key(prefix: &str, id: &craft::behavior::GestureId) -> egui::Id {
    egui::Id::unique(prefix).with(id)
}

/// The slot a `ShapeChange` edits: the fill, or the stroke for a paint, width or style change.
fn slot_of(change: &ShapeChange) -> Option<bool> {
    match change {
        ShapeChange::Fill(_) => Some(false),
        ShapeChange::Stroke { .. } | ShapeChange::StrokeWidth(_) | ShapeChange::StrokeStyle { .. } => Some(true),
        _ => None,
    }
}

/// The slot a `Begin`'s `before` names, when it names a single value.
fn begin_slot<T>(event: &EditEvent<T>, slot: impl FnOnce(&T) -> Option<bool>) -> Option<bool> {
    if let EditEvent::Begin { before: Mixed::Same(before), .. } = event { slot(before) } else { None }
}

/// The `field_of` of a `Begin`'s `before`, when it names a paint/stroke change.
fn begin_field<T>(event: &EditEvent<T>, field: impl FnOnce(&T) -> Option<&'static str>) -> Option<&'static str> {
    if let EditEvent::Begin { before: Mixed::Same(before), .. } = event { field(before) } else { None }
}

/// The `field_of` of a paint/stroke change, `None` for geometry and other changes.
fn paint_field(change: &ShapeChange) -> Option<&'static str> {
    slot_of(change).map(|_| field_of(change))
}

/// Remembers the selected layer's fill and stroke at a gesture's `Begin`, before any of its
/// previews reach the document. With no selected shape but a tool-defaults snapshot (the
/// Shape bar), records a defaults-only origin, so a `Cancel` restores the prior defaults
/// without ever editing the document.
fn remember_origin<T>(
    app: &mut PhotocraftApp,
    prefix: &str,
    event: &EditEvent<T>,
    target: Option<&SelectedShape>,
    slot: Option<bool>,
    field: Option<&'static str>,
    tool_defaults: Option<ToolDefaults>,
) {
    if let EditEvent::Begin { id, .. } = event {
        let (doc, layer, fill, stroke) = match target {
            Some(t) => (Some(t.doc), Some(t.layer), t.fill.clone(), t.stroke.clone()),
            None => {
                if tool_defaults.is_none() {
                    return;
                }
                (None, None, None, None)
            }
        };
        app.ctx().data_mut(|data| {
            data.insert_temp(
                origin_key(prefix, id),
                GestureOrigin { doc, layer, fill, stroke, slot, tool_defaults, preview_slot_recorded: false, preview_field: None, begin_field: field },
            );
        });
    }
}

fn take_origin<T>(app: &mut PhotocraftApp, prefix: &str, event: &EditEvent<T>) -> Option<GestureOrigin> {
    event.id().and_then(|id| {
        let key = origin_key(prefix, &id);
        app.ctx().data_mut(|data| {
            // Capture before removing: `remove` returns `()` and `get_temp` clones.
            let value = data.get_temp::<GestureOrigin>(key);
            if value.is_some() {
                data.remove::<GestureOrigin>(key);
            }
            value
        })
    })
}

/// The shape layer `layer` in the active document when that document is `doc`, whether or not
/// it is still the active selection: a `Cancel` restores the layer its gesture began on, by id.
fn shape_by_id(session: &photocraft_engine::Session, doc: photocraft_doc::DocId, layer: photocraft_doc::LayerId) -> Option<SelectedShape> {
    let st = session.active()?;
    if st.doc.id != doc {
        return None;
    }
    match &st.doc.layer(layer)?.content {
        LayerContent::Shape(sh) => Some(SelectedShape { doc, layer, fill: sh.fill.clone(), stroke: sh.stroke.clone(), live: sh.live.clone() }),
        _ => None,
    }
}

/// The slot a `Cancel` restores: the one its own `before` names, else the one recorded at
/// `Begin` or the first concrete preview. `None` means no paint/stroke slot is known, so the
/// caller falls through to the legacy `Cancel` handling instead of swallowing it.
fn cancel_slot(preferred: Option<bool>, recorded: Option<bool>) -> Option<bool> {
    preferred.or(recorded)
}

/// The slot and field a gesture restores after a preview, and whether a preview has named
/// them: the first concrete paint/stroke `Update` wins over the slot its `Begin` named (a
/// width scrub and a paint pick are different slots and fields), later previews never change
/// it, and a non-paint `Update` (geometry, `slot`/`field` both `None`) does not consume it.
fn preview_record(
    recorded: Option<bool>,
    recorded_field: Option<&'static str>,
    preview_recorded: bool,
    slot: Option<bool>,
    field: Option<&'static str>,
) -> (Option<bool>, Option<&'static str>, bool) {
    if preview_recorded || (slot.is_none() && field.is_none()) {
        return (recorded, recorded_field, preview_recorded);
    }
    (slot.or(recorded), field, true)
}

/// Records the slot and field of a gesture's first concrete paint/stroke `Update`, so a later
/// `Cancel` restores the slot the preview actually edited (width versus paint) under the
/// preview's own history field.
fn record_preview_slot<T>(app: &mut PhotocraftApp, prefix: &str, event: &EditEvent<T>, slot: Option<bool>, field: Option<&'static str>) {
    if slot.is_none() && field.is_none() {
        return;
    }
    let Some(id) = event.id() else { return };
    let key = origin_key(prefix, &id);
    app.ctx().data_mut(|data| {
        if let Some(mut origin) = data.get_temp::<GestureOrigin>(key) {
            let (slot, field, preview_recorded) = preview_record(origin.slot, origin.preview_field, origin.preview_slot_recorded, slot, field);
            origin.slot = slot;
            origin.preview_field = field;
            origin.preview_slot_recorded = preview_recorded;
            data.insert_temp(key, origin);
        }
    });
}

/// The `shape.edit` parameters restoring one slot of `origin` exactly, stroke absence included.
fn origin_edit(origin: &GestureOrigin, is_stroke: bool) -> Value {
    if is_stroke {
        match &origin.stroke {
            None => json!({"stroke": Value::Null}),
            Some(s) => {
                let mut p = StrokeOptions::from(s).params();
                p["width"] = json!(s.width);
                p["color"] = fill_param_exact(&s.paint);
                json!({"stroke": p})
            }
        }
    } else {
        match &origin.fill {
            None => json!({"fill": Value::Null}),
            Some(f) => json!({"fill": fill_param_exact(f)}),
        }
    }
}

/// Restores the slot of the layer a `Cancel`'s gesture began on, preferring `preferred` (the
/// slot a `Cancel` carrying `Mixed::Same` names) and falling back to the slot recorded at
/// `Begin` or the first preview. Returns false when no origin was held or no paint/stroke
/// slot is known, so legacy `Cancel` handling (geometry, tool options) still runs. When an
/// origin was held and a slot is known, returns true: the origin layer is addressed by its
/// recorded ids in the active document (a changed selection does not drop the restore), and
/// only a document that is no longer active, or a layer that is gone, edits nothing. A slot
/// already back at its origin runs no empty history step. The edit carries the gesture's
/// coalesce key, so it lands in the same history step as the previews.
fn restore_origin<T>(app: &mut PhotocraftApp, prefix: &str, event: &EditEvent<T>, preferred: Option<bool>, preferred_field: Option<&'static str>) -> bool {
    let Some(origin) = take_origin(app, prefix, event) else { return false };
    let Some(is_stroke) = cancel_slot(preferred, origin.slot) else { return false };
    // A defaults-only origin (no selected shape) restores the tool defaults and edits nothing.
    if let (None, None) = (origin.doc, origin.layer) {
        if let Some(d) = &origin.tool_defaults {
            restore_tool_defaults(&mut app.ui.tool_options, d);
        }
        return true;
    }
    // A document that is no longer active, or a layer that is gone, falls through to legacy
    // handling rather than swallowing the Cancel: the pass-start target is the only handle left.
    let (Some(doc), Some(layer)) = (origin.doc, origin.layer) else { return false };
    let Some(current) = shape_by_id(&app.session, doc, layer) else { return false };
    // A preview may have written the tool defaults even when the document slot ends up back
    // at its origin, so restore them whenever this Cancel is handled.
    if let Some(d) = &origin.tool_defaults {
        restore_tool_defaults(&mut app.ui.tool_options, d);
    }
    let unchanged = if is_stroke { current.stroke == origin.stroke } else { current.fill == origin.fill };
    if !unchanged {
        let field = origin.preview_field.or(preferred_field).or(origin.begin_field).unwrap_or(if is_stroke { "stroke" } else { "fill" });
        edit_selected(app, &current, origin_edit(&origin, is_stroke), field, event);
    }
    true
}

/// The Shape tools' options. `paint` shows Fill and Stroke: off in Path mode, where a drag draws
/// only an outline, but the tool's geometry (radius, sides, weight, custom shape) stays.
///
/// A pass applies only its own edits: the values are read from the app at the start of each pass
/// and `ShapeBar` reports an edit only in the pass that read the input, so a second pass in the
/// same frame sees the stored result and writes nothing.
/// The bar's number fields: the next shape's, or the selected rectangle's own radius when the bar edits it.
fn tool_settings(o: &crate::state::ToolOptions, kind: ShapeKind, live: Option<&photocraft_doc::LiveShape>, rect_target: bool) -> ShapeToolSettings {
    let mut settings = ShapeToolSettings::default();
    settings.fill_on = o.shape_fill;
    settings.corner_radius = match live {
        Some(photocraft_doc::LiveShape::Rect { radii, .. }) if rect_target => radii[0],
        _ => f64::from(o.corner_radius),
    };
    // The Triangle tool's own radius (#13355).
    settings.triangle_corner_radius = f64::from(o.triangle_corner_radius);
    // The Star tool's points are its own, apart from the Polygon tool's sides (#16867).
    settings.sides = if kind == ShapeKind::Star { o.star_points } else { o.polygon_sides };
    settings.line_weight = f64::from(o.line_weight);
    settings.stroke_width = f64::from(o.stroke_width);
    settings
}

/// What the bar shows after the framework's cells for one tool: the Polygon's own corner radius.
/// (Align Edges, every shape tool's, sits at the bar's right end: `vector_ui::alignment`.)
fn tool_extras(app: &mut PhotocraftApp, ui: &mut egui::Ui, tool: Tool) {
    if tool == Tool::Polygon {
        // The tool's own corner radius for the next polygon, after Sides (#13302); the active shape is not touched.
        // A value typed past the Rectangle Radius's range takes the closest one and says so.
        Divider::vertical().show(ui);
        let out = crate::option_cells::number(tl!("Radius"), bind_tracked!(app.ui.tool_options => polygon_corner_radius), RADIUS_RANGE).unit("px").show(ui);
        if let Some(alert) = out.out_of_range {
            crate::option_cells::range_alert(app, ui, &alert);
        }
    }
}

/// The points a Star tool's star may have: whole numbers 3 to 20, as the reference's options bar (#16867).
const STAR_POINTS: std::ops::RangeInclusive<f64> = 3.0..=20.0;

/// The star points a Sides change of `n` sets (`None`: keep them), and whether it was a value past 20 the user is
/// told about (the reference's "An integer between 3 and 20 is required" alert). The framework's Sides cell holds
/// 3 to 100 and reports values past that itself; this covers 21 to 100 until its Star cell holds 3 to 20.
/// - A proposal past 20 while the gesture runs (`committed` false) keeps the points: a clamped value here would end
///   the field's gesture before it commits.
/// - The committed value is clamped. `shown` is the value the field showed: a committed 21 from 20 is an arrow step
///   past the end, which stops there without an alert, as the field's own ends do.
fn star_points(n: u32, shown: u32, committed: bool) -> (Option<u32>, bool) {
    let (low, high) = (*STAR_POINTS.start() as u32, *STAR_POINTS.end() as u32);
    if n <= high {
        return (Some(n.max(low)), false);
    }
    if !committed {
        return (None, false);
    }
    let stepped_past_end = n == high + 1 && shown == high;
    (Some(high), !stepped_past_end)
}

/// Stores the Star tool's points from a Sides change of `n` ([`star_points`]); true when it was a value past 20 the
/// user is told about.
fn set_star_points(app: &mut PhotocraftApp, n: u32, shown: u32, committed: bool) -> bool {
    let (points, alert) = star_points(n, shown, committed);
    if let Some(points) = points {
        app.ui.tool_options.star_points = points;
    }
    alert
}

/// The range alert of the bar's cell, with a star's count past the shared Sides range (3 to 100) naming the star's own.
fn star_range(kind: ShapeKind, mut range: craft::ui::text::RangeAlert) -> craft::ui::text::RangeAlert {
    if kind == ShapeKind::Star {
        range.range = STAR_POINTS;
        range.kept = range.kept.clamp(*STAR_POINTS.start(), *STAR_POINTS.end());
    }
    range
}

/// The alert of a star points value typed past 20: the text fields' whole-number range sentence over 3 to 20.
fn star_points_range_alert(title: String, env: &Env) -> Alert<'static> {
    let words = env.words::<craft::ui::text::TextWords>();
    let units = env.units();
    let (low, high) = (units.number(*STAR_POINTS.start(), 0..=0), units.number(*STAR_POINTS.end(), 0..=0));
    Alert::new(title, words.range_integer.fill(&[("low", low.as_str()), ("high", high.as_str())]))
}

/// Whether `range`, in the unit its field shows, is `pixels` (0 to an end, in pixels at `ppi`): the bar also reports
/// the ranges of its other fields.
fn is_pixel_range(range: &RangeAlert, pixels: &std::ops::RangeInclusive<f64>, ppi: f64, env: &Env) -> bool {
    let shown = LengthUnits::new(UnitKind::Pixels, range.unit_kind.unwrap_or(UnitKind::Pixels), ppi);
    let end = env.units().length_scale(shown).map(|scale| pixels.end() * scale);
    *range.range.start() == *pixels.start() && end.is_some_and(|end| (range.range.end() - end).abs() <= end * 1e-9)
}

/// The shared bar reports the clamped range, even if the value was already at the limit.
fn bar_range_alert(kind: ShapeKind, range: RangeAlert, ppi: f64, env: &Env) -> Alert<'static> {
    let is_geometry = match kind {
        ShapeKind::Rectangle | ShapeKind::RoundedRectangle | ShapeKind::Triangle => is_pixel_range(&range, &RADIUS_RANGE, ppi, env),
        ShapeKind::Line => is_pixel_range(&range, &LINE_WEIGHT_RANGE, ppi, env),
        ShapeKind::Polygon | ShapeKind::Star => range.whole,
        _ => false,
    };
    if is_geometry { Alert::range(range_title(kind), &star_range(kind, range), env) } else { Alert::range(tl!("PhotoCraft"), &range, env) }
}

/// The title of the alert for a geometry field typed outside its range.
fn range_title(kind: ShapeKind) -> String {
    match kind {
        ShapeKind::Polygon | ShapeKind::Star => tl!("Sides"),
        ShapeKind::Line => tl!("Weight"),
        _ => tl!("Radius"),
    }
    .to_owned()
}

/// The paint a chip's Color Picker request edits, with the colour it starts from when the layer has none.
fn paint_dialog_target<C>(which: ShapePaint, fg: C, bg: C) -> Option<(crate::shape_fill_ui::Paint, C)> {
    match which {
        ShapePaint::Fill => Some((crate::shape_fill_ui::Paint::Fill, fg)),
        ShapePaint::Stroke => Some((crate::shape_fill_ui::Paint::Stroke, bg)),
        _ => None,
    }
}

/// Stores the bar's Radius `r` for `kind` and returns the edit for the selected shape, if any. The Triangle
/// tool's Radius is the next triangle's own (#13355) and never edits the active shape; the Rectangle's sets the
/// selected rectangle's four radii when the bar targets one (`rect_target`).
fn corner_radius_change(o: &mut crate::state::ToolOptions, kind: ShapeKind, rect_target: bool, r: f64) -> Option<Value> {
    let r = r as f32;
    if kind == ShapeKind::Triangle {
        o.triangle_corner_radius = r;
        return None;
    }
    o.corner_radius = r;
    let rf = f64::from(r);
    rect_target.then(|| json!({"radii": [rf, rf, rf, rf]}))
}

/// The Line tool's W and H range in pixels, as the reference's Shape W/H (#19759).
const LINE_SIZE_RANGE: std::ops::RangeInclusive<f64> = 1.0..=300_000.0;

/// The value a W or H field's event proposes, as [`proposal`] reads the bar's events.
fn number_proposal(event: &EditEvent<Option<f64>>) -> Option<f64> {
    match event {
        EditEvent::Update { value, .. } => *value,
        EditEvent::Commit { after, .. } | EditEvent::Set { after, .. } => *after,
        EditEvent::Cancel { before: Some(Mixed::Same(value)), .. } => *value,
        _ => None,
    }
}

/// A field of the Line tool's bar, or of the Path Selection and Direct Selection bars, that shows its length in a unit
/// typed into it (#28400). The unit lasts until the app closes:
/// whether it outlives a restart was not measured, so it is not saved with the tool options.
#[derive(Clone, Copy)]
enum LineField {
    Weight,
    W,
    H,
    PathW,
    PathH,
}

impl LineField {
    fn id(self) -> egui::Id {
        egui::Id::unique(match self {
            LineField::Weight => "line-weight-unit",
            LineField::W => "line-w-unit",
            LineField::H => "line-h-unit",
            LineField::PathW => "path-selection-w-unit",
            LineField::PathH => "path-selection-h-unit",
        })
    }

    /// The unit the field shows; pixels until another one is typed.
    fn unit(self, ctx: &egui::Context) -> UnitKind {
        ctx.data(|data| data.get_temp(self.id())).unwrap_or(UnitKind::Pixels)
    }

    /// Shows the field in `unit` from now on.
    fn keep(self, ctx: &egui::Context, unit: UnitKind) {
        ctx.data_mut(|data| data.insert_temp(self.id(), unit));
    }
}

/// Whether a field may show its length in `unit`: the units of the bar's units menus.
fn is_bar_unit(unit: UnitKind) -> bool {
    matches!(unit, UnitKind::Pixels | UnitKind::Inches | UnitKind::Centimetres | UnitKind::Millimetres | UnitKind::Points | UnitKind::Picas)
}

/// What the Line tool's W and H fields report for the bar to answer with an alert.
#[derive(Default)]
struct LineSizeAlerts {
    out_of_range: Option<RangeAlert>,
    invalid_entry: Option<RangeAlert>,
}

/// The Line tool's W, link and H fields (#13250; nothing for another tool): the active line's length and thickness in its own
/// rotated frame, 0 px with no live line. A typed W or H resizes the line along or across itself
/// (`shape.edit {transform}`, one "Scale Paths" step per gesture); the tool's own Weight and
/// arrowhead settings for the next line stay as they are. What the link does was not measured: it
/// shows off and changes nothing. Each takes 1 to 300000 px, decimals kept (#19759); a typed value past that
/// becomes the closest end, and its range alert comes back for the bar to show. Enter over an emptied W takes the
/// smallest length with no alert (#28401), which a line whose arrowheads need more refuses like a typed 1; an emptied H,
/// not measured, keeps the thickness. Text the fields cannot read
/// (`100.5` under a decimal comma, `50%`) keeps the number it begins with, or the old size, and comes back as an
/// invalid entry (#28395). A length typed in another unit converts at `ppi`, and a live line's field shows that unit
/// from then on when it is one of the bar's units and the line took the size (#28400).
fn line_size_fields(app: &mut PhotocraftApp, ui: &mut egui::Ui, tool: Tool, target: Option<&SelectedShape>, ppi: f64) -> LineSizeAlerts {
    if tool != Tool::Line {
        return LineSizeAlerts::default();
    }
    let live = target.and_then(|s| s.live.as_ref().map(|l| (s.doc, s.layer, l.clone())));
    let size = live.as_ref().and_then(|(_, _, l)| photocraft_engine::vector_cmds::line_frame_size(l));
    let (w, h) = size.unwrap_or((0.0, 0.0));
    let shown_in = |ui: &egui::Ui, which: LineField| if size.is_some() { which.unit(ui.ctx()) } else { UnitKind::Pixels };
    Divider::vertical().show(ui);
    let unit = shown_in(ui, LineField::W);
    let edited = live.as_ref().map(|(doc, layer, _)| (*doc, *layer));
    let (w_events, w_range, w_invalid, w_unit, w_emptied) = size_field(ui, "line-w", edited, tl!("W:"), w, unit, ppi);
    let _ = craft::ui::text::link_toggle(Label::from(tl!("Maintain aspect ratio").to_owned()), Bind::given(false)).show(ui);
    let unit = shown_in(ui, LineField::H);
    let (h_events, h_range, h_invalid, h_unit, _) = size_field(ui, "line-h", edited, tl!("H:"), h, unit, ppi);
    let alerts = LineSizeAlerts { out_of_range: w_range.or(h_range), invalid_entry: w_invalid.or(h_invalid) };
    let (Some((doc, layer, live)), Some((w, h))) = (live, size) else { return alerts };
    for (axis, events, which, typed_unit) in [("w", w_events, LineField::W, w_unit), ("h", h_events, LineField::H, h_unit)] {
        // A refused size leaves the field in the unit it had.
        let (mut refused, mut applied) = (false, false);
        for event in &events {
            let committed = matches!(event, EditEvent::Commit { .. } | EditEvent::Set { .. });
            let smallest = (axis == "w" && w_emptied && committed).then_some(*LINE_SIZE_RANGE.start());
            let Some(value) = number_proposal(event).or(smallest) else { continue };
            let (length, thickness) = if axis == "w" { (value, h) } else { (w, value) };
            // A zero, negative or non-finite value is not a size: no edit, and neither is a cleared one, except for
            // the smallest W above. A size under the
            // line's minimum is no edit either, and says why.
            let Some(m) = photocraft_engine::vector_cmds::line_frame_scale(&live, length, thickness) else {
                if let Some(message) = line_size_limit(&live, length, thickness) {
                    app.ui.status = message;
                    app.ui.status_error = true;
                }
                refused = true;
                continue;
            };
            if m == photocraft_geom::Affine::IDENTITY {
                continue;
            }
            let key = crate::history_keys::coalesce(&format!("line-size-{doc:?}-{}-{axis}", layer.0), event);
            if let Err(e) = app.run("shape.edit", json!({"layer": layer.0, "transform": m.m, "coalesce": key})) {
                app.ui.status = e;
                app.ui.status_error = true;
                refused = true;
            }
            applied = true;
            break;
        }
        if let Some(unit) = typed_unit.filter(|_| !refused) {
            which.keep(ui.ctx(), unit);
        }
        // The first value applied changes the line: later events of this pass would scale from stale sizes.
        if applied {
            return alerts;
        }
    }
    alerts
}

/// What a [`size_field`] returns: its events, range alert, invalid-entry alert, typed bar unit and whether it was emptied.
type SizeFieldOut = (craft::behavior::EditEvents<Option<f64>>, Option<RangeAlert>, Option<RangeAlert>, Option<UnitKind>, bool);

/// A W or H field of the options bar: `caption` with a scrubbing label, `value` in pixels, shown in `unit`, 1 to
/// 300000 px. A value being typed is dropped when `edited`, the layer it is for, changes. Returns this pass's
/// edits, the range alert of a value typed past the range, the alert of text it cannot read (#28395) and the bar unit typed into it (#28400), and whether Enter was pressed over an emptied field (#28401).
fn size_field(
    ui: &mut egui::Ui,
    key: &str,
    edited: Option<(photocraft_doc::DocId, photocraft_doc::LayerId)>,
    caption: &str,
    value: f64,
    unit: UnitKind,
    ppi: f64,
) -> SizeFieldOut {
    use craft::ui::contract::SideLabel;
    use craft::ui::text::NumberField;

    let caption = Label::from(caption.to_owned());
    Field::new(caption.clone())
        .id_salt(key)
        .side(SideLabel::new().scrub(true))
        .show(ui, |ui, _| {
            let lengths = LengthUnits::new(UnitKind::Pixels, unit, ppi);
            // Two decimals, as the reference shows a line's length (223.61 px); a whole number shows none.
            let decimals = if unit == UnitKind::Pixels { 2 } else { *unit.decimals().end() };
            // A length in another unit converts to pixels, so `1 in` is not text that begins with a 1.
            let codec = craft::behavior::NumberCodec::new(Env::of(ui).units().length_reader(lengths), decimals).keeps_leading_number();
            let shown = NumberField::length(caption.clone(), Bind::given(Some(value)), lengths)
                .range(LINE_SIZE_RANGE)
                .codec(codec)
                // Up/Down step from the value as it is: 12.37 Up gives 13.37 (#19754).
                .step_keeps_decimals()
                // Only the caption scrubs; a drag on the field selects its text (#16814).
                .label_scrub_only()
                // Typing and Up/Down change only the text; the size changes when it commits (#19757).
                .applies_on_commit()
                // Only the region's decimal mark reads, and unreadable text is an invalid entry (#28395).
                .strict_decimal()
                .invalid_entries()
                .edit_target(edited)
                .show(ui);
            let emptied = shown.edit.submitted && shown.emptied.is_some();
            let typed_unit = shown.typed_unit.filter(|typed| is_bar_unit(*typed));
            (shown.edit.events, shown.out_of_range, shown.invalid_entry, typed_unit, emptied)
        })
        .inner
        .unwrap_or_default()
}

/// The box of a shape layer's outline, `[x0, y0, x1, y1]`: a curve counts, a handle that reaches past it does not.
fn shape_box(app: &PhotocraftApp, layer: photocraft_doc::LayerId) -> Option<[f64; 4]> {
    crate::dialogs::shape_dialog::outline_box(shape_path(app, layer)?).map(|b| [b.x0, b.y0, b.x1, b.y1])
}

/// The path of the shape layer `layer`.
fn shape_path(app: &PhotocraftApp, layer: photocraft_doc::LayerId) -> Option<&photocraft_doc::Path> {
    match &app.session.active()?.doc.layer(layer)?.content {
        LayerContent::Shape(sh) => Some(&sh.path),
        _ => None,
    }
}

/// How a shape layer's path lists the knots of the outline its live settings draw: a flip or a quarter turn keeps a
/// rounded rectangle live but maps its knots in place, so the path may start at another knot or run the other way round.
#[derive(Clone, Copy)]
struct KnotOrder {
    /// The drawn knot the layer's path lists first.
    start: usize,
    reversed: bool,
    /// The number of knots, above 0.
    count: usize,
}

impl KnotOrder {
    /// The drawn outline's index of the layer path's knot `i`.
    fn drawn(self, i: usize) -> usize {
        let i = i % self.count;
        (if self.reversed { self.start + self.count - i } else { self.start + i }) % self.count
    }

    /// Moves the anchors and the segment picked on the layer's path to where the same points are in the drawn outline.
    fn renumber(self, selection: &mut crate::direct_select::DirectSelection) {
        for [_, knot] in &mut selection.anchors {
            *knot = self.drawn(*knot);
        }
        // A segment is named by the knot it leaves, which is its other end on a path running the other way round.
        if let Some([_, knot]) = &mut selection.segment {
            *knot = self.drawn(*knot + usize::from(self.reversed));
        }
    }
}

/// Whether the layer's path is the closed outline `live`, a rounded rectangle, draws: how it lists the knots, with the
/// drawn path. Their coordinates may differ by rounding: a move shifts each by itself, and a PSD stores the path's points
/// as fractions of the canvas. The fill rule doesn't change the outline, and the first component always combines, so
/// neither counts.
fn draws_its_path(app: &PhotocraftApp, layer: photocraft_doc::LayerId, live: &photocraft_doc::LiveShape) -> Option<(KnotOrder, photocraft_doc::Path)> {
    let path = shape_path(app, layer).filter(|path| !path.inverted)?;
    let drawn = photocraft_vector::shapes::live_path(live);
    let ([a], [b]) = (drawn.subpaths.as_slice(), path.subpaths.as_slice()) else { return None };
    let count = a.knots.len();
    if !b.closed || b.knots.len() != count {
        return None;
    }
    let near = |p: photocraft_geom::Point, q: photocraft_geom::Point| (p.x - q.x).abs() < 0.01 && (p.y - q.y).abs() < 0.01;
    // As drawn first, then from each other knot, then backwards.
    let order = [false, true].into_iter().flat_map(|reversed| (0..count).map(move |start| KnotOrder { start, reversed, count })).find(|order| {
        b.knots.iter().enumerate().all(|(i, knot)| {
            a.knots.get(order.drawn(i)).is_some_and(|d| {
                // Running the other way round, a knot's handles swap.
                let (in_ctrl, out_ctrl) = if order.reversed { (d.out_ctrl, d.in_ctrl) } else { (d.in_ctrl, d.out_ctrl) };
                knot.smooth == d.smooth && near(knot.anchor, d.anchor) && near(knot.in_ctrl, in_ctrl) && near(knot.out_ctrl, out_ctrl)
            })
        })
    })?;
    Some((order, drawn))
}

/// Per subpath and knot, whether the segment leaving the knot is straight. Its length is the number of anchors; corners
/// that meet or part change it, and with it what each anchor's index names.
fn straight_segments(path: &photocraft_doc::Path) -> Vec<Vec<bool>> {
    path.subpaths
        .iter()
        .map(|s| s.knots.iter().zip(s.knots.iter().cycle().skip(1)).map(|(a, b)| a.out_ctrl == a.anchor && b.in_ctrl == b.anchor).collect())
        .collect()
}

/// Whether `layer` is locked against shape edits: Lock All or Lock Image Pixels, its own or a group's.
fn shape_locked(app: &PhotocraftApp, layer: photocraft_doc::LayerId) -> bool {
    app.session.active().is_some_and(|st| {
        let locks = st.doc.effective_locks(layer);
        locks.all || locks.pixels
    })
}

/// The transform that gives box `bb` the width `w` (`axis` "w") or the height (`axis` "h") `value`, the other side
/// kept, scaled from the box's top-left corner (the reference point Properties' Transform scales W and H from).
/// `None` for a value that is not a size (not finite, zero or negative), a box with no extent on that axis, or no
/// change.
pub(crate) fn box_axis_scale(bb: [f64; 4], axis: &str, value: f64) -> Option<[f64; 6]> {
    if !value.is_finite() || value <= 0.0 {
        return None;
    }
    let extent = if axis == "w" { bb[2] - bb[0] } else { bb[3] - bb[1] };
    if !extent.is_finite() || extent <= 1e-9 {
        return None;
    }
    let k = value / extent;
    let (sx, sy) = if axis == "w" { (k, 1.0) } else { (1.0, k) };
    let m = [sx, 0.0, 0.0, sy, bb[0] - sx * bb[0], bb[1] - sy * bb[1]];
    (m.iter().all(|v| v.is_finite()) && m != [1.0, 0.0, 0.0, 1.0, 0.0, 0.0]).then_some(m)
}

/// Whether `shape.edit {transform: m}` keeps `live` a live shape: a diagonal arrow scaled unevenly does not.
fn scale_keeps_live(live: &photocraft_doc::LiveShape, m: [f64; 6]) -> bool {
    let mut probe = photocraft_doc::ShapeLayer { live: Some(live.clone()), ..Default::default() };
    photocraft_engine::vector_cmds::transform_shape(&mut probe, &photocraft_geom::Affine { m });
    probe.live.is_some()
}

/// Runs `edit`, a `shape.edit` that resizes `layer`, and keeps what is picked for `tool`, Path Selection's components or
/// Direct Selection's anchors, unless corners that met or parted renumber the anchors. For an edit that redraws the path
/// from new live settings, `redraws` is what [`draws_its_path`] found before it: the redrawn path lists its knots as
/// drawn, so the picked indices follow their points there.
fn resize_keeping_picked(
    app: &mut PhotocraftApp,
    tool: Tool,
    layer: photocraft_doc::LayerId,
    edit: Value,
    redraws: Option<(KnotOrder, photocraft_doc::Path)>,
) -> Result<(), String> {
    use crate::direct_select::PathRef;

    let resized = PathRef::Layer(layer.0);
    if !crate::direct_select::still_valid(app, &app.ui.direct_selection) {
        return app.run("shape.edit", edit).map(|_| ());
    }
    // Anchors picked with Convert Point hold for Direct Selection too: from here on they are this tool's.
    app.ui.direct_selection.owner = crate::direct_select::Owner::current(app);
    let picked_here = app.ui.direct_selection.target == Some(resized);
    let before = shape_path(app, layer).cloned();
    let run = |app: &mut PhotocraftApp| app.run("shape.edit", edit);
    let applied = if tool == Tool::PathSelection && picked_here {
        crate::path_components::run_move(app, resized, run)
    } else {
        crate::path_components::run_keeping_selection(app, run)
    };
    if picked_here {
        let after = shape_path(app, layer);
        // A refused or unchanged edit leaves the path, and its numbering, as it was.
        let was = match &redraws {
            Some((order, drawn)) if after != before.as_ref() => {
                order.renumber(&mut app.ui.direct_selection);
                Some(drawn)
            }
            _ => before.as_ref(),
        };
        if was.map(straight_segments) != shape_path(app, layer).map(straight_segments) {
            crate::path_components::deselect_components(app);
        }
    }
    applied
}

/// The Path Selection and Direct Selection bars' W, link and H for the selected live shape (#22745): the size of the
/// shape's box. A typed W or H scales the shape from the box's top-left corner (`shape.edit`, one step per
/// gesture), as the Line tool's W and H do (#13250). What the link does was not measured: it shows off and changes
/// nothing, as the Line tool's. Each takes 1 to 300000 px; a value past that becomes the closest end and the range
/// alert shows. A field keeps showing a unit of the bar's menus typed into it, as the Line tool's (#28400). On Path
/// Selection's bar nothing is drawn for a shape layer that is not a live shape (not measured: no W and H, as before). Direct Selection keeps the cells there: moving one anchor turns a live shape into a plain path
/// (#33507).
/// Returns whether the cells were drawn.
pub(crate) fn path_selection_size_fields(app: &mut PhotocraftApp, ui: &mut egui::Ui, tool: Tool) -> bool {
    let Some(target) = selected_shape(&app.session).filter(|s| s.live.is_some() || tool == Tool::DirectSelection) else { return false };
    let Some(bb) = shape_box(app, target.layer) else { return false };
    let (w, h) = (bb[2] - bb[0], bb[3] - bb[1]);
    Divider::vertical().show(ui);
    // A locked shape can't be scaled (`shape.edit` refuses it): greyed, as the appearance controls before them. Nor can a
    // diagonal arrow without losing its arrow settings: W or H alone scales it unevenly, which skews its head, so
    // `shape.edit` would leave a plain path. Greyed too, still showing its size.
    // So is an inverted path: the box is that of its hole.
    let fixed = shape_locked(app, target.layer) || shape_path(app, target.layer).is_some_and(|path| path.inverted);
    // Each side by itself: a flat path has a width to scale and no height.
    let sizable = |axis: &str, extent: f64| {
        !fixed && box_axis_scale(bb, axis, 2.0 * extent).is_some_and(|m| target.live.as_ref().is_none_or(|live| scale_keeps_live(live, m)))
    };
    let (w_on, h_on) = (sizable("w", w), sizable("h", h));
    let ppi = app.session.active().map_or(72.0, |st| f64::from(st.doc.resolution_dpi));
    let edited = Some((target.doc, target.layer));
    let unit = LineField::PathW.unit(ui.ctx());
    let (w_events, w_range, w_invalid, w_unit, _) = ui.add_enabled_ui(w_on, |ui| size_field(ui, "path-selection-w", edited, tl!("W:"), w, unit, ppi)).inner;
    ui.add_enabled_ui(w_on || h_on, |ui| {
        let _ = craft::ui::text::link_toggle(Label::from(tl!("Maintain aspect ratio").to_owned()), Bind::given(false)).show(ui);
    });
    let unit = LineField::PathH.unit(ui.ctx());
    let (h_events, h_range, h_invalid, h_unit, _) = ui.add_enabled_ui(h_on, |ui| size_field(ui, "path-selection-h", edited, tl!("H:"), h, unit, ppi)).inner;
    if let Some(entry) = w_invalid.or(h_invalid) {
        crate::option_cells::invalid_entry_alert(app, ui, &entry);
    }
    if let Some(alert) = w_range.or(h_range) {
        crate::option_cells::range_alert(app, ui, &alert);
    }
    for (axis, events, which, typed_unit) in [("w", w_events, LineField::PathW, w_unit), ("h", h_events, LineField::PathH, h_unit)] {
        // A refused size leaves the field in the unit it had.
        let (mut refused, mut applied) = (false, false);
        for event in &events {
            let Some(value) = number_proposal(event) else { continue };
            let Some(m) = box_axis_scale(bb, axis, value) else { continue };
            // The fields are live for an arrow line that takes a scale; this size may still be too small for its head.
            if target.live.as_ref().is_some_and(|live| !scale_keeps_live(live, m)) {
                app.ui.status = tl!("This size is too small for the line's arrowheads.").into();
                app.ui.status_error = true;
                refused = true;
                continue;
            }
            let key = crate::history_keys::coalesce(&format!("path-selection-size-{:?}-{}-{axis}", target.doc, target.layer.0), event);
            // A rounded rectangle takes its new box, as from Properties: a transform would stretch its corners. One whose
            // path no longer is what its live settings draw (stretched before) is scaled as it is.
            let rounded = match &target.live {
                Some(live @ photocraft_doc::LiveShape::Rect { rect, radii }) if radii.iter().any(|r| *r > 0.0) => {
                    draws_its_path(app, target.layer, live).map(|redraws| (*rect, redraws))
                }
                _ => None,
            };
            let (edit, redraws) = match rounded {
                Some(([x, y, rw, rh], redraws)) => {
                    // A live rect may have a negative side, which extends left of or up from its origin.
                    let (new_w, new_h) = if axis == "w" { (value, rh.abs()) } else { (rw.abs(), value) };
                    let mut edit = json!({"layer": target.layer.0, "rect": [x.min(x + rw), y.min(y + rh), new_w, new_h], "coalesce": key});
                    // A redrawn path has the default fill rule: keep the layer's.
                    if shape_path(app, target.layer).is_some_and(|path| path.fill_rule == photocraft_doc::FillRule::EvenOdd) {
                        edit["fillRule"] = json!("evenodd");
                    }
                    (edit, Some(redraws))
                }
                None => (json!({"layer": target.layer.0, "transform": m, "coalesce": key}), None),
            };
            if let Err(e) = resize_keeping_picked(app, tool, target.layer, edit, redraws) {
                app.ui.status = e;
                app.ui.status_error = true;
                refused = true;
            }
            applied = true;
            break;
        }
        if let Some(unit) = typed_unit.filter(|_| !refused) {
            which.keep(ui.ctx(), unit);
        }
        // The first value applied changes the shape: later events of this pass would scale from a stale box.
        if applied {
            break;
        }
    }
    true
}

/// Keeps the unit the bar's stroke width or Radius was switched to, from its units menu or a typed length (#16812).
fn keep_length_units(app: &mut PhotocraftApp, out: &craft::draw::ui::shape::ShapeBarOutput) {
    if let Some(unit) = out.stroke_width_unit {
        app.ui.tool_options.shape_stroke_width_unit = unit;
    }
    if let Some(unit) = out.radius_unit {
        app.ui.tool_options.shape_radius_unit = unit;
    }
}

/// Why a live line can't be resized to `length` (W) by `thickness` (H): the size is positive and
/// finite but under [`line_frame_min_size`](photocraft_engine::vector_cmds::line_frame_min_size), the
/// smallest an arrowhead line keeps its live controls at. `None` when the size is not a size or is not
/// too small.
pub(crate) fn line_size_limit(live: &photocraft_doc::LiveShape, length: f64, thickness: f64) -> Option<String> {
    let valid = |v: f64| v.is_finite() && v > 0.0;
    if !valid(length) || !valid(thickness) {
        return None;
    }
    let (min_w, min_h) = photocraft_engine::vector_cmds::line_frame_min_size(live)?;
    (length < min_w || thickness < min_h).then(|| {
        crate::i18n::fmt(
            tl!("A line with arrowheads can't be shorter than {w} px or thinner than {h} px."),
            &[("w", &format!("{:.2}", (min_w * 100.0).ceil() / 100.0)), ("h", &format!("{:.2}", (min_h * 100.0).ceil() / 100.0))],
        )
    })
}

pub(crate) fn options_bar(app: &mut PhotocraftApp, ui: &mut egui::Ui, tool: Tool, paint: bool) {
    // Path mode edits only the next outline: an active shape layer is not the target.
    let target = if paint { selected_shape(&app.session) } else { None };
    let Some(kind) = kind_of(tool, target.as_ref()) else { return };
    // Fill and Stroke edit the selected shape layer too (#3347), and still set the next shape's.
    // The tool's own colours (#6695): the foreground and background are not the next shape's paint.
    let o = &app.ui.tool_options;
    let (fg, bg) = (o.shape_fill_color, o.shape_stroke_color);
    let (fill, stroke) = shown_paints(o, target.as_ref());
    let width = stroke.as_ref().map_or(0.0, |s| s.width);
    let has_stroke = stroke.is_some();
    // The Rectangle tool's Radius is the next rectangle's (#13338); the active shape is edited only from the
    // selection tools, whose Radius is its own.
    let rect_target = matches!(tool, Tool::PathSelection | Tool::DirectSelection)
        && matches!(target.as_ref().and_then(|s| s.live.as_ref()), Some(photocraft_doc::LiveShape::Rect { .. }));
    let settings = tool_settings(o, kind, target.as_ref().and_then(|s| s.live.as_ref()), rect_target);
    let style = stroke.as_ref().map_or_else(|| o.shape_stroke.clone(), StrokeOptions::from);
    let locked = target.as_ref().is_some_and(|s| shape_locked(app, s.layer));
    let appearance = craft::draw::ui::shape::ShapeAppearance::new(paint_of(fill.as_ref()), paint_of(stroke.as_ref().map(|s| &s.paint)), f64::from(width))
        .stroke_style(StrokeStyle::from(&style))
        .locked(locked);
    let ppi = app.session.active().map_or(72.0, |st| f64::from(st.doc.resolution_dpi));
    let sampled = [ShapePaint::Fill, ShapePaint::Stroke].into_iter().find_map(|p| crate::screen_picker::take(app, ("shape-bar", p)).map(|c| (p, c)));
    let recent_colors: Vec<craft::theme::Srgba> =
        crate::paint_picker::recent_colors(&app.session).into_iter().map(|c| srgba([c[0], c[1], c[2], 1.0])).collect();
    // A gradient preset's Foreground / Background stops still take the foreground and background
    // colours, as in Photoshop; only solid paint uses the tool's own colours (#6695).
    let (session_fg, session_bg) = (app.session.tools.foreground, app.session.tools.background);
    let groups = ShapeGradients::groups_of(&app.session.presets().gradients, session_fg, session_bg);
    let gradients = ShapeGradients { groups, current: &app.session.presets().gradient, recent: &mut app.ui.recent_gradients, fg: session_fg, bg: session_bg };
    let current = [fill.clone(), stroke.as_ref().map(|s| s.paint.clone())];
    let cmyk_document = app.session.active().is_some_and(|st| st.doc.mode == photocraft_doc::ColorMode::Cmyk);
    let mut library =
        ChipLibrary::new(&recent_colors, &app.session.presets().swatches, &mut app.ui.paint_folders, gradients, &mut app.ui.shape_gradient_state, current);
    // The stroke width and the Radius each show their own unit (#16812); the values stay in pixels.
    let units = (app.ui.tool_options.shape_stroke_width_unit, app.ui.tool_options.shape_radius_unit);
    let out = ShapeBar::new(kind, &settings, &appearance, ppi)
        .length_units(units.0, units.1)
        .weight_unit(LineField::Weight.unit(ui.ctx()))
        .paint(paint)
        .fallbacks(srgba(fg), srgba(bg))
        .sampled(sampled)
        .stroke_open(Bind::bound(&mut app.ui.shape_stroke_open))
        .chips(|which, chip, chip_ui| decorate_chip(chip, which, &mut library, chip_ui))
        .show(ui);
    let (fill_gradient, stroke_gradient) = (library.gradient(ShapePaint::Fill), library.gradient(ShapePaint::Stroke));
    let inks = library.inks(cmyk_document);
    keep_length_units(app, &out);
    if let Some(unit) = out.weight_unit {
        LineField::Weight.keep(ui.ctx(), unit);
    }
    let line_size = line_size_fields(app, ui, tool, target.as_ref(), ppi);
    tool_extras(app, ui, tool);

    let mut recent: Option<[f32; 3]> = None;
    let mut remembered: Vec<Fill> = Vec::new();
    let mut star_points_alert = false;
    for event in &out.events {
        if matches!(event, EditEvent::Begin { .. }) {
            remember_origin(
                app,
                "photocraft.shape-options-gesture",
                event,
                target.as_ref(),
                begin_slot(event, slot_of),
                begin_field(event, paint_field),
                Some(tool_defaults_of(&app.ui.tool_options)),
            );
            continue;
        }
        if matches!(event, EditEvent::Commit { .. } | EditEvent::Set { .. }) {
            let _ = take_origin(app, "photocraft.shape-options-gesture", event);
        }
        if matches!(event, EditEvent::Cancel { .. })
            && restore_origin(app, "photocraft.shape-options-gesture", event, proposal(event).and_then(slot_of), proposal(event).and_then(paint_field))
        {
            continue;
        }
        if matches!(event, EditEvent::Update { .. }) {
            record_preview_slot(app, "photocraft.shape-options-gesture", event, proposal(event).and_then(slot_of), proposal(event).and_then(paint_field));
        }
        let Some(change) = proposal(event) else { continue };
        if matches!(event, EditEvent::Cancel { .. }) && already_shown(change, kind, &appearance, &settings) {
            continue;
        }
        let committed = !matches!(event, EditEvent::Update { .. } | EditEvent::Cancel { .. });
        let mut edit: Option<Value> = None;
        let mut applied = true;
        let mut picked: Option<(bool, PaintChange)> = None;
        match change {
            ShapeChange::Fill(p) => {
                if let Some(pc) = paint_change(p, &fill_gradient) {
                    applied = apply_tool_paint(app, false, &pc, inks[0].filter(|_| committed));
                    edit = Some(paint_edit(false, &pc, width, inks[0].filter(|_| committed)));
                    picked = Some((false, pc));
                }
            }
            ShapeChange::Stroke { paint: p, .. } => {
                if let Some(pc) = paint_change(p, &stroke_gradient) {
                    applied = apply_tool_paint(app, true, &pc, inks[1].filter(|_| committed));
                    edit = Some(paint_edit(true, &pc, width, inks[1].filter(|_| committed)));
                    picked = Some((true, pc));
                }
            }
            ShapeChange::FillOn(on) => {
                app.ui.tool_options.shape_fill = *on;
                let o = &app.ui.tool_options;
                edit = Some(json!({"fill": if *on { o.shape_fill_gradient.as_ref().map_or_else(|| json!(fg), paint_param) } else { Value::Null }}));
            }
            ShapeChange::StrokeWidth(w) => {
                let w = *w as f32;
                app.ui.tool_options.stroke_width = w;
                // A 0 px "change" (an arrow step clamped at the minimum) must not add a stroke.
                if has_stroke || w > 0.0 {
                    let mut p = json!({"width": w});
                    if !has_stroke {
                        p["color"] = app.ui.tool_options.shape_stroke_gradient.as_ref().map_or_else(|| json!(bg), paint_param);
                    }
                    edit = Some(json!({"stroke": p}));
                }
            }
            ShapeChange::StrokeStyle { style, width: enabled, .. } => {
                let options = StrokeOptions::from_style(style);
                let mut p = options.params();
                if let Some(w) = enabled {
                    p["width"] = json!(w);
                }
                if !has_stroke {
                    p["color"] = app.ui.tool_options.shape_stroke_gradient.as_ref().map_or_else(|| json!(bg), paint_param);
                }
                app.ui.tool_options.shape_stroke = options;
                app.ui.tool_options.stroke_width = enabled_stroke_width(app.ui.tool_options.stroke_width);
                edit = Some(json!({"stroke": p}));
            }
            ShapeChange::CornerRadius(r) => edit = corner_radius_change(&mut app.ui.tool_options, kind, rect_target, *r),
            ShapeChange::Radii(r) => {
                app.ui.tool_options.corner_radius = r[0] as f32;
                if rect_target {
                    edit = Some(json!({"radii": r}));
                }
            }
            ShapeChange::Sides(n) if kind == ShapeKind::Star => star_points_alert |= set_star_points(app, *n, settings.sides, committed),
            ShapeChange::Sides(n) => app.ui.tool_options.polygon_sides = *n,
            ShapeChange::Weight(w) => app.ui.tool_options.line_weight = *w as f32,
            _ => {}
        }
        if let (Some(p), Some(s)) = (edit, &target) {
            applied &= edit_selected(app, s, p, field_of(change), event);
        }
        // A swatch picked in a Fill/Stroke popover joins the Recently Used Colors once it was applied.
        if applied && committed {
            match picked {
                Some((_, PaintChange::Color(c))) => recent = Some([c[0], c[1], c[2]]),
                Some((_, PaintChange::Gradient(g))) => remembered.push(g),
                _ => {}
            }
        }
    }
    if let Some(rgb) = recent {
        crate::paint_picker::remember(app, rgb);
    }
    for g in &remembered {
        shape_gradient::remember_recent(&mut app.ui.recent_gradients, g);
    }
    if let Some((which, _request)) = out.pick_color {
        // The dialog starts from the layer's own paint, so the chip's request is not needed.
        let Some((which, fallback)) = paint_dialog_target(which, fg, bg) else { return };
        crate::shape_fill_ui::open_paint(app, which, target.as_ref().map(|s| s.layer), true, fallback);
    }
    if let Some((which, gesture)) = out.screen_pick {
        crate::screen_picker::hold(app, ui.ctx(), ("shape-bar", which), gesture);
    }
    if let Some(entry) = out.invalid_entry.or(line_size.invalid_entry) {
        crate::option_cells::invalid_entry_alert(app, ui, &entry);
    }
    if let Some(sides) = &out.emptied {
        // Emptied Sides keep their number, and the alert says the previous value is back (#28397).
        let alert = Alert::invalid_entry(range_title(kind), sides, &Env::of(ui));
        let _ = crate::dialogs::alerts::show(app, alert);
    }
    let alert = match out.out_of_range.or(line_size.out_of_range) {
        Some(range) => Some(bar_range_alert(kind, range, ppi, &Env::of(ui))),
        None => star_points_alert.then(|| star_points_range_alert(range_title(kind), &Env::of(ui))),
    };
    if let Some(alert) = alert {
        // An `Err` is the alert that was not opened because one is already up.
        let _ = app.framework.dialogs.open_unless_open(HostedAlert::new(alert));
    }
    if tool == Tool::CustomShape {
        crate::preset_panels::shape_picker(app, ui);
    }
}

/// The value a chip event proposes: like [`proposal`], for the paint a `PaintChip` reports.
fn paint_proposal(event: &EditEvent<Paint>) -> Option<&Paint> {
    match event {
        EditEvent::Update { value, .. } => Some(value),
        EditEvent::Commit { after, .. } | EditEvent::Set { after, .. } => Some(after),
        EditEvent::Cancel { before: Some(Mixed::Same(value)), .. } => Some(value),
        _ => None,
    }
}

/// The fill and stroke the bar shows: the selected shape layer's, or with none the tool defaults the
/// next shape is painted with.
fn shown_paints(o: &crate::state::ToolOptions, target: Option<&SelectedShape>) -> (Option<Fill>, Option<photocraft_doc::ShapeStroke>) {
    match target {
        Some(s) => (s.fill.clone(), s.stroke.clone()),
        None => {
            let fill = o.shape_fill_gradient.clone().unwrap_or_else(|| solid(o.shape_fill_color));
            let stroke = o.shape_stroke_gradient.clone().unwrap_or_else(|| solid(o.shape_stroke_color));
            (o.shape_fill.then_some(fill), (o.stroke_width > 0.0).then(|| o.shape_stroke.stroke(o.stroke_width, stroke)))
        }
    }
}

/// The selected shape layer's path size (W, H), as the Pen bar shows it when no shape is being drawn.
pub(crate) fn selected_shape_size(session: &photocraft_engine::Session) -> Option<(f64, f64)> {
    let st = session.active()?;
    let LayerContent::Shape(sh) = &st.doc.layer(st.active_layer?)?.content else { return None };
    crate::vector_ui::outline_bounds(&sh.path).map(|b| (b.width(), b.height()))
}

/// The Pen family's Shape-mode stroke width and stroke type cells (#12907), in the Shape tools' unit
/// (#16812, #16814). Like the swatches they set the next Pen shape's stroke and, with a shape layer
/// selected, show and edit its stroke (#26846).
pub(crate) fn pen_stroke_cells(app: &mut PhotocraftApp, ui: &mut egui::Ui, ppi: f64) {
    let target = selected_shape(&app.session);
    let o = &app.ui.tool_options;
    let bg = o.shape_stroke_color;
    let (_, stroke) = shown_paints(o, target.as_ref());
    let has_stroke = stroke.is_some();
    let width = stroke.as_ref().map_or(0.0, |s| s.width);
    let style = stroke.as_ref().map_or_else(|| o.shape_stroke.clone(), StrokeOptions::from);
    let look = ShapeAppearance::new(Paint::None, Paint::None, f64::from(width)).stroke_style((&style).into());
    let unit = o.shape_stroke_width_unit;
    let out = StrokeCells::new(&look, ppi).corners(true).bar_field().length_unit(unit).stroke_open(Bind::bound(&mut app.ui.shape_stroke_open)).show(ui);
    if let Some(unit) = out.unit {
        app.ui.tool_options.shape_stroke_width_unit = unit;
    }
    for event in &out.events {
        if matches!(event, EditEvent::Begin { .. }) {
            remember_origin(
                app,
                "photocraft.pen-stroke-cells-gesture",
                event,
                target.as_ref(),
                begin_slot(event, slot_of),
                begin_field(event, paint_field),
                Some(tool_defaults_of(&app.ui.tool_options)),
            );
            continue;
        }
        if matches!(event, EditEvent::Commit { .. } | EditEvent::Set { .. }) {
            let _ = take_origin(app, "photocraft.pen-stroke-cells-gesture", event);
        }
        if matches!(event, EditEvent::Cancel { .. })
            && restore_origin(app, "photocraft.pen-stroke-cells-gesture", event, Some(true), proposal(event).and_then(paint_field))
        {
            continue;
        }
        if matches!(event, EditEvent::Update { .. }) {
            record_preview_slot(app, "photocraft.pen-stroke-cells-gesture", event, proposal(event).and_then(slot_of), proposal(event).and_then(paint_field));
        }
        let Some(change) = proposal(event) else { continue };
        // A cancelled gesture restoring what the cells already show reached no edit: run nothing.
        if matches!(event, EditEvent::Cancel { .. }) && already_shown(change, ShapeKind::Custom, &look, &ShapeToolSettings::default()) {
            continue;
        }
        let stroke_param = |p: &mut Value| {
            if !has_stroke {
                p["color"] = app.ui.tool_options.shape_stroke_gradient.as_ref().map_or_else(|| json!(bg), paint_param);
            }
        };
        let (edit, new_width, new_style) = match change {
            ShapeChange::StrokeWidth(w) => {
                // A 0 px "change" (an arrow step clamped at the minimum) must not add a stroke.
                let edit = (has_stroke || *w > 0.0).then(|| {
                    let mut p = json!({"width": w});
                    stroke_param(&mut p);
                    json!({"stroke": p})
                });
                (edit, Some(*w as f32), None)
            }
            ShapeChange::StrokeStyle { style, width: enabled, .. } => {
                let options = StrokeOptions::from_style(style);
                let mut p = options.params();
                if let Some(w) = enabled {
                    p["width"] = json!(w);
                }
                stroke_param(&mut p);
                (Some(json!({"stroke": p})), enabled.map(|w| w as f32), Some(options))
            }
            _ => continue,
        };
        // The next shape's stroke changes only when the selected layer took the edit (a locked
        // layer refuses it), as the full Color Picker does. With a layer selected the bar shows the
        // layer's stroke, so only a committed value reaches the next shape: a running gesture's
        // steps and a cancel's restore (the layer's width) leave the next shape's stroke alone.
        let committed = !matches!(event, EditEvent::Update { .. } | EditEvent::Cancel { .. });
        let applied = match (edit, &target) {
            (Some(p), Some(s)) => edit_selected(app, s, p, field_of(change), event),
            _ => true,
        };
        if applied && (target.is_none() || committed) {
            let o = &mut app.ui.tool_options;
            if let Some(w) = new_width {
                o.stroke_width = w;
            }
            if let Some(style) = new_style {
                o.shape_stroke = style;
            }
        }
    }
    if let Some(alert) = out.out_of_range {
        crate::option_cells::range_alert(app, ui, &alert);
    }
}

/// The Pen family's Shape-mode Fill and Stroke swatches (#12907): the shape tools' chips with the
/// same popups (Recently Used Colors, the Swatches list, the Gradient tab and Color Picker…),
/// under the reference's "Fill:" and "Stroke:" labels. A pick writes the tool's shape fill and
/// stroke defaults — the paints `vector_ui::shapes` gives the next Pen shape. With a shape layer
/// selected the swatches show its paints and a pick edits it too, as the Shape tools' bar does
/// (#26846, measured).
///
/// With `edits_shape` off they show the tool's own paints, for a bar whose target is not the selected shape.
pub(crate) fn pen_paint_swatches(app: &mut PhotocraftApp, ui: &mut egui::Ui, edits_shape: bool) {
    let target = selected_shape(&app.session).filter(|_| edits_shape);
    let o = &app.ui.tool_options;
    let (fg, bg) = (o.shape_fill_color, o.shape_stroke_color);
    let (fill, stroke) = shown_paints(o, target.as_ref());
    let width = stroke.as_ref().map_or(0.0, |s| s.width);
    let style = stroke.as_ref().map_or_else(|| o.shape_stroke.clone(), StrokeOptions::from);
    let appearance = ShapeAppearance::new(paint_of(fill.as_ref()), paint_of(stroke.as_ref().map(|s| &s.paint)), f64::from(width)).stroke_style((&style).into());
    let sampled = [ShapePaint::Fill, ShapePaint::Stroke].into_iter().find_map(|p| crate::screen_picker::take(app, ("pen-bar", p)).map(|c| (p, c)));
    let recent_colors: Vec<craft::theme::Srgba> =
        crate::paint_picker::recent_colors(&app.session).into_iter().map(|c| srgba([c[0], c[1], c[2], 1.0])).collect();
    // A gradient preset's Foreground / Background stops still take the foreground and background
    // colours, as in Photoshop; only solid paint uses the tool's own colours (#6695).
    let (session_fg, session_bg) = (app.session.tools.foreground, app.session.tools.background);
    let groups = ShapeGradients::groups_of(&app.session.presets().gradients, session_fg, session_bg);
    let gradients = ShapeGradients { groups, current: &app.session.presets().gradient, recent: &mut app.ui.recent_gradients, fg: session_fg, bg: session_bg };
    let current = [fill.clone(), stroke.as_ref().map(|s| s.paint.clone())];
    let cmyk_document = app.session.active().is_some_and(|st| st.doc.mode == photocraft_doc::ColorMode::Cmyk);
    let mut library =
        ChipLibrary::new(&recent_colors, &app.session.presets().swatches, &mut app.ui.paint_folders, gradients, &mut app.ui.shape_gradient_state, current);
    let words = Env::of(ui).words::<ShapeWords>();
    // The Field's label is the control's accessible name, so the swatches answer to the
    // reference's "Fill:" and "Stroke:"; inside, the chips keep the shape tools' names and tips.
    let fill_out = Field::new(Label::from(tl!("Fill:").to_owned())).id_salt("pen-fill").show(ui, |ui, _| {
        let mut chip = PaintChip::new(words.fill_color.clone(), Bind::given(appearance.fill.clone()), srgba(fg)).tooltip(words.set_fill_type.clone());
        if let Some((_, color)) = sampled.filter(|(target, _)| *target == ShapePaint::Fill) {
            chip = chip.sampled(color);
        }
        decorate_chip(chip, ShapePaint::Fill, &mut library, ui)
    });
    let stroke_out = Field::new(Label::from(tl!("Stroke:").to_owned())).id_salt("pen-stroke").show(ui, |ui, _| {
        let mut chip = PaintChip::new(words.stroke_color.clone(), Bind::given(appearance.stroke.clone()), srgba(bg)).tooltip(words.set_stroke_type.clone());
        if let Some((_, color)) = sampled.filter(|(target, _)| *target == ShapePaint::Stroke) {
            chip = chip.sampled(color);
        }
        decorate_chip(chip, ShapePaint::Stroke, &mut library, ui)
    });
    let (fill_gradient, stroke_gradient) = (library.gradient(ShapePaint::Fill), library.gradient(ShapePaint::Stroke));
    let mut recent: Option<[f32; 3]> = None;
    let mut remembered: Vec<Fill> = Vec::new();
    let inks = library.inks(cmyk_document);
    for (is_stroke, gradient, out) in [(false, fill_gradient, fill_out.inner), (true, stroke_gradient, stroke_out.inner)] {
        let Some(out) = out else { continue };
        let which = if is_stroke { ShapePaint::Stroke } else { ShapePaint::Fill };
        let shown = if is_stroke { &appearance.stroke } else { &appearance.fill };
        let prefix = if is_stroke { "photocraft.pen-paint-stroke-gesture" } else { "photocraft.pen-paint-fill-gesture" };
        for event in &out.edit.events {
            if matches!(event, EditEvent::Begin { .. }) {
                remember_origin(
                    app,
                    prefix,
                    event,
                    target.as_ref(),
                    Some(is_stroke),
                    Some(if is_stroke { "stroke" } else { "fill" }),
                    Some(tool_defaults_of(&app.ui.tool_options)),
                );
                continue;
            }
            if matches!(event, EditEvent::Commit { .. } | EditEvent::Set { .. }) {
                let _ = take_origin(app, prefix, event);
            }
            if matches!(event, EditEvent::Cancel { .. }) && restore_origin(app, prefix, event, Some(is_stroke), Some(if is_stroke { "stroke" } else { "fill" }))
            {
                continue;
            }
            if matches!(event, EditEvent::Update { .. }) {
                record_preview_slot(
                    app,
                    prefix,
                    event,
                    paint_proposal(event).map(|_| is_stroke),
                    paint_proposal(event).map(|_| if is_stroke { "stroke" } else { "fill" }),
                );
            }
            let Some(paint) = paint_proposal(event) else { continue };
            // A cancelled gesture restoring what the chip already shows reached no edit: run nothing.
            if matches!(event, EditEvent::Cancel { .. }) && shown == paint {
                continue;
            }
            let Some(change) = paint_change(paint, &gradient) else { continue };
            let committed = !matches!(event, EditEvent::Update { .. } | EditEvent::Cancel { .. });
            let original = inks[usize::from(is_stroke)].filter(|_| committed);
            // The selected layer first: the next shape's paint changes only when the layer took
            // the edit (a locked layer refuses it), as the full Color Picker does, and with a layer
            // selected only on a committed pick, as in the stroke cells.
            let field = if is_stroke { "stroke" } else { "fill" };
            let edited = target.as_ref().is_none_or(|s| edit_selected(app, s, paint_edit(is_stroke, &change, width, original), field, event));
            let applied = edited && ((target.is_some() && !committed) || apply_tool_paint(app, is_stroke, &change, original));
            if applied && committed {
                match &change {
                    PaintChange::Color(c) => recent = Some([c[0], c[1], c[2]]),
                    PaintChange::Gradient(g) => remembered.push(g.clone()),
                    PaintChange::None => {}
                }
            }
        }
        if let Some(gesture) = out.screen_pick {
            crate::screen_picker::hold(app, ui.ctx(), ("pen-bar", which), gesture);
        }
        if out.pick_color.is_some() {
            // The full Color Picker starts from the selected layer's paint, else the tool's.
            if let Some((which, fallback)) = paint_dialog_target(which, fg, bg) {
                crate::shape_fill_ui::open_paint(app, which, target.as_ref().map(|s| s.layer), true, fallback);
            }
        }
    }
    if let Some(rgb) = recent {
        crate::paint_picker::remember(app, rgb);
    }
    for g in &remembered {
        shape_gradient::remember_recent(&mut app.ui.recent_gradients, g);
    }
}

/// Tool-bar paint changes affect the next shape; Properties edits the selected shape instead.
/// The tool keeps its own colours: the foreground and background colours are left alone (#6695).
#[cfg(test)]
pub(crate) fn set_tool_paint(app: &mut PhotocraftApp, stroke: bool, change: PaintChange) -> Result<(), String> {
    set_tool_paint_with_inks(app, stroke, change, None)
}

pub(crate) fn set_tool_paint_with_inks(app: &mut PhotocraftApp, stroke: bool, change: PaintChange, inks: Option<[f32; 4]>) -> Result<(), String> {
    // A colour takes the place of a gradient; No Color keeps it for when the paint comes back.
    let o = &mut app.ui.tool_options;
    let gradient = if stroke { &mut o.shape_stroke_gradient } else { &mut o.shape_fill_gradient };
    match &change {
        PaintChange::Gradient(g) => *gradient = Some(g.clone()),
        PaintChange::Color(_) => *gradient = None,
        PaintChange::None => {}
    }
    if let PaintChange::Color(color) = change {
        let o = &mut app.ui.tool_options;
        if stroke {
            (o.shape_stroke_color, o.shape_stroke_cmyk) = (color, inks);
        } else {
            (o.shape_fill_color, o.shape_fill_cmyk) = (color, inks);
        }
    }
    if stroke {
        app.ui.tool_options.stroke_width = if change == PaintChange::None { 0.0 } else { enabled_stroke_width(app.ui.tool_options.stroke_width) };
    } else {
        app.ui.tool_options.shape_fill = change != PaintChange::None;
    }
    Ok(())
}

#[cfg(test)]
#[path = "rectangle_radius_range_tests.rs"]
mod rectangle_radius_range_tests;

#[cfg(test)]
#[path = "rectangle_radius_target_tests.rs"]
mod rectangle_radius_target_tests;

#[cfg(test)]
#[path = "polygon_sides_alert_tests.rs"]
mod polygon_sides_alert_tests;

#[cfg(test)]
#[path = "line_wh_fields_tests.rs"]
mod line_wh_fields_tests;

#[cfg(test)]
#[path = "../line_tool_typed_unit_tests.rs"]
mod line_tool_typed_unit_tests;

#[cfg(test)]
#[path = "../line_tool_wh_range_tests.rs"]
mod line_tool_wh_range_tests;

#[cfg(test)]
#[path = "../shape_options_bar_invalid_entry_tests.rs"]
mod shape_options_bar_invalid_entry_tests;

#[cfg(test)]
#[path = "../options_bar_empty_field_alert_tests.rs"]
mod options_bar_empty_field_alert_tests;

#[cfg(test)]
#[path = "../shape_fields_arrow_step_decimals_tests.rs"]
mod shape_fields_arrow_step_decimals_tests;

#[cfg(test)]
#[path = "../shape_radius_weight_decimals_tests.rs"]
mod shape_radius_weight_decimals_tests;

#[cfg(test)]
#[path = "star_points_field_tests.rs"]
mod star_points_field_tests;

#[cfg(test)]
#[path = "polygon_corner_radius_field_tests.rs"]
mod polygon_corner_radius_field_tests;

#[cfg(test)]
#[path = "triangle_radius_own_tests.rs"]
mod triangle_radius_own_tests;

#[cfg(test)]
#[path = "shape_cancel_tests.rs"]
mod shape_cancel_tests;
