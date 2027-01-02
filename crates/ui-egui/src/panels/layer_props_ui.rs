//! Properties panel for pixel (and other bounded) layers, Photoshop 2026 style: a Transform section
//! (W/H/X/Y of the layer content, or with Path Selection of the selected path components' box, editable), Align and
//! Distribute, the kind's sections and Quick Actions. Edits dispatch `edit.transform`, `layer.translate`,
//! `path.transform` (the selected components), `layer.align.*` and selection commands.

use craft::behavior::geometry::quad::BoxState;
use craft::behavior::kurbo::{Point, Rect, Size};
use craft::behavior::{ColumnWidth, EditEvent, EditEvents, IconId, Mixed, RulerUnits, Ticks};
use craft::draw::ui::{SizeUnit, TransformField, TransformFields, TransformGroups, TransformRow, TransformSource};
use craft::ui::buttons::{Button, IconButton};
use craft::ui::canvas::{CanvasRulers, RulerText};
use craft::ui::contract::{Bind, Entry, MemoKey, MemoProps, MemoView, Props as _, Show as _, ShowContainer as _, Sizing};
use craft::ui::form::Field;
use craft::ui::layout_components::{Grid, Row};
use craft::ui::pickers::Select;
use craft::ui::runtime::commands::CommandRef;
use craft::ui::runtime::env::UnitKind;
use craft::ui::sections::Section;
use photocraft_doc::{Layer, LayerContent, LayerId, LiveShape};
use photocraft_engine::prefs::Unit;
use photocraft_geom::Interpolation;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::prefs::unit_kind;

/// The panel width, in points, from which Quick Actions take two columns.
const TWO_COLUMNS_FROM: f32 = 360.0;
/// Quick Actions in two columns that share the width.
const TWO_COLUMNS: &[ColumnWidth] = &[ColumnWidth::fill(1.0), ColumnWidth::fill(1.0)];
/// Quick Actions in one column.
const ONE_COLUMN: &[ColumnWidth] = &[ColumnWidth::fill(1.0)];

/// `edit.transform` params that scale the content box `b` = [x0, y0, x1, y1] to `w` x `h`, keeping
/// the top-left corner (Photoshop's Properties W/H fields), or `layer.translate` params for X/Y.
/// `tol` is the smallest change, in px, that counts as an edit (see [`edit_tolerance`]).
pub fn transform_params(layer: u64, b: [f64; 4], w: Option<f64>, h: Option<f64>, linked: bool, tol: f64) -> Option<Value> {
    let [nw, nh] = new_size(b, w, h, linked, tol, 1.0)?;
    let (x0, y0) = (b[0], b[1]);
    let quad = [[x0, y0], [x0 + nw, y0], [x0 + nw, y0 + nh], [x0, y0 + nh]];
    Some(json!({"layer": layer, "rect": b, "quad": quad}))
}

/// [`transform_params`] for a measured text box. The scale goes as a matrix about the top-left corner: the corners of a
/// large box at a fraction of a pixel would leave a tiny skew in the text's own matrix, which then has no measured box.
/// A side that follows the other through the link keeps the ratio, also under a pixel.
fn text_box_params(layer: u64, b: [f64; 4], w: Option<f64>, h: Option<f64>, linked: bool, tol: f64) -> Option<Value> {
    let [nw, nh] = new_size(b, w, h, linked, tol, 0.0)?;
    let (sx, sy) = (nw / (b[2] - b[0]), nh / (b[3] - b[1]));
    Some(json!({"layer": layer, "rect": b, "matrix": [sx, 0.0, 0.0, sy, b[0] * (1.0 - sx), b[1] * (1.0 - sy)]}))
}

/// The width and height that typing `w` or `h` gives the box `b`; `None` when neither differs from the box's by `tol`.
/// With `linked`, the other side follows by the same factor and is held to `least_follower` px.
fn new_size(b: [f64; 4], w: Option<f64>, h: Option<f64>, linked: bool, tol: f64, least_follower: f64) -> Option<[f64; 2]> {
    // Keep the transform geometry in f64. Rounding the linked W/H ratio and
    // quad corners to f32 can introduce a tiny anisotropic scale, which makes
    // a diagonal live ArrowLine lose its editable parameters after resizing.
    let (bw, bh) = (b[2] - b[0], b[3] - b[1]);
    if !bw.is_finite() || !bh.is_finite() || bw <= 0.0 || bh <= 0.0 {
        return None;
    }
    // Only a dimension the user typed is held to the 1 px minimum; an unedited one keeps its own (maybe subpixel) size.
    let (mut nw, mut nh) = (w.map_or(bw, |v| v.max(1.0)), h.map_or(bh, |v| v.max(1.0)));
    if linked {
        if w.is_some() {
            nh = (nw * bh / bw).max(least_follower);
        } else if h.is_some() {
            nw = (nh * bw / bh).max(least_follower);
        }
    }
    if (nw - bw).abs() < tol && (nh - bh).abs() < tol {
        return None;
    }
    Some([nw, nh])
}

/// Half the last decimal a field shows in `unit`, in that unit. At least `least` decimals count: the pixel field shows
/// none, yet a shape 400.25 px wide typed as 400 is an edit.
fn half_step(unit: Unit, least: usize) -> f64 {
    let decimals = (*unit_kind(unit).decimals().end()).max(least);
    0.5 / 10f64.powi(decimals as i32)
}

/// The smallest W/H change, in px, that counts as an edit. A pixel frame is whole pixels: under
/// half a pixel is noise. A shape's path is fractional and is scaled to exactly the typed size,
/// so anything past the field's own rounding (half its last shown decimal) is an edit: 400.25 px
/// typed as 400 applies, while focusing and leaving the field (which re-reads its rounded text)
/// doesn't. `step_px` is the field's [`half_step`], in px. The
/// millionth over it covers only the float error of a value right on the half step: the next value the field
/// can show may be barely more than half a step away.
/// A text box is fractional and scaled to the typed size, too.
fn edit_tolerance(layer: &Layer, text_box: bool, step_px: f64) -> f64 {
    match &layer.content {
        LayerContent::Text(_) if text_box => (step_px * (1.0 + 1e-6)).min(0.5),
        LayerContent::Shape(sh) if !sh.path.inverted => (step_px * (1.0 + 1e-6)).min(0.5),
        _ => 0.5,
    }
}

/// An outline no wider or higher than this, in px, is flat: the points computed along a straight curve miss its line
/// by a rounding error, which is no size to scale from.
pub(crate) const FLAT: f64 = 1e-6;

/// The box the Transform fields show and edit, [x0, y0, x1, y1]: the layer's pixel frame `px`,
/// or for a shape its outline, without the handles that reach past the curve (#33438) and without
/// the pixels its stroke adds around it; W/H then scale the path to exactly the typed size.
pub(crate) fn frame(layer: &Layer, px: photocraft_geom::Rect) -> [f64; 4] {
    let path = match &layer.content {
        LayerContent::Shape(sh) if !sh.path.inverted => crate::vector_ui::outline_bounds(&sh.path).filter(|b| b.width() > FLAT && b.height() > FLAT),
        _ => None,
    };
    path.map_or([f64::from(px.x0), f64::from(px.y0), f64::from(px.x1), f64::from(px.y1)], |b| [b.x0, b.y0, b.x1, b.y1])
}

/// A live line's Transform box (#13265): the box before the transform, `length` x `thickness` at
/// the top-left `corner` of the box around the line, and the row the fields read, the same box
/// turned to the line's angle: `from` and `to` ± (thickness / 2)·n, with n the line's normal. So W
/// reads the length, H the thickness (the weight, or a wider arrowhead's width) and the angle
/// the line's; X / Y stay the top-left `corner`. `None` for any other layer or a degenerate line.
pub(crate) fn line_row(layer: &Layer, corner: [f64; 2]) -> Option<(Rect, TransformRow, LiveShape)> {
    let LayerContent::Shape(sh) = &layer.content else { return None };
    if sh.path.inverted {
        return None;
    }
    let live = sh.live.as_ref()?;
    let (from, to) = match live {
        LiveShape::Line { from, to, .. } | LiveShape::ArrowLine { from, to, .. } => (*from, *to),
        _ => return None,
    };
    let (length, thickness) = photocraft_engine::vector_cmds::line_frame_size(live)?;
    if !(thickness.is_finite() && thickness > 0.0 && corner.iter().all(|v| v.is_finite())) {
        return None;
    }
    let (ux, uy) = ((to[0] - from[0]) / length, (to[1] - from[1]) / length);
    let (nx, ny) = (-uy * thickness / 2.0, ux * thickness / 2.0);
    let quad = [
        Point::new(from[0] - nx, from[1] - ny),
        Point::new(to[0] - nx, to[1] - ny),
        Point::new(to[0] + nx, to[1] + ny),
        Point::new(from[0] + nx, from[1] + ny),
    ];
    if quad.iter().any(|p| !p.is_finite()) {
        return None;
    }
    let rect = Rect::new(corner[0], corner[1], corner[0] + length, corner[1] + thickness);
    Some((rect, TransformRow::new(BoxState::new(quad, Point::new(corner[0], corner[1])), 0.0), live.clone()))
}

/// The units menu of the Transform fields, in the reference application's order.
const FIELD_UNITS: [Unit; 6] = [Unit::Pixels, Unit::Inches, Unit::Centimeters, Unit::Millimeters, Unit::Points, Unit::Picas];

/// The units picked from the Transform fields' own menus (#25388): each changes how its one field shows, in every layer
/// and document. They stand over the Units & Rulers unit they were picked under; once that changes, all fields follow
/// it again.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct FieldUnits {
    /// The Units & Rulers unit the picks were made under.
    under: Unit,
    /// The unit picked for W, H, X and Y.
    picked: [Option<Unit>; 4],
}

impl FieldUnits {
    /// The units W, H, X and Y show in while the Units & Rulers unit is `rulers`.
    fn shown(self, rulers: Unit) -> [Unit; 4] {
        if self.under == rulers { self.picked.map(|unit| unit.unwrap_or(rulers)) } else { [rulers; 4] }
    }

    /// Drops the picks once the Units & Rulers unit is no longer the one they were made under, so that going back to
    /// that unit does not bring them back.
    fn follow(&mut self, rulers: Unit) {
        if self.under != rulers {
            *self = Self { under: rulers, picked: [None; 4] };
        }
    }

    /// Takes the pick a field's menu reported.
    fn pick(&mut self, rulers: Unit, (field, kind): (TransformField, UnitKind)) {
        let at = match field {
            TransformField::W => 0,
            TransformField::H => 1,
            TransformField::X => 2,
            TransformField::Y => 3,
            _ => return,
        };
        let Some(unit) = FIELD_UNITS.into_iter().find(|&unit| unit_kind(unit) == kind) else { return };
        self.follow(rulers);
        self.picked[at] = Some(unit);
    }
}

/// The rows of the Transform fields' units menu. None while a transform box is `boxed`: a right-click then opens no menu,
/// not the text one either.
fn field_unit_entries(boxed: bool) -> Vec<Entry<UnitKind>> {
    if boxed {
        return Vec::new();
    }
    let names = [tl!("Pixels"), tl!("Inches"), tl!("Centimeters"), tl!("Millimeters"), tl!("Points"), tl!("Picas")];
    FIELD_UNITS.into_iter().zip(names).map(|(unit, name)| Entry::new(unit_kind(unit), name)).collect()
}

