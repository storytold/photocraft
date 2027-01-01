use super::PhotocraftApp;
use super::tools::selection::floating_outline;
use crate::state::Tool;
use craft::behavior::EditEvent;
use craft::behavior::geometry::quad::{BoxPart, BoxRules, BoxState, TransformMode};
use craft::behavior::kurbo::{self, BezPath};
use craft::draw::ui::transform::{ApplyBy, RotateZone, TransformBox, TransformEdit, TransformReach};
use craft::ui::contract::{Bind, Props as _, Show as _};

// The hit-zone tests (`transform_hit_zone_tests.rs`, tools-w31) read `super::*`.
#[cfg(test)]
#[allow(unused_imports)]
use super::{Color32, LayerContent, Pos2, Rect, Stroke, Vec2, vec2};

/// View › Show › Layer Edges: a closed subpath for each targeted layer's content bounds.
/// During a Move drag the outline follows the offset of the displayed pixels (#2413).
pub(crate) fn layer_edges(app: &PhotocraftApp, idx: usize) -> Option<BezPath> {
    let st = app.session.documents().get(idx)?;
    if !app.ui.view.shows(app.document_show(Some(st.doc.id)).layer_edges) {
        return None;
    }
    let mut path = BezPath::new();
    for &id in st.selected_layers() {
        if st.doc.is_background(id) {
            continue;
        }
        let Some(layer) = st.doc.layer(id) else { continue };
        let bounds = match layer.surface() {
            Some(surface) => photocraft_compose::bounds::content_bounds(surface),
            None if layer.visible => photocraft_compose::layer_bounds(layer, st.doc.bounds()),
            None => continue,
        };
        if bounds.is_empty() {
            continue;
        }
        let (dx, dy) = crate::move_ui::shown_layer_offset(app, st.doc.id, st.revision, id).unwrap_or((0, 0));
        let b = bounds.translate(dx, dy);
        let (x0, y0, x1, y1) = (f64::from(b.x0), f64::from(b.y0), f64::from(b.x1), f64::from(b.y1));
        path.move_to((x0, y0));
        path.line_to((x1, y0));
        path.line_to((x1, y1));
        path.line_to((x0, y1));
        path.close_path();
    }
    (!path.elements().is_empty()).then_some(path)
}

#[cfg(test)]
/// The layers Move › Show Transform Controls frames: every selected layer, the Background too when
/// it is among several (a handle drag then refuses, [`begin_controls`]), but not the Background
/// alone (#11101) unless a selection frames its pixels, as Free Transform then takes them.
/// A corner radius drag hides the box, as in Photoshop. So does View › Extras (⌘H, #6699): the
/// controls are an Extra, hidden and inert until Extras comes back, while Show Transform Controls
/// keeps its setting.
pub(crate) fn frame_layers(app: &PhotocraftApp) -> Vec<&photocraft_doc::Layer> {
    framed_layers(app, false)
}

