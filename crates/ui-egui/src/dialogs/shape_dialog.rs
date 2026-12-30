//! Create Rectangle / Ellipse / Triangle / Polygon: a single click (no drag) with a Shape tool opens
//! the framework's `CreateShapeDialog` on the dialog host. Its OK draws the shape with the options
//! bar's fill and stroke, as a drag does. The dialog owns the fields, their validation and the
//! remembered values. While the Quick Mask or an alpha channel is edited, OK paints the shape there instead.

use craft::behavior::kurbo::Point;
use craft::draw::ui::shape_drag::{CreateShapeDialog, CreateShapeOptions, ShapeKind};
use craft::ui::dialog::{DialogId, DialogResult, StackDialog as _};
use craft::ui::patterns::form_dialogs::GuideUnits;

use crate::PhotocraftApp;

/// Opens the creation dialog of `kind` for a click at `at` (document px). `None` for a kind without
/// one (Line, Custom Shape) or a click that is not a point.
pub(crate) fn open(app: &mut PhotocraftApp, kind: ShapeKind, at: Point) -> Option<DialogId> {
    if !CreateShapeDialog::supports(kind) || !(at.x.is_finite() && at.y.is_finite()) {
        return None;
    }
    let ur = &app.session.prefs().units_and_rulers;
    let ruler = crate::sizing::pref_unit(ur.rulers);
    let points = ur.point_size.per_inch();
    let (dpi, size) = app
        .session
        .active()
        .map_or((72.0, [1.0, 1.0]), |d| (f64::from(d.doc.resolution_dpi.max(1.0)), [f64::from(d.doc.size.width), f64::from(d.doc.size.height)]));
    let o = &app.ui.tool_options;
    // Create Triangle starts from the Triangle tool's own radius (#13355).
    let radius = f64::from(if kind == ShapeKind::Triangle { o.triangle_corner_radius } else { o.corner_radius }.max(0.0));
    let sides = o.polygon_sides.clamp(3, 100);
    let units = GuideUnits::new(ruler, size[0], size[1], dpi).points_per_inch(points);
    // The options bar has no star ratio: a polygon opens as a plain polygon.
    let mut options = CreateShapeOptions::initial(kind, at).units(units).tool(radius, sides, 1.0);
    if kind == ShapeKind::Ellipse {
        options = ellipse_prefill(app, options);
    }
    if kind == ShapeKind::Triangle {
        options = triangle_prefill(app, options);
    }
    // Create Rectangle opens at 100 × 100 px with From Center off every time, whatever the last OK was, and its Width
    // takes 0, which creates nothing (#13339). Its radii still start from the options bar's Radius (not measured).
    if kind == ShapeKind::Rectangle {
        options = options.recalled().zero_width();
    }
    let mut dialog = if kind == ShapeKind::Polygon { polygon_dialog(app, options) } else { CreateShapeDialog::new(options) };
    // Create Ellipse shows the tool's From Center (#13233), over a remembered one too.
    if kind == ShapeKind::Ellipse {
        dialog.set_json_field(app.ctx(), "fromCenter", app.ui.tool_options.ellipse_gear.from_center.into()).ok()?;
    }
    // Create Ellipse's size alerts carry the dialog's own title, "Create Ellipse", as the reference's do (#13230, #33982).
    // The other kinds' alerts weren't measured and keep the app's name.
    let dialog = if kind == ShapeKind::Ellipse { dialog } else { dialog.alert_title(tl!("PhotoCraft")) };
    Some(app.framework.dialogs.open(dialog))
}

/// Create Ellipse opens as Photoshop's does (#13229): with the active ellipse layer's size, or 100 × 100 with a pixel
/// layer active or none, whatever the last OK was. Its From Center is the tool's ([`open`]).
/// Another shape layer active wasn't measured and keeps the remembered size.
fn ellipse_prefill(app: &PhotocraftApp, mut options: CreateShapeOptions) -> CreateShapeOptions {
    use photocraft_doc::{LayerContent, LiveShape};

    let active = app.session.active().and_then(|st| st.active_layer.and_then(|id| st.doc.layer(id)));
    match active.map(|l| &l.content) {
        Some(LayerContent::Shape(shape)) => match shape.live {
            Some(LiveShape::Ellipse { rect: [_, _, w, h] }) if w.abs() >= 1.0 && h.abs() >= 1.0 => options.size = (w.abs(), h.abs()),
            _ => return options,
        },
        _ => options.size = (100.0, 100.0),
    }
    options.recalled()
}