/// The Units & Rulers unit, the document's resolution and the points per inch: what a length shown in
/// the rulers' unit needs.
fn ruler_unit(app: &PhotocraftApp) -> (Unit, f64, f64) {
    let ur = &app.session.prefs().units_and_rulers;
    let dpi = app.session.active().map_or(72.0, |s| f64::from(s.doc.resolution_dpi));
    (ur.rulers, dpi, ur.point_size.per_inch())
}

/// The framework's text for lengths in `unit` along an axis `extent` px long (the 100% of percent).
fn ruler_text(unit: Unit, dpi: f64, ppi: f64, extent: f64) -> RulerText {
    RulerText::new(RulerUnits::new(unit.from_px(1.0, dpi, extent, ppi), Ticks::decimal(unit == Unit::Pixels)), unit_kind(unit))
}

/// The texts of W, H, X and Y, each in its own unit, in a document of `dw` x `dh` px.
fn field_texts([w, h, x, y]: [Unit; 4], dpi: f64, ppi: f64, dw: f64, dh: f64) -> [RulerText; 4] {
    [ruler_text(w, dpi, ppi, dw), ruler_text(h, dpi, ppi, dh), ruler_text(x, dpi, ppi, dw), ruler_text(y, dpi, ppi, dh)]
}

/// The width and height of a row's box.
fn box_size(row: &TransformRow) -> (f64, f64) {
    let q = &row.state.quad;
    ((q[1] - q[0]).hypot(), (q[3] - q[0]).hypot())
}

/// Runs a command; a refusal goes to the status line.
fn run(app: &mut PhotocraftApp, id: &str, params: Value) {
    if let Err(e) = app.run(id, params) {
        app.ui.status = e;
        app.ui.status_error = true;
    }
}

/// The layer's current content frame, read again after an edit of the same pass. For type this frames the painted letters.
pub(crate) fn current_frame(app: &mut PhotocraftApp, id: LayerId) -> Option<[f64; 4]> {
    let doc = app.session.active()?.doc.clone();
    let layer = doc.layer(id)?;
    let surface = layer.surface()?;
    Some(frame(layer, app.layer_frame_bounds(layer, surface)))
}

/// The layer's own box and whether it is measured text. One line of upright point type selected alone has the text box
/// that Free Transform frames (#31504). Other layers, joint selections without a joint box, and busy engines use [`frame`].
fn own_frame(app: &mut PhotocraftApp, layer: &Layer, surface: &photocraft_raster::Surface) -> ([f64; 4], bool) {
    if app.session.active().is_some_and(|st| st.selected_layers().len() == 1)
        && let Some(bb) = point_type_box(app, layer)
    {
        return (bb, true);
    }
    (frame(layer, app.layer_frame_bounds(layer, surface)), false)
}

/// The text box of one line of upright point type, not rounded to pixels. `None` for any other layer: several lines,
/// vertical, paragraph, warped, mirrored, turned and skewed type weren't measured. `None` too while the text engine is busy.
fn point_type_box(app: &PhotocraftApp, layer: &Layer) -> Option<[f64; 4]> {
    let LayerContent::Text(t) = &layer.content else { return None };
    let [a, b, c, d, _, _] = t.transform.m;
    if !(a > 0.0 && d > 0.0 && b == 0.0 && c == 0.0) {
        return None;
    }
    let st = app.session.active_tracked()?;
    let protection = app.session.prefs().type_.missing_glyph_protection();
    // Laying the text out in every pass would be slow: the box is kept until the document or the fonts change.
    let key = (st.source(), st.revision, layer.id.0, photocraft_text::fonts::shared_generation(), protection);
    let memo = egui::Id::unique("pc-properties-point-type-box");
    if let Some((k, shown)) = app.ctx().data(|data| data.get_temp::<PointBox>(memo))
        && k == key
    {
        return shown;
    }
    let Some(shown) = photocraft_engine::transform_cmds::try_point_type_box(&st.doc, layer, protection) else {
        // The font scan ends on its own thread and wakes nobody, and a busy render is short: look again.
        let wait = if photocraft_text::try_shared().is_none() { 0.5 } else { 0.016 };
        craft::ui::runtime::frame::request_repaint_after(app.ctx(), wait);
        return None;
    };
    app.ctx().data_mut(|data| data.insert_temp::<PointBox>(memo, (key, shown)));
    shown
}

/// What [`point_type_box`] keeps: the document state, revision, layer, fonts and glyph protection it was measured at.
type PointBox = ((u64, u64, u64, u64, bool), Option<[f64; 4]>);

/// Half the last of the two decimals a measured text box's fields show: a move this close to a whole pixel is whole.
const WHOLE_MOVE: f64 = 0.005;

/// The X / Y part of a committed edit: a move of the reference point is one `layer.translate`. A measured text box
/// (`text_box`) stands at fractions of a pixel, so a move of it by part of one, which `layer.translate` can't make, is
/// one `edit.transform`, when that moves nothing but the type's own text matrix
/// ([`moves_by_fraction_alone`](photocraft_engine::transform_cmds::moves_by_fraction_alone)). Type with linked layers, a
/// linked mask, a linked pattern's reference point or saved pixels of a missing font keeps the whole-pixel
/// `layer.translate`, which moves them whole, and so does a hidden layer, which it refuses.
fn apply_move(app: &mut PhotocraftApp, layer: &Layer, before: &TransformRow, after: &TransformRow, text_box: bool) {
    let (dx, dy) = (after.state.pivot.x - before.state.pivot.x, after.state.pivot.y - before.state.pivot.y);
    if !dx.is_finite() || !dy.is_finite() {
        return;
    }
    if text_box
        && [dx, dy].iter().any(|d| (d - d.round()).abs() > WHOLE_MOVE)
        && app.session.active().is_some_and(|st| photocraft_engine::transform_cmds::moves_by_fraction_alone(&st.doc, layer.id))
        && photocraft_engine::hidden_target::refusal(&app.session, "layer.translate", &json!({"layer": layer.id.0})).is_none()
    {
        run(app, "edit.transform", json!({"layer": layer.id.0, "matrix": [1.0, 0.0, 0.0, 1.0, dx, dy], "stepName": photocraft_engine::transform_cmds::MOVE}));
        return;
    }
    let (dx, dy) = (dx.round() as i32, dy.round() as i32);
    if dx == 0 && dy == 0 {
        return;
    }
    // `nest`: a move by hand keeps a smart object's pixels, so the fields land on what was typed (#28338).
    let mut params = json!({"layer": layer.id.0, "dx": dx, "dy": dy, "nest": false});
    // A smart object moved here is the reference's one "Free Transform" step (#31368). It is the same move as for any
    // other layer (canvas, linked layers, locks, hidden layers); only the step's name differs. A move that wraps the
    // pattern preview stays "Move".
    if matches!(layer.content, LayerContent::Smart(_)) && !crate::view_cmds::pattern_preview_on(app) {
        params["stepName"] = json!("Free Transform");
    }
    let params = crate::move_ui::pattern_wrap(app, params);
    run(app, "layer.translate", params);
}

/// The live line of layer `id` as it is now, read again after an edit of the same pass.
fn current_line(app: &PhotocraftApp, id: LayerId) -> Option<LiveShape> {
    match &app.session.active()?.doc.layer(id)?.content {
        LayerContent::Shape(sh) => sh.live.clone(),
        _ => None,
    }
}

/// Applies a live line's committed Transform edits (#13265): W and H resize the line in its own
/// rotated frame as the Line tool's W / H do (#13250), `shape.edit {transform}` with
/// [`line_frame_scale`](photocraft_engine::vector_cmds::line_frame_scale), one "Scale Paths" step;
/// X / Y move it. The angle only shows the line's (typed angles were not measured), and a
/// mirrored, zero or non-finite size is no edit.
fn apply_line_transform(app: &mut PhotocraftApp, layer: &Layer, rect: Rect, tol: (f64, f64), events: &EditEvents<TransformRow>) {
    for event in events.iter() {
        let (EditEvent::Commit { before: Mixed::Same(before), after, .. } | EditEvent::Set { before: Mixed::Same(before), after, .. }) = event else {
            continue;
        };
        let (bw, bh) = box_size(before);
        let (aw, ah) = box_size(after);
        let w_changed = (aw - bw).abs() >= tol.0;
        let h_changed = (ah - bh).abs() >= tol.1;
        let parts = after.state.parts(rect, after.skew_v);
        let mirrored = !(parts.w > 0.0 && parts.h > 0.0);
        if (w_changed || h_changed)
            && !mirrored
            && let Some(live) = current_line(app, layer.id)
            && let Some((length, thickness)) = photocraft_engine::vector_cmds::line_frame_size(&live)
        {
            let (to_length, to_thickness) = (if w_changed { aw } else { length }, if h_changed { ah } else { thickness });
            match photocraft_engine::vector_cmds::line_frame_scale(&live, to_length, to_thickness) {
                Some(m) if m != photocraft_geom::Affine::IDENTITY => run(app, "shape.edit", json!({"layer": layer.id.0, "transform": m.m})),
                Some(_) => {}
                // A size under the line's minimum is no edit, and says why.
                None => {
                    if let Some(message) = crate::tools::shape_options::line_size_limit(&live, to_length, to_thickness) {
                        app.ui.status = message;
                        app.ui.status_error = true;
                    }
                }
            }
        }
        apply_move(app, layer, before, after, false);
    }
}

/// The frame a running gesture of the Transform fields began in: whether it is the measured text box, and the
/// tolerances of W and H.
type GestureFrame = (bool, (f64, f64));