/// [`frame_layers`], with `pressed` keeping the frame while a canvas control holds a press: the
/// press that began on the controls' own box is one, and [`begin_controls`] still frames its layers.
fn framed_layers(app: &PhotocraftApp, pressed: bool) -> Vec<&photocraft_doc::Layer> {
    if !controls_visible(app, pressed) {
        return Vec::new();
    }
    let Some(st) = app.session.active() else { return Vec::new() };
    if crate::move_ui::color_target(app).is_some() {
        return st.active_layer.and_then(|id| st.doc.layer(id)).into_iter().collect();
    }
    let selected = st.selected_layers();
    let several = selected.len() > 1;
    let framed_pixels = st.doc.selection.is_some();
    // Hide the box when a lone layer would move whole (#21860). An isolated channel
    // on a Smart Object keeps its own controls.
    if framed_pixels
        && let [id] = selected
        && let Some(layer) = st.doc.layer(*id)
        && photocraft_engine::transform_cmds::moves_whole(layer)
    {
        let isolated = matches!(layer.content, photocraft_doc::LayerContent::Smart(_))
            && crate::transform_tool::resolved_params(app, &serde_json::Value::Null).is_ok_and(|params| params["target"] != "pixels");
        if !isolated {
            return Vec::new();
        }
    }
    // A lone layer that is hidden, or locked in position (Lock Position, Lock All), shows no box, as
    // measured in the reference application (#25466). Several layers and a selection keep their frame.
    if !several && !framed_pixels && selected.iter().filter_map(|&id| st.doc.layer(id)).any(|l| !l.visible || l.locks.position || l.locks.all) {
        return Vec::new();
    }
    // A linked mask can carry layers that have no selected row. Match the box
    // opened by begin_from_controls without expanding a lone mask's frame.
    if selected.iter().any(|&id| st.doc.layer(id).is_some_and(|l| l.link_group.is_some())) {
        let ids = photocraft_engine::transform_cmds::selection_targets(st);
        let targets = photocraft_engine::transform_cmds::box_targets(&st.doc, &ids);
        if targets.len() > 1 {
            return targets.into_iter().filter_map(|id| st.doc.layer(id)).collect();
        }
    }
    selected.iter().filter_map(|&id| st.doc.layer(id)).filter(|l| several || framed_pixels || !crate::doc_props_ui::is_background(&st.doc, l)).collect()
}

fn controls_visible(app: &PhotocraftApp, pressed: bool) -> bool {
    app.ui.tool == Tool::Move
        && app.ui.tool_options.move_show_transform
        && app.ui.view.extras
        && app.ui.transform.is_none()
        // The layer marquee moves nothing: the box follows the layers it selects (#28543).
        && (!app.canvas_tools.mover.dragging() || app.layer_box.is_some())
        && (pressed || !crate::shape_controls::editing(app))
        // A Blur Gallery dialog's canvas presses are its pins': the box would sit above them and transform the layer.
        && !crate::blur_pins::gallery_open(app)
}

fn quick_mask_frame(app: &PhotocraftApp, idx: usize, layer: Option<&BoxState>) -> Option<kurbo::Rect> {
    if app.session.active_index() != Some(idx) || !controls_visible(app, false) || crate::move_ui::floating_channel(app).is_some() {
        return None;
    }
    let b = app.quick_mask_transform_bounds()?;
    let frame = kurbo::Rect::new(f64::from(b.x0), f64::from(b.y0), f64::from(b.x1), f64::from(b.y1));
    // The placed object's rendered quad can differ from its axis-aligned content bounds.
    let coincident = layer.is_some_and(|layer| BoxState::from_rect(frame).quad.iter().all(|corner| layer.quad.contains(corner)));
    (!coincident).then_some(frame)
}

/// Move tool › Show Transform Controls: the boxes Free Transform would open on the selected
/// layers, joined into one, in document units.
pub(crate) fn frame(app: &PhotocraftApp) -> Option<kurbo::Rect> {
    framed(app, false)
}