/// Apply both converted sizes to a disposable candidate. A refused conversion or setter leaves
/// the original SDK recall intact, rather than losing the dialog or leaking a Width-only change.
fn polygon_dialog(app: &PhotocraftApp, options: CreateShapeOptions) -> CreateShapeDialog {
    let prefilled = || {
        let (width, height) = polygon_size(app)?;
        let units = options.units?;
        let width = units.from_pixels(width, units.ruler, units.width_px)?;
        let height = units.from_pixels(height, units.ruler, units.height_px)?;
        let mut dialog = CreateShapeDialog::new(options);
        // Each setter recalls SDK memory first, so only dimensions are replaced (#13310).
        dialog.set_json_field(app.ctx(), "width", serde_json::json!(width)).ok()?;
        dialog.set_json_field(app.ctx(), "height", serde_json::json!(height)).ok()?;
        Some(dialog)
    };
    prefilled().unwrap_or_else(|| CreateShapeDialog::new(options))
}

/// Only live polygons prefill from their path box, which excludes raster/stroke expansion.
/// Other shape kinds retain their existing recall; pixel layers and no selection start at 100 px.
fn polygon_size(app: &PhotocraftApp) -> Option<(f64, f64)> {
    use photocraft_doc::{LayerContent, LiveShape};

    let active = app.session.active().and_then(|st| st.active_layer.and_then(|id| st.doc.layer(id)));
    let shape = match active.map(|layer| &layer.content) {
        None | Some(LayerContent::Raster(_)) => return Some((100.0, 100.0)),
        Some(LayerContent::Shape(shape)) => shape,
        _ => return None,
    };
    if !matches!(shape.live, Some(LiveShape::Polygon { .. })) {
        return None;
    }
    let size = polygon_outline_size(&shape.path);
    Some(size.filter(|(w, h)| CreateShapeOptions::SIZE.contains(w) && CreateShapeOptions::SIZE.contains(h)).unwrap_or((100.0, 100.0)))
}

/// The exact strokeless bounds of the stored cubic segments, not their control hull.
fn polygon_outline_size(path: &photocraft_doc::Path) -> Option<(f64, f64)> {
    if path.inverted {
        return None;
    }
    outline_box(path).map(|rect| (rect.width(), rect.height()))
}

/// The box of the path's cubic segments, not of their control points; `None` with no segment or one that is not finite.
pub(crate) fn outline_box(path: &photocraft_doc::Path) -> Option<craft::behavior::kurbo::Rect> {
    use craft::behavior::kurbo::{CubicBez, Rect, Shape};

    let mut bounds: Option<Rect> = None;
    for [a, b, c, d] in path.subpaths.iter().flat_map(photocraft_doc::Subpath::segments) {
        if [a, b, c, d].iter().any(|p| !p.x.is_finite() || !p.y.is_finite()) {
            return None;
        }
        let point = |p: photocraft_geom::Point| Point::new(p.x, p.y);
        let segment = CubicBez::new(point(a), point(b), point(c), point(d)).bounding_box();
        if !segment.is_finite() {
            return None;
        }
        bounds = Some(bounds.map_or(segment, |bounds| bounds.union(segment)));
    }
    bounds
}

/// Create Triangle opens on the active triangle's outline dimensions or the standard size (#13357).
/// A different shape keeps the dialog's remembered values.
fn triangle_prefill(app: &PhotocraftApp, mut options: CreateShapeOptions) -> CreateShapeOptions {
    use photocraft_doc::{LayerContent, LiveShape};

    let active = app.session.active().and_then(|state| state.active_layer.and_then(|id| state.doc.layer(id)));
    if let Some(LayerContent::Shape(shape)) = active.map(|layer| &layer.content) {
        if !matches!(shape.live, Some(LiveShape::Triangle { .. })) {
            return options;
        }
        if let Some(bounds) = crate::vector_ui::outline_bounds(&shape.path) {
            let range = CreateShapeOptions::SIZE;
            let fit = |size: f64| size.clamp(*range.start(), *range.end());
            options.size = (fit(bounds.width()), fit(bounds.height()));
        }
    }
    options.recalled()
}