/// Applies the edits the Transform fields committed in this pass: a W or H change past `tol` is one
/// `edit.transform`, an X or Y change one move ([`apply_move`]). A commit that left the box where it was
/// (a click with no change, a value the field rounds back to the shown one) changes nothing.
///
/// `text_box`: the fields show the layer's measured text box ([`point_type_box`]), so a size scales from that kind of box.
/// If a fresh measurement is unavailable, the size edit is skipped. Joint selections and an ink fallback scale from
/// the layer's [`current_frame`]. A gesture keeps the kind of box and the tolerances of the pass it began in, whose values
/// it edits: a busy text engine can come free while it runs. `sources` names the field of each event.
fn apply_transform(
    app: &mut PhotocraftApp,
    layer: &Layer,
    linked: bool,
    tol: (f64, f64),
    text_box: bool,
    events: &EditEvents<TransformRow>,
    sources: &[TransformSource],
) {
    // While a transform box is open the section is a read-out ([`transform_section`]): an edit here would change the
    // layer under the box, which holds its own copy, and Done or Cancel would then mix the two.
    if app.ui.transform.is_some() {
        return;
    }
    let gesture = |id| egui::Id::unique(("pc-properties-transform-gesture", id));
    for (at, event) in events.iter().enumerate() {
        let (before, after, (text_box, tol)) = match event {
            EditEvent::Begin { id, .. } => {
                app.ctx().data_mut(|data| data.insert_temp::<GestureFrame>(gesture(*id), (text_box, tol)));
                continue;
            }
            EditEvent::Cancel { id, .. } => {
                app.ctx().data_mut(|data| data.remove_temp::<GestureFrame>(gesture(*id)));
                continue;
            }
            EditEvent::Commit { id, before: Mixed::Same(before), after, .. } => {
                let began = app.ctx().data_mut(|data| data.remove_temp::<GestureFrame>(gesture(*id)));
                (before, after, began.unwrap_or((text_box, tol)))
            }
            EditEvent::Set { before: Mixed::Same(before), after, .. } => (before, after, (text_box, tol)),
            _ => continue,
        };
        let (bw, bh) = box_size(before);
        let (aw, ah) = box_size(after);
        let w_changed = (aw - bw).abs() >= tol.0;
        let h_changed = (ah - bh).abs() >= tol.1;
        if w_changed || h_changed {
            // Linked, the typed side carries the other one along.
            let typed_h = linked && h_changed && sources.get(at) == Some(&TransformSource::Field(TransformField::H));
            let w = (w_changed && !typed_h).then_some(aw);
            let h = (h_changed && !(linked && w.is_some())).then_some(ah);
            let tolerance = match (w, h) {
                (Some(_), None) => tol.0,
                (None, Some(_)) => tol.1,
                _ => tol.0.min(tol.1),
            };
            let bb = if text_box {
                app.session.active().and_then(|st| st.doc.layer(layer.id)).and_then(|now| point_type_box(app, now))
            } else {
                current_frame(app, layer.id)
            };
            let params = if text_box { text_box_params } else { transform_params };
            if let Some(bb) = bb
                && let Some(params) = params(layer.id.0, bb, w, h, linked, tolerance)
            {
                run(app, "edit.transform", params);
            }
        }
        apply_move(app, layer, before, after, text_box);
    }
}

/// Follows the Properties › Transform fields' hold on the keyboard while a transform box is open ([`follow_transform_hold`])
/// and, while it lasts, takes Ctrl/Cmd+A, the digits and Tab for the panel (#25387): no widget has the focus after a click
/// in the fields, so these keys would select all, set an opacity and hide the panels behind the box. Every other key keeps
/// what it does.
pub(crate) fn sync_transform_panel_focus(app: &mut PhotocraftApp, ctx: &egui::Context) {
    use craft::keymap::{Chord, Key, Mods};
    const DIGITS: [Key; 10] = [Key::Num0, Key::Num1, Key::Num2, Key::Num3, Key::Num4, Key::Num5, Key::Num6, Key::Num7, Key::Num8, Key::Num9];
    // Here because it runs in every pass, also while Properties is hidden (#25388).
    app.ui.properties_field_units.follow(app.session.prefs().units_and_rulers.rulers);
    follow_transform_hold(app, ctx);
    let here = app.properties_transform_rect.is_some_and(|(viewport, ..)| viewport == ctx.viewport_id());
    // A capture takes the key from every widget, so none is made while one has the focus or a dialog or popup is open.
    // It lasts until the window's next input and is made again in each pass of the hold.
    if !app.properties_transform_holds_enter || !here || app.dialog_open() || ctx.any_popup_open() || ctx.memory(|m| m.focused()).is_some() {
        return;
    }
    let owner = egui::Id::unique("photocraft-properties-transform-keys");
    for chord in [Chord::new(Mods::CMD, Key::A), Chord::plain(Key::Tab)].into_iter().chain(DIGITS.map(Chord::plain)) {
        craft::ui::runtime::keys::capture(ctx, owner, chord);
    }
    // A key of this pass (Escape cancelling the box, Shift+Tab hiding the panels) can end the hold after the captures
    // above were made, and a capture reaches the window's next input hook. One more pass, which makes none, lets the
    // next key reach the document instead of being withheld by that one. It is asked for only after a key press, so an
    // idle hold repaints nothing. The runtime's own record of the pass's keys is read, not egui's input: the runtime
    // takes a bare Escape and Tab out of egui's input and answers them itself.
    if craft::ui::runtime::keys::keyed(ctx) {
        ctx.request_repaint();
    }
}

/// Keeps track of whether a Properties › Transform field click holds Enter while a transform box
/// is open (#18645). Clicking inside the section's fields keeps Enter in the panel without putting
/// a caret in them; clicking anywhere else, moving keyboard focus outside those fields (also to another
/// window, by a Tab that comes before the Enter in the same batch of events, or by an accessibility click), closing or hiding the panel or ending the transform returns Enter to the transform box.
///
/// It runs in the pass of every viewport that can be pressed (the main window, each panel body, each floating
/// document window): the fields' rect is in the coordinates of the viewport that shows them, so only a press of that
/// viewport can land in it, and a press of any other viewport ends the hold.
fn follow_transform_hold(app: &mut PhotocraftApp, ctx: &egui::Context) {
    // Shift+Tab and Tab hide the panel without a change of the layout.
    let chrome = craft::ui::shell::chrome_state(ctx, egui::ViewportId::ROOT);
    if app.home_screen_up() || app.ui.transform.is_none() || !crate::type_font_preview::panel_shown(app, chrome, "properties") {
        app.properties_transform_rect = None;
        app.properties_transform_holds_enter = false;
        return;
    }
    let Some((viewport, rect, layer)) = app.properties_transform_rect else {
        app.properties_transform_holds_enter = false;
        return;
    };
    let here = ctx.viewport_id() == viewport;
    // On the fields themselves, not on a window or popup drawn over them.
    let on_fields = |at: egui::Pos2| here && rect.expand(1.0).contains(at) && ctx.layer_id_at(at).is_none_or(|top| top == layer);
    if !app.dialog_open()
        && !ctx.any_popup_open()
        && let Some(press) = craft::ui::runtime::pointer::press_state(ctx).press.filter(|p| p.button == craft::behavior::PointerButton::Primary)
    {
        let inside = on_fields(press.origin);
        app.properties_transform_holds_enter = inside;
        if inside && let Some(id) = ctx.memory(|m| m.focused()) {
            ctx.memory_mut(|m| m.surrender_focus(id));
        }
        return;
    }
    // Another button elsewhere, or another window that takes the keyboard (its canvas has no focused widget to tell by).
    let (pressed, at, took_keyboard) =
        ctx.input(|i| (i.pointer.any_pressed(), i.pointer.interact_pos(), i.raw.events.iter().any(|event| matches!(event, egui::Event::WindowFocused(true)))));
    // An accessibility click (a screen reader on the bar's Commit button) has no press and moves no focus: it is a click
    // elsewhere, as the fields take none, so it gives Enter back to the box and is not discarded as the held Enter.
    let activated = ctx.input(|i| {
        i.raw.events.iter().any(|event| matches!(event, egui::Event::AccessKitActionRequest(request) if request.action == egui::accesskit::Action::Click))
    });
    // A Tab moves the focus at the end of its pass, so an Enter that follows it in the same batch of events would still
    // see the hold: the Tab ends it first.
    let tabbed_before_enter = ctx.input(|i| {
        let mut tabbed = false;
        for event in &i.raw.events {
            if let egui::Event::Key { key, pressed: true, modifiers, .. } = event {
                match key {
                    egui::Key::Tab if !modifiers.any() || modifiers.shift_only() => tabbed = true,
                    egui::Key::Enter if tabbed => return true,
                    _ => {}
                }
            }
        }
        false
    });
    if (pressed && !at.is_some_and(on_fields)) || (took_keyboard && !here) || tabbed_before_enter || activated {
        app.properties_transform_holds_enter = false;
    }
    // Each viewport remembers its own focused widget: only the one of the window with the keyboard counts.
    if app.properties_transform_holds_enter
        && ctx.input(|i| i.focused)
        && let Some(id) = ctx.memory(|m| m.focused())
        && !(here && ctx.read_response(id).is_some_and(|r| rect.contains(r.rect.center())))
    {
        app.properties_transform_holds_enter = false;
    }
}

/// The Transform section: X, Y, W and H with the aspect link, in the Units & Rulers unit or the one picked from the
/// field's right-click menu ([`FieldUnits`]). The reference
/// point is the box's top-left corner, so W and H scale from it and X and Y are its position.
///
/// A live line (#13265) shows its own rotated box instead ([`line_row`]): W its length, H its
/// thickness, the angle, and Flip Horizontal / Flip Vertical buttons. Its W and H are not linked
/// (the reference keeps the weight when W changes), so the link shows off for it.
///
/// The edits are the ones the fields report in this pass, applied once after the section has shown. A
/// pass that reruns inside the frame gets no input events, so it applies nothing a second time.
///
/// The section is a memoized view keyed by everything it shows: the layer, its box, the unit, the document's size
/// and resolution, the disclosure, the link and the language. A command that changes none of them (a layer's opacity, its blend
/// mode) replays it while the rest of the panel runs. It applies its edits in its run, so a replay applies none.
/// The key also holds whether the type fields are disabled by a position lock, a full lock, hiding the layer,
/// or editing that layer in the active document.
///
/// While a transform box is open (Free Transform, Edit › Transform, the Move tool's handles) the section only reads:
/// the fields take no caret and no edit; a click in them keeps Enter in the panel while Escape stays the transform's
/// (#17887, #18645). A live shape's fields are greyed as well; the others keep their look. The key holds whether a box
/// is open and, while one is, the focused widget, so a caret that lands in a field runs the section, which lets it go.
/// `text_box` marks a measured point-type box, which shows at least two decimals and takes edits of part of a pixel.
/// `type_box` marks a type layer's changed Free Transform box ([`changed_type_box`]), whose fields are greyed too.
fn transform_section(app: &mut PhotocraftApp, ui: &mut egui::Ui, layer: &Layer, bb: [f64; 4], text_box: bool, type_box: bool) {
    let (unit, dpi, ppi) = ruler_unit(app);
    let (dw, dh) = app.session.active().map_or((1.0, 1.0), |s| (f64::from(s.doc.size.width), f64::from(s.doc.size.height)));
    // A live line (#13265) and a measured text box (#31504) show at least two decimals, so a hundredth of a pixel is an
    // edit.
    let least = if text_box || line_row(layer, [bb[0], bb[1]]).is_some() { 2 } else { 1 };
    let units = app.ui.properties_field_units.shown(unit);
    let step = |unit: Unit, extent: f64| (unit.to_px(half_step(unit, least), dpi, extent, ppi) - unit.to_px(0.0, dpi, extent, ppi)).abs();
    let tol = (edit_tolerance(layer, text_box, step(units[0], dw)), edit_tolerance(layer, text_box, step(units[1], dh)));
    let mut key = MemoKey::new();
    key.feed_hash(&(layer.id, bb.map(f64::to_bits), (unit, units), [dpi, ppi, dw, dh].map(f64::to_bits), tol.0.to_bits(), tol.1.to_bits()));
    key.feed_hash(&(app.ui.properties_linked, app.session.prefs.settings_rev(), crate::i18n::current().code()));
    let boxed = app.ui.transform.is_some();
    key.feed_hash(&(boxed, text_box, type_box, boxed.then(|| ui.ctx().memory(|m| m.focused()))));
    let type_disabled = matches!(layer.content, LayerContent::Text(_))
        && (layer.locks.position
            || layer.locks.all
            || !layer.visible
            || (app.ui.text_edit.as_ref().is_some_and(|edit| edit.layer == layer.id.0) && !crate::type_tool::edit_is_elsewhere(app)));
    key.feed_hash(&type_disabled);
    // A live line shows its own rotated box (#13265): its ends and thickness, which a flip changes while the box
    // around the line stays the same.
    key.feed_hash(&line_row(layer, [bb[0], bb[1]]).map(|(_, _, live)| format!("{live:?}")));
    let flips = pixel_flips(app, layer);
    key.feed_hash(&flips);
    let open = ui.ctx().data(|data| data.get_temp(egui::Id::unique("properties.transform.open"))).unwrap_or(true);
    let body =
        TransformBody { key: key.finish(), open, app, layer, bb, unit: (unit, dpi, ppi), units, doc: (dw, dh), tol, text_box, type_box, type_disabled, flips };
    // The fields' rect is what the view returns: a replay returns it shifted to the section's new place, which a rect
    // saved from inside the run would not be (#18645). `show_panel` keeps it from the panel's own return, in the same way.
    // Only the part the scrolled panel shows takes a click; scrolled out of view the section still exists, so it keeps
    // the hold but no click lands in it.
    let rect = match MemoView::new(("photocraft.properties.transform", layer.id.0), body, transform_body).show(ui) {
        Some(body) => body.map(|rect| Some(rect.intersect(ui.clip_rect())).filter(|shown| shown.is_positive()).unwrap_or(egui::Rect::NOTHING)),
        None => Some(egui::Rect::NOTHING),
    };
    if boxed && !ui.is_sizing_pass() && !craft::ui::runtime::measure::active(ui.ctx()) {
        app.properties_transform_rect = rect.map(|rect| (ui.ctx().viewport_id(), rect, ui.layer_id()));
        if rect.is_none() {
            app.properties_transform_holds_enter = false;
        }
    }
}