fn framed(app: &PhotocraftApp, pressed: bool) -> Option<kurbo::Rect> {
    let st = app.session.active()?;
    if !controls_visible(app, pressed) {
        return None;
    }
    if let Some(f) = crate::move_ui::floating_channel(app) {
        let b = crate::move_ui::channel_piece_bounds(app, f)?;
        return (!b.is_empty()).then(|| kurbo::Rect::new(f64::from(b.x0), f64::from(b.y0), f64::from(b.x1), f64::from(b.y1)));
    }
    // A standalone mask or channel owns the controls even with several rows
    // selected. Quick Mask has its own overlay alongside the layer frame.
    let params = crate::transform_tool::resolved_params(app, &serde_json::Value::Null).ok()?;
    if params["target"] == "mask" || params["target"].is_object() {
        let b = photocraft_engine::channel_transform::source_bounds(&st.doc, st.active_layer, &params).ok()??;
        // A selected raster mask can be floating on its host. The box opens after the drop.
        let (dx, dy) = crate::move_ui::floating_offset(app).unwrap_or_default();
        let b = b.translate(dx, dy);
        return (!b.is_empty()).then(|| kurbo::Rect::new(f64::from(b.x0), f64::from(b.y0), f64::from(b.x1), f64::from(b.y1)));
    }
    let layers = framed_layers(app, pressed);
    if layers.is_empty() {
        return None;
    }
    // The isolated targets above have their own box. Quick Mask keeps a separate overlay.
    let lone = params["target"] == "quickMask";
    // Else the layers Free Transform's box takes, as in `begin`: a selected group's selected children left
    // out, then each layer's linked layers added, so one linked layer frames its whole link group.
    let ids = if lone {
        layers.iter().map(|l| l.id).collect()
    } else {
        let targets = photocraft_engine::transform_cmds::selection_targets(st);
        photocraft_engine::transform_cmds::box_targets(&st.doc, &targets)
    };
    // The frame the session opens on (`transform_tool::begin`), so a paragraph's controls start on its text box.
    // A lone layer with nothing to move (an emptied paragraph keeps its text box) shows none: `begin` refuses it.
    // A link group is framed whole below, so only a layer that stays alone after the links is checked here.
    let b = if let [layer] = layers.as_slice()
        && ids.len() < 2
        && matches!(&layer.content, photocraft_doc::LayerContent::Text(t) if matches!(t.shape, photocraft_doc::text::TextShape::Point))
    {
        point_controls(app, layer)?
    } else {
        if let [l] = layers.as_slice()
            && ids.len() < 2
            && photocraft_engine::transform_cmds::transform_frame(&st.doc, l).is_empty()
            // An overset paragraph has no pixels but its box moves.
            && crate::type_transform::paragraph_frame_without_ink(l).is_none()
        {
            return None;
        }
        // The box Free Transform opens on them: the content's frames joined (#20036), several layers'
        // whole (#25373).
        if lone {
            photocraft_engine::transform_cmds::transform_frame_of(&st.doc, &ids)
        } else {
            match dropped_box(app, st, &ids) {
                Some(b) => return (!b.is_empty()).then(|| kurbo_rect(b)),
                None => {
                    // The canvas box is only for a lone framed layer, so every gate `framed_layers` applies still holds.
                    let canvas = if layers.len() == 1 { crate::transform_tool::video_canvas_frame(app) } else { None };
                    canvas.unwrap_or_else(|| crate::transform_tool::several_box(&st.doc, &ids))
                }
            }
        }
    };
    if b.is_empty() {
        return None;
    }
    // Floating selected pixels are framed by their outline, as their ants are (#7538), not by the
    // selection they were cut with.
    let alone = matches!(layers.as_slice(), [l] if photocraft_engine::float_cmds::floating(st).is_some_and(|f| f.layer == Some(l.id)));
    let b = app.session.active_index().filter(|_| alone).and_then(|idx| floating_outline(app, idx)).map_or(b, |o| o.content_bounds());
    let (dx, dy) = crate::move_ui::floating_offset(app).unwrap_or((0, 0));
    let b = b.translate(dx, dy);
    if b.is_empty() {
        return None;
    }
    Some(kurbo_rect(b))
}

fn kurbo_rect(b: photocraft_geom::Rect) -> kurbo::Rect {
    kurbo::Rect::new(f64::from(b.x0), f64::from(b.y0), f64::from(b.x1), f64::from(b.y1))
}

/// The box over several layers `ids` while a piece floats: `begin` drops the piece first, so it is
/// the dropped document's. `None` when nothing floats or one layer stays alone. Placing the piece
/// costs its pixels and the controls ask every frame, so the answer is kept for the piece, its
/// offset and the layers.
fn dropped_box(app: &PhotocraftApp, st: &photocraft_engine::DocState, ids: &[photocraft_doc::LayerId]) -> Option<photocraft_geom::Rect> {
    type Memo = (std::sync::Weak<photocraft_engine::float_cmds::FloatingParts>, u64, (i32, i32), Vec<photocraft_doc::LayerId>, photocraft_geom::Rect);
    let f = photocraft_engine::float_cmds::floating(st).filter(|_| ids.len() > 1)?;
    let offset = crate::move_ui::floating_offset(app)?;
    let parts = std::sync::Arc::downgrade(&f.parts);
    let key = egui::Id::unique("transform controls box over a floating piece");
    let kept = app.ctx().data(|d| d.get_temp::<Memo>(key));
    if let Some((_, _, _, _, b)) = kept.filter(|(p, revision, at, of, _)| p.ptr_eq(&parts) && *revision == st.revision && *at == offset && of == ids) {
        return Some(b);
    }
    let extra = (offset.0.saturating_sub(f.offset.0), offset.1.saturating_sub(f.offset.1));
    let b = crate::transform_tool::several_box(&photocraft_engine::float_cmds::dropped(st, extra)?, ids);
    app.ctx().data_mut(|d| d.insert_temp::<Memo>(key, (parts, st.revision, offset, ids.to_vec(), b)));
    Some(b)
}