/// Whether a click at `at` (document px) with the Rectangle tool in Shape mode lies inside the active live
/// rectangle's outline: the click leaves the shape alone and opens no dialog (#13340). Rounded corners use
/// the outline, not the box.
pub(crate) fn click_inside_active_rectangle(app: &PhotocraftApp, kind: ShapeKind, at: [f64; 2]) -> bool {
    use photocraft_doc::{LayerContent, LiveShape};

    if kind != ShapeKind::Rectangle || crate::vector_ui::drawing_mode(app) != craft::draw::ui::VectorMode::Shape {
        return false;
    }
    let Some(layer) = app.session.active().and_then(|st| st.active_layer.and_then(|id| st.doc.layer(id))) else { return false };
    let LayerContent::Shape(shape) = &layer.content else { return false };
    let Some(LiveShape::Rect { rect: [x, y, w, h], radii }) = shape.live else { return false };
    let (left, top) = (x.min(x + w), y.min(y + h));
    let (right, bottom) = (x.max(x + w), y.max(y + h));
    let [px, py] = at;
    if !((left..=right).contains(&px) && (top..=bottom).contains(&py)) {
        return false;
    }
    let (l, r, t, b) = (px - left, right - px, py - top, bottom - py);
    [(l, t), (r, t), (r, b), (l, b)]
        .into_iter()
        .zip(photocraft_vector::shapes::clamp_radii(w.abs(), h.abs(), radii))
        .all(|((dx, dy), radius)| dx >= radius || dy >= radius || (radius - dx).hypot(radius - dy) <= radius)
}

/// Whether a click at `at` (document px) with the Ellipse tool in Shape mode lies inside the active live ellipse: the
/// click leaves the shape alone (#13231); its bounding box corners outside the ellipse still open Create Ellipse.
pub(crate) fn click_inside_active_ellipse(app: &PhotocraftApp, kind: ShapeKind, at: [f64; 2]) -> bool {
    use photocraft_doc::{LayerContent, LiveShape};

    if kind != ShapeKind::Ellipse || crate::vector_ui::drawing_mode(app) != craft::draw::ui::VectorMode::Shape {
        return false;
    }
    let Some(layer) = app.session.active().and_then(|st| st.active_layer.and_then(|id| st.doc.layer(id))) else { return false };
    let LayerContent::Shape(shape) = &layer.content else { return false };
    let Some(LiveShape::Ellipse { rect: [x, y, w, h] }) = shape.live else { return false };
    let (dx, dy) = ((at[0] - (x + w / 2.0)) / (w / 2.0), (at[1] - (y + h / 2.0)) / (h / 2.0));
    dx.hypot(dy) <= 1.0
}

/// Opens the alert of a size typed past its range or of text that is no number, once, then draws the shape of a
/// Create Shape dialog that finished OK this pass.
pub(crate) fn take(app: &mut PhotocraftApp, _ctx: &egui::Context) {
    if let Some(alert) = app.framework.dialogs.get_mut::<CreateShapeDialog>().and_then(CreateShapeDialog::take_range_alert) {
        let _ = super::alerts::show(app, alert);
    }
    let Some(DialogResult::Ok(shape)) = app.framework.dialogs.take::<CreateShapeDialog>() else { return };
    // Create Rectangle's Width 0: OK closes the dialog and creates nothing (#13339).
    if shape.empty {
        return;
    }

    match crate::vector_ui::create_geometry(app, &shape.geometry, shape.kind, crate::vector_ui::tool_history_name(shape.kind)) {
        Ok(_) => {
            if let craft::draw::geometry::shape::ShapeGeometry::Triangle { corner_radius, .. } = shape.geometry {
                app.ui.tool_options.triangle_corner_radius = corner_radius as f32;
            }
            // OK with From Center on turns the Ellipse tool's own on; the Rectangle's stays (#13233, measured).
            if shape.kind == ShapeKind::Ellipse && shape.from_center {
                app.ui.tool_options.ellipse_gear.from_center = true;
            }
        }
        Err(error) => {
            app.ui.status = error;
            app.ui.status_error = true;
        }
    }
}

#[cfg(test)]
mod create_rectangle_defaults_tests;

#[cfg(test)]
mod tests;

#[cfg(test)]
#[path = "shape_dialog/create_ellipse_prefill_tests.rs"]
mod create_ellipse_prefill_tests;

#[cfg(test)]
#[path = "shape_dialog/create_ellipse_range_alert_tests.rs"]
mod create_ellipse_range_alert_tests;

#[cfg(test)]
#[path = "shape_dialog/create_polygon_fields_tests.rs"]
mod create_polygon_fields_tests;

#[cfg(test)]
#[path = "shape_dialog/create_triangle_fields_tests.rs"]
mod create_triangle_fields_tests;