/// The Transform section's props: its key and what it reads, which the key stands for.
#[derive(MemoProps)]
struct TransformBody<'a> {
    key: u128,
    // Another layer can change the shared disclosure while this layer's view is cached.
    open: bool,
    #[memo_props(covered_by = "key", reason = "the key holds the layer, its box, the unit, the document, the link and whether a transform box is open")]
    app: &'a mut PhotocraftApp,
    #[memo_props(covered_by = "key", reason = "the key holds the layer's id and the tolerance its kind sets")]
    layer: &'a Layer,
    #[memo_props(covered_by = "key", reason = "the key holds the box")]
    bb: [f64; 4],
    #[memo_props(covered_by = "key", reason = "the key holds the unit, the resolution and the points per inch")]
    unit: (Unit, f64, f64),
    #[memo_props(covered_by = "key", reason = "the key holds each field's unit")]
    units: [Unit; 4],
    #[memo_props(covered_by = "key", reason = "the key holds the document's size")]
    doc: (f64, f64),
    #[memo_props(covered_by = "key", reason = "the key holds the tolerances")]
    tol: (f64, f64),
    #[memo_props(covered_by = "key", reason = "the key holds whether the fields show measured text")]
    text_box: bool,
    #[memo_props(covered_by = "key", reason = "the key holds whether the box is a type layer's changed one")]
    type_box: bool,
    #[memo_props(covered_by = "key", reason = "the key holds whether the type layer's fields are disabled")]
    type_disabled: bool,
    #[memo_props(covered_by = "key", reason = "the key holds whether the pixel layer has the flip buttons and which work")]
    flips: Option<[bool; 2]>,
}

/// The Transform section's run: the fields, then the edits they report. It returns where the section's body stands
/// (`None` for a closed section), which a replay returns moved with the section.
fn transform_body(body: &mut TransformBody<'_>, ui: &mut egui::Ui) -> Option<egui::Rect> {
    let TransformBody { app, open, layer, bb, unit: (unit, dpi, ppi), units, doc: (dw, dh), tol, text_box, type_box, type_disabled, flips, .. } = body;
    let (unit, dpi, ppi, dw, dh, bb) = (*unit, *dpi, *ppi, *dw, *dh, *bb);
    let [w_text, h_text, x_text, y_text] = field_texts(*units, dpi, ppi, dw, dh);
    let line = line_row(layer, [bb[0], bb[1]]);
    // `TransformGroups` is non-exhaustive: start from none and switch the shown groups on.
    let mut groups = TransformGroups::NONE;
    groups.position = true;
    groups.size = true;
    let (rect, row) = match &line {
        Some((rect, row, _)) => (*rect, *row),
        None => {
            let corners = [Point::new(bb[0], bb[1]), Point::new(bb[2], bb[1]), Point::new(bb[2], bb[3]), Point::new(bb[0], bb[3])];
            (Rect::new(bb[0], bb[1], bb[2], bb[3]), TransformRow::new(BoxState::new(corners, corners[0]), 0.0))
        }
    };
    let is_line = line.is_some();
    let flips = *flips;
    let mut unlinked = false;
    let boxed = app.ui.transform.is_some();
    let entries = field_unit_entries(boxed);
    let greyed = boxed && (*type_box || matches!(layer.content, LayerContent::Shape(_)));
    // Only the fields go greyed or read-only: the section's header (its open and close toggle) stays usable while a
    // box is open. One nesting with or without a box, so the fields keep their ids when a box opens or closes.
    let mut body = None;
    let key = egui::Id::unique("properties.transform.open");
    let mut open = *open;
    let shown = Section::new(tl!("Transform")).open(Bind::bound(&mut open)).show(ui, |ui, _| {
        let linked = if is_line { Bind::bound(&mut unlinked) } else { Bind::bound(&mut app.ui.properties_linked) };
        let (fields, flip) = craft::ui::runtime::env::with_env(
            ui,
            |set| {
                if greyed || *type_disabled {
                    set.enabled = Some(false);
                } else if boxed {
                    set.read_only = Some(true);
                }
            },
            |ui| {
                let mut fields = TransformFields::new(tl!("Transform"), Bind::given(row), rect, linked)
                    .groups(groups)
                    .document(Size::new(dw, dh))
                    .rulers(CanvasRulers::new(x_text, y_text, Point::ZERO))
                    .size_unit(SizeUnit::length(w_text, h_text))
                    .length_units(&entries)
                    .pixels_per_inch(dpi);
                if is_line || *text_box {
                    // A line's W, X and Y are rarely whole pixels: show two decimals, as the reference does
                    // (W 223.61, X 399.78, Y 299.56), and keep a unit's own when it has more. A measured text box
                    // is fractional too.
                    fields = fields.length_decimals(|unit| (*unit.decimals().end()).max(2));
                }
                let out = fields.show(ui);
                if is_line {
                    angle_field(ui, row, rect);
                }
                let flip = match flips {
                    _ if is_line => flip_buttons(ui, ["swap_horizontal", "swap_vertical"], [true; 2]),
                    Some(works) => flip_buttons(ui, ["flip_horizontal", "flip_vertical"], works),
                    None => None,
                };
                (out, flip)
            },
        );
        // Where the section's body (the fields, not the header) stands; a closed section shows none.
        body = Some(ui.min_rect());
        (fields, flip)
    });
    ui.ctx().data_mut(|data| data.insert_temp(key, open));
    if boxed {
        // A click puts no caret in the fields, and a caret they held when the box opened goes: with one, Escape would
        // be the field's and not the transform's (Enter after a click is held by `properties_transform_holds_enter`,
        // #18645). Only the body's fields: the section's header (its open and close toggle) keeps the focus a keyboard
        // user gave it. A field's frame may stand half a point past the body's edge, so its centre decides.
        let ctx = ui.ctx();
        if let Some(body) = body
            && let Some(id) = ctx.memory(|m| m.focused())
            && ctx.read_response(id).is_some_and(|r| body.contains(r.rect.center()))
        {
            ctx.memory_mut(|m| m.surrender_focus(id));
        }
        return body;
    }
    let Some((out, flip)) = shown.inner else { return body };
    if let Some(picked) = out.length_unit_picked {
        app.ui.properties_field_units.pick(unit, picked);
    }
    match line {
        Some((rect, ..)) => apply_line_transform(app, layer, rect, *tol, &out.events),
        None => {
            // The bound link already holds this pass's toggle; a toggle carries no edit.
            let linked = app.ui.properties_linked;
            apply_transform(app, layer, linked, *tol, *text_box, &out.events, &out.sources);
        }
    }
    // Naming the layer makes the flip use the displayed layer's box (#24703). For a live line,
    // linked layers other than the Background can move with it (#11217). `pixels` directs the
    // flip to the layer even if a mask, alpha channel or Quick Mask is targeted.
    if let Some(id) = flip {
        run(app, id, flip_params(layer));
    }
    body
}

/// A live line's angle (#13265), shown read-only (#24702): what a typed angle does to a line was not
/// measured, so the field only shows it. The fields' read-only state covers all of them, so the
/// angle is fields of its own under W, H, X and Y, the way the section shows it beside them.
fn angle_field(ui: &mut egui::Ui, row: TransformRow, rect: Rect) {
    let mut groups = TransformGroups::NONE;
    groups.angle = true;
    craft::ui::runtime::env::with_env(
        ui,
        |set| set.read_only = Some(true),
        |ui| {
            let _ = TransformFields::new(tl!("Angle"), Bind::given(row), rect, Bind::given(false)).groups(groups).show(ui);
        },
    );
}

/// Whether each of Flip Horizontal and Flip Vertical works on this pixel layer (#31696). The Background, layers
/// with a link partner (including the Background), and selections of several layers have no flip buttons (`None`).
fn pixel_flips(app: &mut PhotocraftApp, layer: &Layer) -> Option<[bool; 2]> {
    use photocraft_engine::layer_multi_cmds::move_targets;
    use photocraft_engine::transform_cmds::{locked_for_transform, moves_whole};
    let st = app.session.active()?;
    let LayerContent::Raster(pixels) = &layer.content else { return None };
    let lone = !st.doc.is_background(layer.id) && st.selected_layers().len() <= 1 && move_targets(&st.doc, &[layer.id]) == [layer.id];
    if !lone {
        return None;
    }
    // The buttons target the layer, and the engine's transform still refuses several targeted colour channels.
    let allowed = app.ui.transform.is_none() && layer.visible && !locked_for_transform(&st.doc, layer.id) && !crate::canvas::multiple_color_target(app);
    // Like `whole_layer_bounds`, use the painted pixels, or the mask's content for an empty layer, before clipping
    // to the selection. Only the availability check needs the mask bounds. The fields still describe the layer.
    let (doc, selection) = (st.doc.id.0, st.doc.selection.clone().filter(|_| !moves_whole(layer)));
    let mut flipped = app.layer_frame_bounds(layer, pixels);
    if flipped.is_empty()
        && let Some(mask) = &layer.mask
    {
        // The raw layer key caches byte-wise bounds. Raster painted bounds use a separate key.
        flipped = app.cached_bounds(layer.id.0, &mask.surface);
    }
    if let Some(selection) = selection {
        flipped = flipped.intersect(&app.cached_bounds(crate::tools::selection_task_bar::bounds_key(doc), &selection));
    }
    let free = allowed && !flipped.is_empty();
    Some(FLIPS.map(|id| free && !editing_stopped(app, id) && app.session.is_enabled_with(id, &flip_params(layer))))
}