/// The upright bounds, in document units, of the transform box on document `idx`: the open Free Transform's as it stands
/// now, else the one Move tool › Show Transform Controls shows. `None` without a box.
pub(crate) fn shown_box(app: &mut PhotocraftApp, idx: usize) -> Option<kurbo::Rect> {
    if app.session.active_index() != Some(idx) {
        return None;
    }
    let active = app.session.active()?.doc.id;
    let quad = match &app.ui.transform {
        // Another document's box, whose commit still runs, is not shown on this one.
        Some(_) if crate::transform_tool::transform_document(app).is_some_and(|document| document != active) => return None,
        Some(transform) => transform.session.quad(),
        None => {
            let bounds = frame(app)?;
            pressed_box_start(app, bounds, false).1.quad
        }
    };
    let [a, b, c, d] = quad;
    Some(kurbo::Rect::from_points(a, b).union(kurbo::Rect::from_points(c, d)))
}

/// A lone point type layer's text box (#24195). Font changes can affect layout
/// without editing the document.
#[derive(Clone, Copy)]
pub(crate) struct PointBoxMemo {
    key: (u64, u64, photocraft_doc::LayerId, u64, bool),
    frame: photocraft_engine::transform_cmds::PointTypeFrame,
}

impl PointBoxMemo {
    /// A deferred measurement can finish without any change to the document.
    /// Include readiness in the menu facts so Free Transform follows the handles.
    pub(crate) fn menu_state(app: &PhotocraftApp) -> Option<(u64, bool, bool)> {
        if app.ui.tool != Tool::Move || !app.ui.tool_options.move_show_transform {
            return None;
        }
        let st = app.session.active_tracked()?;
        let [layer] = st.selected_layers() else { return None };
        let fonts = photocraft_text::fonts::shared_generation();
        let protection = app.session.prefs().type_.missing_glyph_protection();
        let measured = app.point_box_memo.get().is_some_and(|memo| memo.key == (st.source(), st.revision, *layer, fonts, protection));
        Some((fonts, protection, measured))
    }
}

fn point_controls(app: &PhotocraftApp, layer: &photocraft_doc::Layer) -> Option<photocraft_geom::Rect> {
    let st = app.session.active_tracked()?;
    let fonts = photocraft_text::fonts::shared_generation();
    let protection = app.session.prefs().type_.missing_glyph_protection();
    // Reopening a saved document can reuse both IDs and the initial revision.
    let key = (st.source(), st.revision, layer.id, fonts, protection);
    let frame = if let Some(memo) = app.point_box_memo.get().filter(|memo| memo.key == key) {
        memo.frame
    } else if let Some(frame) = photocraft_engine::transform_cmds::try_point_type_frame(&st.doc, layer, protection) {
        app.point_box_memo.set(Some(PointBoxMemo { key, frame }));
        frame
    } else {
        // The font scan ends on its own thread and wakes nobody; poll it as the Layers panel does rather
        // than redrawing at full rate. A busy render is short, so retry on the next frame.
        // The framework call records the wake the memoized canvas view needs to run again.
        let wait = if photocraft_text::try_shared().is_none() { 0.5 } else { 0.016 };
        craft::ui::runtime::frame::request_repaint_after(app.ctx(), wait);
        return None;
    };
    Some(match frame {
        photocraft_engine::transform_cmds::PointTypeFrame::Measured(bounds) => bounds,
        photocraft_engine::transform_cmds::PointTypeFrame::Ink => photocraft_engine::transform_cmds::content_frame(&st.doc, layer),
    })
}

/// What the Move tool's controls last read of a smart object's box, and the document state, layer and
/// revision they read it at ([`placed_controls`]).
pub(crate) struct PlacedBoxMemo {
    key: (photocraft_doc::DocId, u64, photocraft_doc::LayerId),
    shown: Option<([f64; 4], [[f64; 2]; 4])>,
}

/// The box over the single framed smart object: its source rect and where its placement puts it
/// (`smart_cmds::placed_box`), as Free Transform opens it. `None` for several layers, floating pixels
/// and any other layer. Reading the source's bounds can decode it (an SVG every time), so the answer is
/// kept for the document revision and layer it was read at. `pressed` as for [`framed_layers`].
fn placed_controls(app: &mut PhotocraftApp, pressed: bool) -> Option<([f64; 4], [[f64; 2]; 4])> {
    let (key, shown) = {
        let st = app.session.active()?;
        let layers = framed_layers(app, pressed);
        let [layer] = layers.as_slice() else { return None };
        if !matches!(layer.content, photocraft_doc::LayerContent::Smart(_))
            || photocraft_engine::float_cmds::floating(st).is_some()
            || !matches!(crate::transform_tool::resolved_params(app, &serde_json::Value::Null).ok()?["target"].as_str(), Some("pixels" | "quickMask"))
        {
            return None;
        }
        // A linked layer's box frames its whole link group, as Free Transform's does (`begin`).
        let targets = photocraft_engine::transform_cmds::selection_targets(st);
        if photocraft_engine::transform_cmds::box_targets(&st.doc, &targets) != [layer.id] {
            return None;
        }
        let key = (st.doc.id, st.revision, layer.id);
        if let Some(memo) = app.placed_box_memo.as_ref().filter(|memo| memo.key == key) {
            return memo.shown;
        }
        (key, photocraft_engine::smart_cmds::placed_box(&st.doc, layer))
    };
    app.placed_box_memo = Some(PlacedBoxMemo { key, shown });
    shown
}

#[cfg(test)]
/// The frame and starting box of the Move tool's controls: a smart object's own bounds and its
/// placement ([`placed_controls`]), else `bounds` (what [`frame`] returned) as an upright box.
pub(crate) fn box_start(app: &mut PhotocraftApp, bounds: kurbo::Rect) -> (kurbo::Rect, BoxState) {
    pressed_box_start(app, bounds, false)
}

/// [`box_start`], with `pressed` keeping the frame while the controls' own box holds a press.
fn pressed_box_start(app: &mut PhotocraftApp, bounds: kurbo::Rect, pressed: bool) -> (kurbo::Rect, BoxState) {
    match placed_controls(app, pressed) {
        Some((source, quad)) => (kurbo::Rect::new(source[0], source[1], source[2], source[3]), crate::state::placed_state(quad)),
        None => (bounds, BoxState::from_rect(bounds)),
    }
}

/// The reference application's alert when a Move-tool transform control is dragged on a frame
/// that holds the Background among other layers (measured, #11101).
pub(crate) const CONTROLS_LOCKED: &str = "Could not transform because the layer is locked.";

/// What a press on the Move tool's transform controls did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ControlsPress {
    /// Not on a control, or no session could start: the press is the Move tool's.
    Missed,
    /// A Free Transform session started; the press goes on to drive it.
    Started,
    /// Refused (e.g. a locked layer or hidden channel): the press goes nowhere else (#11101).
    Refused,
}