/// Whether something stops the editing command `id` whatever the layer: a comparison with the opened image, or a pending
/// crop or retouch.
fn editing_stopped(app: &PhotocraftApp, id: &str) -> bool {
    crate::canvas::compare_split::blocks(app, id)
        || crate::crop_ui::blocks(app, id)
        || crate::perspective_crop_ui::blocks_menu(app, id)
        || crate::retouch_ui::wait::blocks(app, id)
}

/// What [`pixel_flips`]' buttons and a live line's send: the layer shown and its pixels.
fn flip_params(layer: &Layer) -> serde_json::Value {
    json!({"layer": layer.id.0, "target": "pixels"})
}

/// The commands of [`flip_buttons`].
const FLIPS: [&str; 2] = ["edit.transform.flipHorizontal", "edit.transform.flipVertical"];

/// The Flip Horizontal and Flip Vertical buttons of a live line (#13265) or a pixel layer (#31696), with these `icons`, greyed
/// where the command does not work; the command id of the one clicked. A line's still show the swap arrows (#16804).
fn flip_buttons(ui: &mut egui::Ui, icons: [&'static str; 2], works: [bool; 2]) -> Option<&'static str> {
    Row::new()
        .show(ui, |ui, _| {
            let mut clicked = None;
            for (((icon, works), label), id) in icons.into_iter().zip(works).zip([tl!("Flip Horizontal"), tl!("Flip Vertical")]).zip(FLIPS) {
                if IconButton::new(IconId::new(icon)).label(label).tooltip(label).enabled(works).show(ui).clicked() {
                    clicked = Some(id);
                }
            }
            clicked
        })
        .inner
        .flatten()
}

/// A type layer's Free Transform box once it has been changed (#20037): the axis-aligned bounds of the box as last
/// applied, so a running drag shows the values from before it. `None` for any other layer, with no box open on this
/// layer alone, and for a box not changed yet; Warp keeps today's committed values.
fn changed_type_box(app: &PhotocraftApp, layer: &Layer) -> Option<[f64; 4]> {
    if !matches!(layer.content, LayerContent::Text(_)) {
        return None;
    }
    let t = app.ui.transform.as_ref()?;
    let alone = t.layers.iter().all(|&id| id == t.layer);
    if t.layer != layer.id.0 || !alone || t.selection || t.target.is_some() || t.path.is_some() || t.session.warp().is_some() {
        return None;
    }
    let quad = t.session.applied_state().quad;
    if quad == BoxState::from_rect(t.session.rect()).quad {
        return None;
    }
    let (xs, ys) = (quad.map(|p| p.x), quad.map(|p| p.y));
    let lo = |v: [f64; 4]| v.into_iter().fold(f64::INFINITY, f64::min);
    let hi = |v: [f64; 4]| v.into_iter().fold(f64::NEG_INFINITY, f64::max);
    Some([lo(xs), lo(ys), hi(xs), hi(ys)])
}

/// The bounds of a changed Free Transform box on this pixel layer or smart object alone, in whole pixels (#17888):
/// they follow a running drag, and in Warp mode stay those of the box it was entered from. `None` for any other layer,
/// for a box not changed yet, and for one that moves something else: a mask, a path, the selection's outline or the
/// selected pixels of the layer, and for Content-Aware Scale. The committed values show then.
fn changed_pixel_box(app: &PhotocraftApp, layer: &Layer) -> Option<[f64; 4]> {
    let st = app.session.active()?;
    let whole = match &layer.content {
        // A selection lifts its pixels out of a pixel layer; a smart object and a generative layer move whole.
        LayerContent::Raster(_) => st.doc.selection.is_none() || photocraft_engine::transform_cmds::moves_whole(layer),
        LayerContent::Smart(_) => true,
        _ => false,
    };
    let t = app.ui.transform.as_ref()?;
    let alone = t.layers.iter().all(|&id| id == t.layer);
    if !whole || t.layer != layer.id.0 || !alone || t.selection || t.target.is_some() || t.path.is_some() || t.content_aware.is_some() {
        return None;
    }
    let quad = t.changed_quad()?;
    let (xs, ys) = (quad.map(|p| p.x), quad.map(|p| p.y));
    let lo = |v: [f64; 4]| v.into_iter().fold(f64::INFINITY, f64::min);
    let hi = |v: [f64; 4]| v.into_iter().fold(f64::NEG_INFINITY, f64::max);
    // The left, right and bottom edges go to the nearest pixel and the top edge to the pixel it is in: every measured
    // box reads so (a top edge at 50.9 shows Y 50, a left edge at 66.7 shows X 67). An edge a rounding error above a
    // whole pixel is on it: pointer positions are `f32`, good to about a thousandth of a pixel here.
    let bb = [lo(xs).round(), (lo(ys) + 0.001).floor(), hi(xs).round(), hi(ys).round()];
    bb.iter().all(|v| v.is_finite()).then_some(bb)
}

/// The box the Transform section shows for the active layer in place of its committed one, for the Properties panel's
/// version: a drag on the box changes it without running a command or changing the document. A type layer's changes
/// when the drag is released, a pixel layer's or smart object's while it runs, by whole pixels.
pub(crate) fn changed_box_key(app: &PhotocraftApp) -> Option<[u64; 4]> {
    let st = app.session.active()?;
    let layer = st.doc.layer(st.active_layer?)?;
    changed_type_box(app, layer).or_else(|| changed_pixel_box(app, layer)).map(|bb| bb.map(f64::to_bits))
}

/// Properties body for a non-adjustment layer: Transform, Align and Distribute, the kind's own
/// sections (Character/Paragraph/Type Options for type, Appearance/Shape for shapes), then Quick
/// Actions, all with the same collapsible headers (#155). `components`: the Transform of selected path components is
/// already shown, in place of the layer's. `several`: the box of several selected layers together, which the Transform
/// section shows in place of the active layer's own (#17862).
pub fn properties(app: &mut PhotocraftApp, ui: &mut egui::Ui, layer: &Layer, components: bool, several: Option<[f64; 4]>) {
    if !components && let Some(s) = layer.surface() {
        let changed = || changed_type_box(app, layer).map(|bb| (bb, true)).or_else(|| changed_pixel_box(app, layer).map(|bb| (bb, false)));
        match several.map(|bb| (bb, false)).or_else(changed) {
            Some((bb, type_box)) => transform_section(app, ui, layer, bb, false, type_box),
            None => {
                let (bb, text_box) = own_frame(app, layer, s);
                transform_section(app, ui, layer, bb, text_box, false);
            }
        }
    }
    // Gradient fills: their gradient first, as in Photoshop's Properties panel.
    if matches!(layer.content, LayerContent::Fill(photocraft_doc::Fill::Gradient { .. })) {
        crate::gradient_ui::properties(app, ui, layer);
    } else {
        align_and_distribute(app, ui);
    }
    match &layer.content {
        LayerContent::Text(_) => {
            // While a Type Mask is edited, Properties shows the layer that stayed active (#12078), so its
            // Character and Paragraph rows read and edit that layer, not the mask's hidden working layer.
            let mask = app.ui.text_edit.take_if(|ed| ed.mask && ed.layer != layer.id.0);
            crate::type_tool::type_properties(app, ui);
            if app.ui.text_edit.is_none() {
                app.ui.text_edit = mask;
            }
        }
        LayerContent::Shape(_) => {
            crate::vector_ui::shape_properties(app, ui, layer.id);
            crate::mask_props_ui::shape_properties(app, ui, layer);
        }
        LayerContent::Smart(sm) => {
            let drawn = layer.surface().map_or(sm.sampling(), |s| photocraft_algo::warp::placement_interp(sm.sampling(), s.format()));
            smart_object_section(app, ui, layer.id, sm.interpolation, drawn);
        }
        _ => {}
    }
    // Re-read: a section above may have changed the layer (e.g. point to paragraph type).
    let content = app.session.active().and_then(|s| s.doc.layer(layer.id)).map_or_else(|| layer.content.clone(), |l| l.content.clone());
    quick_actions_section(app, ui, &content);
}

/// The Transform section of the path components Path Selection has selected, when there are any: for a layer's path
/// and for its targeted vector mask, whose Properties show the mask's own sections below it (#13296).
pub(crate) fn components_transform(app: &mut PhotocraftApp, ui: &mut egui::Ui) -> bool {
    let Some(bb) = component_box(app) else { return false };
    components_transform_section(app, ui, bb);
    true
}

/// The box of the path components Path Selection has selected, which the Transform section shows and edits instead of
/// the layer's (#13296); `None` with none selected, with another tool, or for a live shape's components, which keep
/// the shape's own Properties.
pub(crate) fn component_box(app: &PhotocraftApp) -> Option<[f64; 4]> {
    if app.ui.tool != crate::state::Tool::PathSelection {
        return None;
    }
    let (r, bb) = crate::path_components::selected_bounds(app)?;
    if let crate::direct_select::PathRef::Layer(id) = r {
        let mask = crate::vector_ui::targeted_vector_mask(app).is_some_and(|(m, _)| m == id);
        let live =
            app.session.active().and_then(|st| st.doc.layer(LayerId(id))).is_some_and(|l| matches!(&l.content, LayerContent::Shape(sh) if sh.live.is_some()));
        if live && !mask {
            return None;
        }
    }
    Some(bb)
}

/// The Transform section over the selected path components' box `bb`: X, Y, W and H as for a layer (the box's top-left
/// is the reference point, W and H scale from it), each edit one `path.transform` of only those components (#13296).
fn components_transform_section(app: &mut PhotocraftApp, ui: &mut egui::Ui, bb: [f64; 4]) {
    let (unit, dpi, ppi) = ruler_unit(app);
    let (dw, dh) = app.session.active().map_or((1.0, 1.0), |s| (f64::from(s.doc.size.width), f64::from(s.doc.size.height)));
    let [w_text, h_text, x_text, y_text] = field_texts(app.ui.properties_field_units.shown(unit), dpi, ppi, dw, dh);
    let entries = field_unit_entries(app.ui.transform.is_some());
    let mut groups = TransformGroups::NONE;
    groups.position = true;
    groups.size = true;
    let rect = Rect::new(bb[0], bb[1], bb[2], bb[3]);
    let corners = [Point::new(bb[0], bb[1]), Point::new(bb[2], bb[1]), Point::new(bb[2], bb[3]), Point::new(bb[0], bb[3])];
    let row = TransformRow::new(BoxState::new(corners, corners[0]), 0.0);
    // The fields stay put while other components are selected: the selection is their edit target, so a value typed
    // and not committed is dropped when it changes, not applied to the new components.
    let target = (app.session.active().map(|s| s.doc.id), crate::path_components::selected(app).map(|(r, _, heads)| (r, heads)));
    let key = egui::Id::unique("properties.transform.open");
    let mut open = ui.ctx().data(|data| data.get_temp(key)).unwrap_or(true);
    let shown = Section::new(tl!("Transform")).open(Bind::bound(&mut open)).show(ui, |ui, _| {
        TransformFields::new(tl!("Transform"), Bind::given(row), rect, Bind::bound(&mut app.ui.properties_linked))
            .groups(groups)
            .document(Size::new(dw, dh))
            .rulers(CanvasRulers::new(x_text, y_text, Point::ZERO))
            .size_unit(SizeUnit::length(w_text, h_text))
            .length_units(&entries)
            .pixels_per_inch(dpi)
            .edit_target(target.clone())
            .show(ui)
    });
    ui.ctx().data_mut(|data| data.insert_temp(key, open));
    let Some(out) = shown.inner else { return };
    if let Some(picked) = out.length_unit_picked {
        app.ui.properties_field_units.pick(unit, picked);
    }
    let linked = app.ui.properties_linked;
    for event in out.events.iter() {
        let (EditEvent::Commit { before: Mixed::Same(before), after, .. } | EditEvent::Set { before: Mixed::Same(before), after, .. }) = event else {
            continue;
        };
        // Each edit maps the components as they are now: an earlier edit of the same pass has already moved them.
        let Some((_, bb)) = crate::path_components::selected_bounds(app) else { break };
        let (cw, ch) = (bb[2] - bb[0], bb[3] - bb[1]);
        let ((bw, bh), (aw, ah)) = (box_size(before), box_size(after));
        let (w_typed, h_typed) = ((aw - bw).abs() > 1e-9, (ah - bh).abs() > 1e-9);
        // A box with no width or height has nothing to scale: say so instead of dropping the typed size.
        if (w_typed && cw <= 0.0) || (h_typed && ch <= 0.0) {
            app.ui.status = tl!("The selected components have no width or height to resize").to_string();
            app.ui.status_error = true;
        }
        // A typed size keeps at least one pixel, as the layer fields do: 0 would flatten the components for good. The
        // ratio is to the box as it is now, not as the pass began with.
        let sx = if w_typed && cw > 0.0 { aw.max(1.0) / cw } else { 1.0 };
        let sy = if h_typed && ch > 0.0 { ah.max(1.0) / ch } else { 1.0 };
        // Linked, the typed side carries the other one along.
        let (sx, sy) = match (linked, w_typed, h_typed) {
            (true, true, false) if ch > 0.0 => (sx, sx),
            (true, false, true) if cw > 0.0 => (sy, sy),
            _ => (sx, sy),
        };
        // The edit's move applies to where the box is now, so an earlier edit of the pass is not undone.
        let x0 = bb[0] + (after.state.pivot.x - before.state.pivot.x);
        let y0 = bb[1] + (after.state.pivot.y - before.state.pivot.y);
        let matrix = [sx, 0.0, 0.0, sy, x0 - sx * bb[0], y0 - sy * bb[1]];
        if matrix == [1.0, 0.0, 0.0, 1.0, 0.0, 0.0] {
            continue;
        }
        if let Some(Err(e)) = crate::path_components::transform_selected(app, matrix) {
            app.ui.status = e;
            app.ui.status_error = true;
        }
    }
}

/// The command that sets a smart object's interpolation.
const SMART_INTERPOLATION: &str = "layer.smartObjects.setInterpolation";

/// A smart object's interpolation choices, as (sampler, the name the command takes, label). The Free Transform options
/// bar lists them the other way round (Bicubic, Bilinear, Nearest Neighbor); this menu goes from the hardest edge to the
/// smoothest.
const SMART_INTERPOLATIONS: [(Interpolation, &str, &str); 3] = [
    (Interpolation::Nearest, "nearest", "Nearest Neighbor"),
    (Interpolation::Bilinear, "bilinear", "Bilinear"),
    (Interpolation::Bicubic, "bicubic", "Bicubic"),
];

/// The Smart Object section: the resampling the placement is rendered with (#12802). The reference application's
/// Free Transform bar has no Interpolation menu for a smart object, so this is the one place it changes afterwards. A
/// pick runs `layer.smartObjects.setInterpolation`, which re-renders the object from its source in one undo step;
/// `current` is the sampler stored on the object. With none stored the menu shows `drawn`, the one the object was drawn
/// with (the Image Interpolation preference of then, or Bicubic), but no entry is picked, so choosing it is a choice like
/// any other and is stored. The menu is greyed while Free Transform is open: its Done draws the object anew.
fn smart_object_section(app: &mut PhotocraftApp, ui: &mut egui::Ui, id: LayerId, current: Option<Interpolation>, drawn: Interpolation) {
    let entries: Vec<Entry<Option<Interpolation>>> = SMART_INTERPOLATIONS.iter().map(|(i, _, label)| Entry::new(Some(*i), tl!(*label).to_string())).collect();
    let enabled = app.ui.transform.is_none() && app.session.is_enabled(SMART_INTERPOLATION);
    let unpicked = match drawn {
        Interpolation::Nearest => "Nearest Neighbor",
        Interpolation::Bilinear => "Bilinear",
        Interpolation::Bicubic => "Bicubic",
        Interpolation::BicubicSmoother => "Bicubic Smoother",
        Interpolation::BicubicSharper => "Bicubic Sharper",
        Interpolation::BicubicAutomatic => "Bicubic Automatic",
    };
    let mut picked = current;
    Section::new(tl!("Smart Object")).show(ui, |ui, _| {
        Field::new(tl!("Interpolation")).enabled(enabled).show(ui, |ui, _| {
            Select::new(tl!("Interpolation"), Bind::bound(&mut picked), &entries).unlisted_label(tl!(unpicked)).enabled(enabled).show(ui);
        });
    });
    if picked != current
        && let Some((_, name, _)) = SMART_INTERPOLATIONS.iter().find(|(i, _, _)| Some(*i) == picked)
    {
        run(app, SMART_INTERPOLATION, json!({"layer": id.0, "interpolation": name}));
    }
}

#[cfg(test)]
#[path = "section_fold_state_tests.rs"]
mod section_fold_state_tests;

/// The Align and Distribute section: the framework's align bar, then Align To (#10337). The align
/// commands are app commands that `crate::align_bar` states and runs, with Align To.
fn align_and_distribute(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    let key = egui::Id::unique("properties.align_and_distribute.open");
    let mut open = ui.ctx().data(|data| data.get_temp(key)).unwrap_or(true);
    Section::new(tl!("Align and Distribute")).open(Bind::bound(&mut open)).show(ui, |ui, _| {
        crate::align_bar::bar(app, ui);
        Field::new(tl!("Align To")).show(ui, |ui, _| crate::align_bar::align_to(app, ui));
    });
    ui.ctx().data_mut(|data| data.insert_temp(key, open));
}

/// The Layer menu's operations for several selected layers, with the same command state and dispatch.
/// Activations go through the frame's command queue; merging shapes never removes a layer during this panel pass.
pub(super) fn combine_shapes(app: &PhotocraftApp, ui: &mut egui::Ui) {
    Section::new(tl!("Combine Shapes")).show(ui, |ui, _| {
        ui.horizontal_wrapped(|ui| {
            for (command, icon, label) in [
                ("layer.combineShapes.unite", "path-op-combine", "Unite Shapes"),
                ("layer.combineShapes.subtractFrontShape", "path-op-subtract", "Subtract Front Shape"),
                ("layer.combineShapes.intersectShapeAreas", "path-op-intersect", "Unite Shapes at Overlap"),
                ("layer.combineShapes.excludeOverlappingShapes", "path-op-exclude", "Subtract Shapes at Overlap"),
                ("layer.combineShapes.mergeShapeComponents", "path-op-merge", "Merge Shape Components"),
            ] {
                IconButton::command(craft::behavior::IconId::new(icon), CommandRef::new(command))
                    .enabled(crate::menus::is_enabled(app, command))
                    .label(tl!(label))
                    .tooltip(craft::ui::contract::TooltipSpec::new(tl!(label).to_string()))
                    .show(ui);
            }
        });
    });
}

/// Several layers selected with the Background active: Photoshop's Properties keeps Align and
/// Distribute for the selection there, above the Document properties (#4608).
pub fn selection_align(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    align_and_distribute(app, ui);
}

/// The Quick Actions a layer kind offers, as (label, command id), Photoshop-style: pixel layers get
/// subject selection, type layers its conversions, shapes and smart objects their own.
pub fn quick_actions(content: &LayerContent) -> &'static [(&'static str, &'static str)] {
    match content {
        LayerContent::Raster(_) => &[("Remove Background", "layer.removeBackground"), ("Select Subject", "select.subject")],
        LayerContent::Text(_) => &[
            ("Convert to Frame", "layer.frame.convert"),
            ("Convert to Shape", "type.convertToShape"),
            ("Convert to Paragraph Text", "type.convertToParagraphText"),
            ("Convert to Point Text", "type.convertToPointText"),
            ("Create Warped Text", "type.warpText"),
            ("Rasterize Type", "type.rasterizeTypeLayer"),
        ],
        // Round Corners shows for a shape drawn as a path only: it is unavailable for a live shape (#9820).
        LayerContent::Shape(_) => &[
            ("Rasterize Shape", "layer.rasterize.shape"),
            ("Convert to Smart Object", "layer.smartObjects.convertToSmartObject"),
            ("Round Corners…", "shape.roundCorners"),
        ],
        LayerContent::Smart(_) => &[
            ("Edit Contents", "layer.smartObjects.editContents"),
            ("Convert to Layers", "layer.smartObjects.convertToLayers"),
            ("Rasterize Smart Object", "layer.rasterize.smartObject"),
        ],
        LayerContent::Group(_) => &[("Ungroup Layers", "layer.ungroupLayers"), ("Convert to Smart Object", "layer.smartObjects.convertToSmartObject")],
        LayerContent::Fill(_) => &[("Rasterize Fill Content", "layer.rasterize.fillContent")],
        LayerContent::Adjustment(_) | LayerContent::Filter(_) => &[],
    }
}

/// The Quick Actions shown right now: the kind's list, limited to commands that exist and are
/// enabled (Convert to Paragraph Text only for point type, and vice versa). Remove Background is not
/// offered here on a layer with Lock all of its own, though the task bar and the command still run it, as in
/// the reference application; a lock on its pixels alone or on its group keeps it (#23448). A video layer, a pixel
/// layer inside, has none, as there.
pub fn visible_quick_actions(app: &PhotocraftApp, content: &LayerContent) -> Vec<(&'static str, &'static str)> {
    // Round Corners is enabled by any selected path shape, but it is offered only for a displayed shape that is a path.
    let live_shape = matches!(content, LayerContent::Shape(sh) if sh.live.is_some());
    let layer = app.session.active().and_then(|st| st.doc.layer(st.active_layer?));
    if layer.is_some_and(|l| l.video.is_some()) {
        return Vec::new();
    }
    let locked = layer.is_some_and(|l| l.locks.all);
    quick_actions(content)
        .iter()
        .copied()
        .filter(|(_, id)| {
            !(live_shape && *id == "shape.roundCorners")
                && !(locked && *id == "layer.removeBackground")
                && crate::menus::is_live(id)
                && crate::menus::is_enabled(app, id)
        })
        .collect()
}

/// The Quick Actions section: one command button per shown action, two columns when the panel is
/// wide enough. A click fires the command, which the menus run (the ones with dialogs open them).
fn quick_actions_section(app: &PhotocraftApp, ui: &mut egui::Ui, content: &LayerContent) {
    let actions = visible_quick_actions(app, content);
    if actions.is_empty() {
        return;
    }
    // The inspector's widget ids change with the layer. Smart objects share this choice for the session, and so do type
    // layers among themselves (#31507).
    let key = match content {
        LayerContent::Smart(_) => Some(egui::Id::unique("properties.smart_object.quick_actions.open")),
        LayerContent::Text(_) => Some(egui::Id::unique("properties.type_layer.quick_actions.open")),
        _ => None,
    };
    let mut open = true;
    let mut section = Section::new(tl!("Quick Actions"));
    if let Some(key) = key {
        open = ui.ctx().data(|data| data.get_temp(key)).unwrap_or(true);
        section = section.open(Bind::bound(&mut open));
    }
    section.show(ui, |ui, _| {
        let columns = if ui.available_width() >= TWO_COLUMNS_FROM { TWO_COLUMNS } else { ONE_COLUMN };
        Grid::new(columns).label(tl!("Quick Actions")).sizing(Sizing::FillWidth).show(ui, |ui, _| {
            for &(label, id) in &actions {
                Button::command(CommandRef::new(id)).label(tl!(label)).sizing(Sizing::FillWidth).show(ui);
            }
        });
    });
    if let Some(key) = key {
        ui.ctx().data_mut(|data| data.insert_temp(key, open));
    }
}

#[cfg(test)]
#[path = "section_open_state_tests.rs"]
mod section_open_state_tests;

#[cfg(test)]
#[path = "quick_actions_collapsed_tests.rs"]
mod quick_actions_collapsed_tests;

#[cfg(test)]
#[path = "type_convert_to_frame_tests.rs"]
mod type_convert_to_frame_tests;

#[cfg(test)]
mod tests {
    use super::*;

    /// A document with one layer of each kind; returns the session and the ids by kind.
    fn kinds() -> (photocraft_engine::Session, Vec<(&'static str, u64)>) {
        let mut s = photocraft_engine::Session::new();
        s.execute("file.new", json!({"width": 400, "height": 300})).unwrap();
        let id = |v: serde_json::Value| v["layer"].as_u64().unwrap();
        let pixel = id(s.execute("layer.new.layer", json!({"name": "Paint"})).unwrap());
        s.execute("select.rect", json!({"x": 10, "y": 10, "width": 100, "height": 60})).unwrap();
        s.execute("edit.fill", json!({"contents": "color", "color": "#336699"})).unwrap();
        s.execute("select.deselect", json!({})).unwrap();
        let shape = id(s.execute("shape.create", json!({"kind": "rect", "rect": [20, 30, 80, 40], "fill": "#ff0000"})).unwrap());
        let ty = id(s.execute("type.create", json!({"text": "Headline", "size": 48, "x": 40, "y": 200})).unwrap());
        (s, vec![("pixel", pixel), ("shape", shape), ("type", ty)])
    }

    fn layer_of(app: &PhotocraftApp, id: u64) -> Layer {
        app.session.active().unwrap().doc.layer(LayerId(id)).unwrap().clone()
    }

    /// Every kind's Quick Actions are live commands (a renamed id would show a dead button), Select
    /// Subject and Remove Background are for pixel layers only, and the shown list drops disabled ones.
    #[test]
    fn every_quick_action_is_a_live_command_and_only_enabled_ones_show() {
        let (s, layers) = kinds();
        let mut app = PhotocraftApp::new(s, crate::Services::default());
        let ids = |layer: &Layer| quick_actions(&layer.content).iter().map(|(_, id)| *id).collect::<Vec<_>>();
        for (kind, id) in &layers {
            let layer = layer_of(&app, *id);
            for command in ids(&layer) {
                assert!(crate::menus::is_live(command), "{kind}: {command} is not a live command");
            }
            let pixel_only = ids(&layer).iter().any(|c| matches!(*c, "select.subject" | "layer.removeBackground"));
            assert_eq!(pixel_only, *kind == "pixel", "{kind}");
        }
        let pixel = layers.iter().find(|(k, _)| *k == "pixel").unwrap().1;
        app.run("layer.select", json!({"layer": pixel})).unwrap();
        let shown: Vec<&str> = visible_quick_actions(&app, &layer_of(&app, pixel).content).iter().map(|(_, id)| *id).collect();
        assert!(shown.contains(&"layer.removeBackground"), "{shown:?}");
        let ty = layers.iter().find(|(k, _)| *k == "type").unwrap().1;
        app.run("layer.select", json!({"layer": ty})).unwrap();
        let shown: Vec<&str> = visible_quick_actions(&app, &layer_of(&app, ty).content).iter().map(|(l, _)| *l).collect();
        assert_eq!(
            shown,
            ["Convert to Frame", "Convert to Shape", "Convert to Paragraph Text", "Create Warped Text", "Rasterize Type"],
            "point type has no Convert to Point Text"
        );
    }

    /// The panel's Remove Background goes away with the layer's own Lock all only (#23448): not with a lock on its
    /// pixels, nor with Lock all on its group.
    #[test]
    fn remove_background_is_not_offered_under_the_layers_own_lock_all() {
        let (s, layers) = kinds();
        let mut app = PhotocraftApp::new(s, crate::Services::default());
        let pixel = layers.iter().find(|(k, _)| *k == "pixel").unwrap().1;
        let offered = |app: &PhotocraftApp| visible_quick_actions(app, &layer_of(app, pixel).content).iter().any(|(_, id)| *id == "layer.removeBackground");
        app.run("layer.select", json!({"layer": pixel})).unwrap();
        for (locks, expected) in [(json!({"pixels": true}), true), (json!({"all": true}), false), (json!({"all": false, "pixels": false}), true)] {
            app.run("layer.setProps", json!({"layer": pixel, "locks": locks})).unwrap();
            assert_eq!(offered(&app), expected, "{locks}");
        }
        app.run("layer.new.groupFromLayers", json!({})).unwrap();
        let group = app.session.active().unwrap().active_layer.unwrap().0;
        assert_ne!(group, pixel);
        app.run("layer.setProps", json!({"layer": group, "locks": {"all": true}})).unwrap();
        app.run("layer.select", json!({"layer": pixel})).unwrap();
        assert!(offered(&app), "Lock all on the group");
    }

    /// A video layer has no Quick Actions, unlocked or in a locked group (#23448).
    #[test]
    fn a_video_layer_has_no_quick_actions() {
        let mut app = PhotocraftApp::new(kinds().0, crate::Services::default());
        let video = app.run("layer.videoLayers.newBlankVideoLayer", json!({})).unwrap()["layer"].as_u64().unwrap();
        let shown = |app: &PhotocraftApp| visible_quick_actions(app, &layer_of(app, video).content);
        assert!(shown(&app).is_empty(), "{:?}", shown(&app));
        app.run("layer.new.groupFromLayers", json!({})).unwrap();
        let group = app.session.active().unwrap().active_layer.unwrap().0;
        assert_ne!(group, video);
        app.run("layer.setProps", json!({"layer": group, "locks": {"all": true}})).unwrap();
        app.run("layer.select", json!({"layer": video})).unwrap();
        assert!(shown(&app).is_empty(), "in a locked group: {:?}", shown(&app));
    }

    /// Round Corners (#9820) is a Quick Action of a shape layer drawn as a path, and opens its Radius dialog; a live
    /// shape keeps its own corner radius and does not offer it.
    #[test]
    fn round_corners_is_offered_for_path_shapes_only() {
        let (s, layers) = kinds();
        let mut app = PhotocraftApp::new(s, crate::Services::default());
        let shown = |app: &PhotocraftApp, id: u64| visible_quick_actions(app, &layer_of(app, id).content).iter().map(|(_, c)| *c).collect::<Vec<_>>();
        let live = layers.iter().find(|(k, _)| *k == "shape").unwrap().1;
        app.run("layer.select", json!({"layer": live})).unwrap();
        assert!(!shown(&app, live).contains(&"shape.roundCorners"), "a live rectangle keeps its own radius");
        let path = app.run("shape.create", json!({"kind": "path", "path": {"subpaths": [{"closed": true, "knots": [[10, 10], [90, 10], [50, 80]]}]}})).unwrap();
        let path = path["layer"].as_u64().unwrap();
        assert!(shown(&app, path).contains(&"shape.roundCorners"), "a path shape offers Round Corners");
        assert!(crate::filter_dialog::has_dialog("shape.roundCorners"), "Round Corners opens its Radius dialog");
    }

    #[test]
    fn width_edit_scales_from_the_top_left() {
        let p = transform_params(7, [10.0, 20.0, 110.0, 70.0], Some(200.0), None, true, 0.5).unwrap();
        assert_eq!(p["layer"], 7);
        assert_eq!(p["quad"], json!([[10.0, 20.0], [210.0, 20.0], [210.0, 120.0], [10.0, 120.0]]));
        let p = transform_params(7, [10.0, 20.0, 110.0, 70.0], None, Some(25.0), false, 0.5).unwrap();
        assert_eq!(p["quad"][2], json!([110.0, 45.0]));
        assert!(transform_params(7, [10.0, 20.0, 110.0, 70.0], Some(100.0), None, true, 0.5).is_none());
        assert!(transform_params(7, [0.0, 0.0, 0.0, 0.0], Some(5.0), None, true, 0.5).is_none());
    }

    #[test]
    fn an_unedited_subpixel_dimension_keeps_its_size() {
        let b = [100.0, 100.0, 200.0, 100.9];
        let p = transform_params(7, b, Some(150.0), None, false, 0.05).unwrap();
        assert_eq!(p["quad"], json!([[100.0, 100.0], [250.0, 100.0], [250.0, 100.9], [100.0, 100.9]]));
        let b = [100.0, 100.0, 100.9, 200.0];
        let p = transform_params(7, b, None, Some(150.0), false, 0.05).unwrap();
        assert_eq!(p["quad"][2], json!([100.9, 250.0]));
        assert!(transform_params(7, b, None, None, false, 0.05).is_none());
    }

    #[test]
    fn a_closed_subpath_with_one_knot_has_no_outline_size() {
        use photocraft_doc::{Knot, Path, Subpath};
        use photocraft_geom::Point;
        let k = Knot::smooth(Point::new(50.0, 50.0), Point::new(10.0, 50.0), Point::new(90.0, 50.0));
        let mut sub = Subpath::polygon(&[(50.0, 50.0)]);
        sub.knots = vec![k];
        let b = crate::vector_ui::outline_bounds(&Path::new(vec![sub])).unwrap();
        assert_eq!((b.width(), b.height()), (0.0, 0.0), "a lone knot draws no segment");
    }

    #[test]
    fn transform_params_resize_a_layer_in_the_engine() {
        let mut s = photocraft_engine::Session::new();
        s.execute("file.new", json!({"width": 200, "height": 200, "background": "transparent"})).unwrap();
        s.execute("select.rect", json!({"x": 10, "y": 20, "width": 100, "height": 50})).unwrap();
        s.execute("edit.fill", json!({"color": "#ff0000"})).unwrap();
        s.execute("select.deselect", json!({})).unwrap();
        let st = s.active().unwrap();
        let id = st.active_layer.unwrap();
        let p = transform_params(id.0, [10.0, 20.0, 110.0, 70.0], Some(50.0), None, true, 0.5).unwrap();
        s.execute("edit.transform", p).unwrap();
        let b = s.active().unwrap().doc.layer(id).unwrap().surface().unwrap().content_bounds();
        assert_eq!((b.x0, b.y0, b.width(), b.height()), (10, 20, 50, 25));
    }

    /// Linked W/H edits must generate a truly uniform affine scale, not one
    /// rounded independently on each axis to f32 precision.
    #[test]
    fn linked_transform_preserves_scale_precision() {
        let b = [203.6, 171.7, 712.4, 690.3];
        let p = transform_params(7, b, Some(600.0), None, true, 0.05).unwrap();
        let x0 = p["quad"][0][0].as_f64().unwrap();
        let y0 = p["quad"][0][1].as_f64().unwrap();
        let x1 = p["quad"][1][0].as_f64().unwrap();
        let y1 = p["quad"][2][1].as_f64().unwrap();
        let sx = (x1 - x0) / (b[2] - b[0]);
        let sy = (y1 - y0) / (b[3] - b[1]);
        assert!((sx - sy).abs() < 1e-12, "linked resize produced different scales: {sx} and {sy}");
    }

    /// A diagonal arrow must remain live after a proportional width edit in
    /// Properties, while its outline is transformed by the engine as usual.
    #[test]
    fn linked_properties_resize_keeps_diagonal_arrow_editable() {
        let mut s = photocraft_engine::Session::new();
        s.execute("file.new", json!({"width": 1200, "height": 1200})).unwrap();
        s.execute(
            "shape.create",
            json!({
                "kind": "line",
                "from": [203.6, 171.7],
                "to": [712.4, 690.3],
                "weight": 20.0,
                "arrowStart": false,
                "arrowEnd": true,
                "arrowWidth": 55.0,
                "arrowLength": 85.0,
                "arrowConcavity": 50.0
            }),
        )
        .unwrap();
        let (id, b) = {
            let st = s.active().unwrap();
            let id = st.active_layer.unwrap();
            let layer = st.doc.layer(id).unwrap();
            let LayerContent::Shape(shape) = &layer.content else { panic!("expected shape layer") };
            assert!(matches!(shape.live.as_ref(), Some(photocraft_doc::vector::LiveShape::ArrowLine { .. })));
            let px = photocraft_compose::bounds::content_bounds(layer.surface().unwrap());
            (id, frame(layer, px))
        };
        let p = transform_params(id.0, b, Some(600.0), None, true, 0.05).unwrap();
        s.execute("edit.transform", p).unwrap();
        let layer = s.active().unwrap().doc.layer(id).unwrap();
        let LayerContent::Shape(shape) = &layer.content else { panic!("expected shape layer") };
        assert!(
            matches!(shape.live.as_ref(), Some(photocraft_doc::vector::LiveShape::ArrowLine { .. })),
            "proportional Properties resize must preserve live arrow settings"
        );

        // The next live-property edit must still be accepted after resizing.
        s.execute("shape.edit", json!({"layer": id.0, "arrowConcavity": 40.0})).unwrap();
        let layer = s.active().unwrap().doc.layer(id).unwrap();
        let LayerContent::Shape(shape) = &layer.content else { panic!("expected shape layer") };
        assert!(matches!(shape.live.as_ref(), Some(photocraft_doc::vector::LiveShape::ArrowLine { concavity, .. }) if (*concavity - 40.0).abs() < 1e-9));
    }

    /// A stroked shape's Transform fields show its path, not the stroke's pixels, and a W edit
    /// scales the path to that width, as in Photoshop.
    #[test]
    fn shape_fields_show_and_scale_the_path_without_its_stroke() {
        let mut s = photocraft_engine::Session::new();
        s.execute("file.new", json!({"width": 800, "height": 600})).unwrap();
        s.execute("shape.create", json!({"kind": "rect", "rect": [200, 150, 400, 300], "fill": "#3366cc", "stroke": {"width": 15, "color": "#000000"}}))
            .unwrap();
        let st = s.active().unwrap();
        let id = st.active_layer.unwrap();
        let layer = st.doc.layer(id).unwrap();
        let px = photocraft_compose::bounds::content_bounds(layer.surface().unwrap());
        assert!(px.width() > 400, "the stroke's pixels reach past the path: {px:?}");
        let bb = frame(layer, px);
        assert_eq!(bb, [200.0, 150.0, 600.0, 450.0]);
        s.execute("edit.transform", transform_params(id.0, bb, Some(200.0), None, true, 0.5).unwrap()).unwrap();
        let LayerContent::Shape(sh) = &s.active().unwrap().doc.layer(id).unwrap().content else { panic!("still a shape") };
        let c = sh.path.control_bounds().unwrap();
        assert_eq!((c.0, c.1, c.2 - c.0, c.3 - c.1), (200.0, 150.0, 200.0, 150.0), "the path is exactly 200 × 150");
    }

    /// Properties › Transform X/Y/W/H frame the pixels left after the Eraser (#19303): a full erase
    /// of the right half shrinks W; a half-opacity erase still counts those pixels. Soft shapes keep
    /// their path frame via [`PhotocraftApp::layer_frame_bounds`] and [`frame`] (#5846).
    #[test]
    fn properties_transform_follows_painted_bounds_after_the_eraser() {
        use photocraft_geom::Rect;
        let xywh = |r: Rect| (r.x0, r.y0, r.width(), r.height());
        let props_frame = |app: &mut PhotocraftApp| {
            let st = app.session.active().unwrap();
            let layer = st.doc.layer(st.active_layer.unwrap()).unwrap().clone();
            let surface = layer.surface().unwrap().clone();
            app.layer_frame_bounds(&layer, &surface)
        };
        // Opaque 100×100 block at (40, 30) on a new layer.
        fn block(depth: u32) -> photocraft_engine::Session {
            let mut s = photocraft_engine::Session::new();
            s.execute("file.new", json!({"width": 200, "height": 200, "depth": depth})).unwrap();
            s.execute("layer.new.layer", json!({})).unwrap();
            s.execute("select.rect", json!({"x": 40, "y": 30, "width": 100, "height": 100})).unwrap();
            s.execute("edit.fill", json!({"color": "#2050c0"})).unwrap();
            s.execute("select.deselect", json!({})).unwrap();
            s
        }
        for depth in [8u32, 16, 32] {
            let mut app = PhotocraftApp::new(block(depth), crate::Services::default());
            assert_eq!(xywh(props_frame(&mut app)), (40, 30, 100, 100), "{depth}-bit: painted block");

            // Selection keeps the erase edge straight; the stroke covers the right half.
            app.run("select.rect", json!({"x": 90, "y": 30, "width": 50, "height": 100})).unwrap();
            app.run(
                "paint.stroke",
                json!({"points": [[60, 20], [60, 80], [60, 140], [120, 140], [120, 80], [120, 20]], "size": 120, "hardness": 1.0, "erase": true}),
            )
            .unwrap();
            app.run("select.deselect", json!({})).unwrap();
            assert_eq!(xywh(props_frame(&mut app)), (40, 30, 50, 100), "{depth}-bit: full erase drops the right half");

            let mut s = block(depth);
            s.execute("select.rect", json!({"x": 90, "y": 30, "width": 50, "height": 100})).unwrap();
            s.execute("paint.stroke", json!({"points": [[115, 80], [116, 80]], "size": 130, "hardness": 1.0, "opacity": 0.5, "erase": true})).unwrap();
            s.execute("select.deselect", json!({})).unwrap();
            let mut app = PhotocraftApp::new(s, crate::Services::default());
            assert_eq!(xywh(props_frame(&mut app)), (40, 30, 100, 100), "{depth}-bit: 50% erase still counts");
        }
    }

    /// #9181 review: a shape's fractional path takes a W edit smaller than half a pixel (400.25
    /// px typed as 400), while a pixel layer still ignores sub-pixel noise.
    #[test]
    fn a_shape_path_takes_a_width_edit_under_half_a_pixel() {
        let mut s = photocraft_engine::Session::new();
        s.execute("file.new", json!({"width": 800, "height": 600})).unwrap();
        s.execute("shape.create", json!({"kind": "rect", "rect": [200, 150, 400.25, 100], "fill": "#3366cc"})).unwrap();
        let st = s.active().unwrap();
        let id = st.active_layer.unwrap();
        let layer = st.doc.layer(id).unwrap();
        // One shown decimal step of the pixel ruler at 72 ppi.
        let step_px = 0.05;
        let bb = frame(layer, photocraft_compose::bounds::content_bounds(layer.surface().unwrap()));
        assert_eq!(bb[2] - bb[0], 400.25);
        let tol = edit_tolerance(layer, false, step_px);
        assert!(tol < 0.25, "{tol}");
        let p = transform_params(id.0, bb, Some(400.0), None, false, tol).expect("a quarter-pixel edit applies");
        s.execute("edit.transform", p).unwrap();
        let LayerContent::Shape(sh) = &s.active().unwrap().doc.layer(id).unwrap().content else { panic!("still a shape") };
        let c = sh.path.control_bounds().unwrap();
        assert!((c.2 - c.0 - 400.0).abs() < 1e-6, "the path is exactly 400 wide: {c:?}");
        // The field's own rounding (400.25 shown as 400.3) is not an edit.
        assert!(transform_params(id.0, bb, Some(400.3), None, false, tol).is_none());
        s.execute("layer.new.layer", json!({})).unwrap();
        let st = s.active().unwrap();
        assert_eq!(edit_tolerance(st.doc.layer(st.active_layer.unwrap()).unwrap(), false, step_px), 0.5, "a pixel layer keeps half a pixel");
    }
}

#[cfg(test)]
#[path = "line_properties_transform_tests.rs"]
mod line_properties_transform_tests;

#[cfg(test)]
#[path = "pixel_layer_flip_tests.rs"]
mod pixel_layer_flip_tests;

#[cfg(test)]
#[path = "path_components_properties_tests.rs"]
mod path_components_properties_tests;
#[cfg(test)]
#[path = "properties_transform_live_tests.rs"]
mod properties_transform_live_tests;
#[cfg(test)]
#[path = "smart_object_position_history_tests.rs"]
mod smart_object_position_history_tests;
#[cfg(test)]
#[path = "type_text_box_tests.rs"]
mod type_text_box_tests;

#[cfg(test)]
#[path = "properties_transform_units_menu_tests.rs"]
mod properties_transform_units_menu_tests;

#[cfg(test)]
#[path = "properties_type_transform_greyed_tests.rs"]
mod properties_type_transform_greyed_tests;

#[cfg(test)]
#[path = "type_transform_disabled_tests.rs"]
mod type_transform_disabled_tests;