/// Enter Free Transform on a still click on a handle or in the rotate zone, or on the first `Begin` of the controls'
/// box: on every selected layer, as the frame shows them (#6501). With the Background among them it shows the
/// locked-layer alert and changes nothing (#11101).
pub(crate) fn begin_controls(app: &mut PhotocraftApp, ctx: &egui::Context) -> ControlsPress {
    if framed(app, true).is_none() {
        return ControlsPress::Missed;
    }
    let isolated = crate::transform_tool::resolved_params(app, &serde_json::Value::Null).is_ok_and(|params| params["target"] != "pixels");
    let background =
        !isolated && app.session.active().is_some_and(|st| photocraft_engine::transform_cmds::background_among(&st.doc, st.selected_layers()).is_some());
    if background {
        crate::transform_tool::refuse_locked(app, CONTROLS_LOCKED);
        return ControlsPress::Refused;
    }
    match crate::transform_tool::begin_from_controls(app, ctx) {
        Ok(()) => ControlsPress::Started,
        Err(e) => {
            app.ui.status = e;
            if isolated { ControlsPress::Refused } else { ControlsPress::Missed }
        }
    }
}

/// The Move tool's transform box in the accessibility tree.
const CONTROLS_LABEL: &str = "Transform controls";

/// The measured zones, in screen points. They keep their size in screen pixels at every zoom (#28325), so the distances
/// divide by the display scale, not the document zoom. Boxes too small on screen for them keep their original zones:
/// opposing outer reaches must fit without overlapping: every side of the drawn box `state` (a turned smart object's
/// placed quad, not its upright frame) must be longer than 47 screen pixels. Rotated views were not measured.
/// Half-pixel boundaries treat opposite sides symmetrically: outside the box, integer offsets 1..=12 belong to the
/// edge, 13..=24 to rotation, and 25 and beyond to Move. A corner or middle handle takes a press within 11 pixels
/// (#28327). The line itself and the inside are Move's, except near the handles (#28324).
/// At other display scales than 100 %, where nothing was measured, the edge ends at 10 and rotation at 23, and a corner
/// takes 7 outside the box.
/// A Free Transform session shares the zones ([`session_bands`]).
fn measured_bands(view: &craft::behavior::CanvasView, state: &BoxState, pixels_per_point: f32) -> Option<MeasuredBands> {
    let scale = view.zoom * f64::from(pixels_per_point);
    let quad = state.quad;
    let fits = (0..4).all(|i| quad[i].distance(quad[(i + 1) % 4]) * scale > 47.0);
    let measured = view.rotation == 0.0 && view.aspect == 1.0 && pixels_per_point.is_finite() && pixels_per_point > 0.0;
    (measured && fits).then(|| {
        let (edge, rotate) = if unscaled(pixels_per_point) { (12.5, 24.5) } else { (10.5, 23.5) };
        let [line, edge, corner, rotate, handle] = [LINE, edge, 7.5, rotate, 11.0].map(|pixels| pixels / pixels_per_point);
        MeasuredBands { line, edge, corner, rotate, handle }
    })
}

/// Whether a point is one screen pixel, as where the zones were measured.
fn unscaled(pixels_per_point: f32) -> bool {
    (pixels_per_point - 1.0).abs() < 1e-3
}

/// The zones of a Free Transform session's box over `quad`, where they were measured ([`measured_bands`], on a
/// rectangular box at a display scale of 100 %): the Move tool's, with all of the outside past the edges rotating. `None`
/// keeps the box's own zones, as for a skewed or distorted box.
/// Pass the quad the running drag began on, so a box dragged small or skew keeps the zone the press went down on.
pub(crate) fn session_bands(view: &craft::behavior::CanvasView, quad: [kurbo::Point; 4], pixels_per_point: f32) -> Option<MeasuredBands> {
    let [a, b, c, d] = quad;
    let (along, down) = (b - a, d - a);
    let (width, height) = (along.hypot(), down.hypot());
    let rectangular = (a + along + down - c).hypot() <= 1e-3 && along.dot(down).abs() <= 1e-6 * width * height;
    // A turned box is measured along its own sides, not by the bounds around it.
    let size = BoxState::from_rect(kurbo::Rect::new(0.0, 0.0, width, height));
    measured_bands(view, &size, pixels_per_point).filter(|_| rectangular && unscaled(pixels_per_point))
}

/// How far off a side's line, in screen pixels, a press still is on it.
const LINE: f32 = 0.5;

/// The zones of [`measured_bands`], in screen points from the box.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct MeasuredBands {
    /// Where an edge's zone starts, outside its line.
    pub(crate) line: f32,
    /// Where an edge's zone ends and the rotation's starts.
    pub(crate) edge: f32,
    /// Half the side of a corner's square.
    pub(crate) corner: f32,
    /// Where the rotation's zone ends.
    pub(crate) rotate: f32,
    /// How far inside the box a corner or middle handle takes a press; at 100 % display scale a corner outside too.
    pub(crate) handle: f32,
}

/// Whether the document point `at` lies on a side's line of the controls' box, where [`measured_bands`] apply. A drag from there
/// moves the layers the box frames (measured, #28324), though the pixel under it is past their right or bottom edge.
/// `view` is the pressed canvas's: another view of the document has its own zoom and rotation.
pub(crate) fn on_edge_line(app: &mut PhotocraftApp, view: &craft::behavior::CanvasView, [x, y]: [f64; 2]) -> bool {
    let Some(bounds) = framed(app, true) else { return false };
    let (_, state) = pressed_box_start(app, bounds, true);
    let Some(bands) = measured_bands(view, &state, app.ctx().pixels_per_point()) else { return false };
    let [a, b, c, d] = state.quad;
    let reach = (f64::from(bands.line) / view.zoom).powi(2);
    [(a, b), (b, c), (c, d), (d, a)]
        .into_iter()
        .any(|(from, to)| kurbo::ParamCurveNearest::nearest(&kurbo::Line::new(from, to), kurbo::Point::new(x, y), 1e-6).distance_sq <= reach)
}

/// The Move tool's controls box: `start` and `state` from [`box_start`], with the measured zones
/// ([`measured_bands`]) sized on the drawn box `state`.
fn controls_box(
    app: &PhotocraftApp,
    start: kurbo::Rect,
    state: BoxState,
    view: &craft::behavior::CanvasView,
    pixels_per_point: f32,
    id: egui::Id,
) -> TransformBox<'static> {
    let settings = crate::transform_tool::settings(app);
    let rules = BoxRules::in_mode(TransformMode::Free).with_scale(settings.scale_rule()).with_aspect_linked(settings.aspect_linked);
    let bands = measured_bands(view, &state, pixels_per_point);
    let control = TransformBox::new(CONTROLS_LABEL, Bind::given(state), start, 0.0)
        .rules(rules)
        .rotate_zone(RotateZone::Band)
        .reference_point(settings.show_reference_point)
        .inside_moves(false)
        .session_arrows(false)
        .id(id);
    if let Some(MeasuredBands { line, edge, corner, rotate, handle }) = bands {
        let control = control.control_bands(-line, edge, corner, rotate).control_handles(handle);
        if unscaled(pixels_per_point) { control.control_corners(handle) } else { control }
    } else {
        control
    }
}

/// Move › Show Transform Controls over the canvas body `rect`: a `TransformBox` on [`frame`] whose inside (except
/// within the handles' reach), outside (past the rotate bands) and arrow keys stay the Move tool's. With the Show Reference Point preference on, its
/// centre is the reference point: a drag there moves the point in a Free Transform session, not the layer (measured,
/// #18161). Off, no point is drawn and a drag there moves the layer (measured, #25467). Its first `Begin`, or a still
/// click on a corner, on an edge or in the rotate band, runs [`begin_controls`]; once a session starts, this pass's box
/// events go to the session, and from the next pass the session's `TransformOverlay`, given the same
/// [`box_id`](crate::transform_tool::box_id), carries the drag on.
pub(crate) fn show(app: &mut PhotocraftApp, ui: &mut egui::Ui, rect: egui::Rect, idx: usize, session_box_shown: bool) {
    let ignore_press = app.transform_controls_ignore_press;
    if !ui.input(|i| i.pointer.any_down()) {
        app.transform_controls_ignore_press = false;
    }
    if session_box_shown {
        return;
    }
    let id = crate::transform_tool::box_id(ui);
    // `shape_controls::editing` reads a press any canvas control holds, this box's own too: the press that began on
    // the box keeps it framed until its first `Begin` hands the drag to the Free Transform session.
    let pressed = craft::ui::runtime::pointer::held_press_in(ui.ctx(), id).is_some();
    let layer = framed(app, pressed).map(|bounds| {
        let (start, state) = pressed_box_start(app, bounds, pressed);
        (start, state)
    });
    // Only the existing layer frame participates in Move tool input and Free Transform handoff.
    if let Some(start) = quick_mask_frame(app, idx, layer.as_ref().map(|(_, state)| state)) {
        let settings = crate::transform_tool::settings(app);
        let rules = BoxRules::in_mode(TransformMode::Free).with_scale(settings.scale_rule()).with_aspect_linked(settings.aspect_linked);
        TransformBox::new(CONTROLS_LABEL, Bind::given(BoxState::from_rect(start)), start, 0.0)
            .rules(rules)
            .rotate_zone(RotateZone::Band)
            .reference_point(false)
            .inside_moves(false)
            .session_arrows(false)
            .reach(TransformReach::Shown)
            .id_salt("quick-mask-transform-controls")
            .show_at(ui, rect);
    }
    let Some((start, state)) = layer else { return };
    let Some(space) = craft::ui::canvas::canvas_space(&craft::ui::runtime::env::Env::of(ui).view()) else { return };
    // The rules a new session starts with (`TransformSession::box_rules` in Free mode), so the drag reads the same
    // before and after the hand-off.
    let out = controls_box(app, start, state, &space.view, ui.ctx().pixels_per_point(), id).show_at(ui, rect);
    if ignore_press {
        return;
    }
    if !out.edit.events.iter().any(|event| matches!(event, EditEvent::Begin { .. })) {
        // A still click on a corner, an edge or the rotate band opens the unchanged box on release, at every zoom
        // (#25468, #26897). The box reports a click on its rotate band as a click outside it. Floating pixels stay
        // drag-only: a session drops them into the layer first, a history step Escape would leave behind.
        // Any movement begins an edit, and its release then carries the edit's end: only a pass without edit events is a
        // still click.
        let on_control = matches!(out.clicked, Some((BoxPart::Corner(_) | BoxPart::Edge(_), _))) || matches!(out.apply, Some(ApplyBy::ClickOutside { .. }));
        let floating = app.session.active().is_some_and(|st| photocraft_engine::float_cmds::floating(st).is_some());
        if on_control && out.edit.events.is_empty() && !floating {
            begin_controls(app, ui.ctx());
        }
        return;
    }
    if begin_controls(app, ui.ctx()) != ControlsPress::Started {
        return;
    }
    let now = ui.input(|i| i.time);
    let settings = crate::transform_tool::settings(app);
    if let Some(t) = app.ui.transform.as_mut() {
        for event in out.edit.events.iter().cloned() {
            t.session.apply(TransformEdit::Box(event), now);
        }
        t.note_press(out.held, craft::ui::runtime::pointer::mods(ui.ctx()), &settings);
    }
}

#[cfg(test)]
#[path = "../transform_hit_zone_tests.rs"]
mod hit_zone_tests;

#[cfg(test)]
#[path = "transform_controls_zone_tests.rs"]
mod transform_controls_zone_tests;

#[cfg(test)]
#[path = "transform_controls_inside_edge_tests.rs"]
mod transform_controls_inside_edge_tests;

#[cfg(test)]
#[path = "transform_controls_zoomed_band_tests.rs"]
mod transform_controls_zoomed_band_tests;

#[cfg(test)]
#[path = "transform_controls_click_tests.rs"]
mod transform_controls_click_tests;

#[cfg(test)]
#[path = "../state/quick_mask_transform_controls_tests.rs"]
mod quick_mask_transform_controls_tests;

#[cfg(test)]
#[path = "transform_controls_locked_hidden_tests.rs"]
mod transform_controls_locked_hidden_tests;

#[cfg(test)]
#[path = "transform_controls_reference_point_tests.rs"]
mod transform_controls_reference_point_tests;

#[cfg(test)]
#[path = "transform_controls_video_layer_tests.rs"]
mod transform_controls_video_layer_tests;
