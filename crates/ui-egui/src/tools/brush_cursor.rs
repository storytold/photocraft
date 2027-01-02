//! The painting cursor of the brush tools, over the framework's `BrushCursor`.
//!
//! The app keeps one [`BrushTip`] for the brush (`PhotocraftApp::brush_tip`), rebuilt by [`sync_tip`] only when
//! a field the outline depends on changes, so the framework reuses its cursor image while the pointer moves.
//! The Pencil and the Eraser in Pencil or Block mode have no held tip: their pixel cell follows the pointer, so
//! [`cursor`] builds it per call. The Pencil's pointer is a small cross; the canvas outlines the pixels a click fills
//! under it, traced only when the brush changes ([`AliasedOutline`]).
//!
//! The ring is black over a light backdrop and white over a dark one ([`ring_tone`]), read from the displayed
//! composite around the pointer.

use craft::behavior::kurbo::{BezPath, Point, Rect, Vec2};
use craft::behavior::{CanvasView, Cursor, CursorIcon, OutlineWeight, PaintedCursor, PointerSample, RingTone};
use craft::keymap::Mods;
use craft::ui::canvas::ToolContext;
use craft::ui::canvas_controls::brush::{BrushCursor, BrushCursorOptions, BrushTip, BrushTipOutline, PaintingCursor, TipPose, TipRings};
use photocraft_engine::display_color::CanvasDisplay;
use photocraft_engine::prefs::{BrushTipOutlineWeight, PaintingCursor as PaintingPref};
use photocraft_paint::brush::{BrushSettings, Control, TipShape};
use photocraft_paint::dynamics::{StepInput, apply_pose, control_angle, pen_projection};

use crate::PhotocraftApp;
use crate::canvas::channel_view::Overlay;
use crate::state::Tool;

/// The brush fields a tip's outline depends on. The size is part of it only for a plain round tip, whose radii
/// scale with it; a traced outline is in radius units.
#[derive(Clone, PartialEq)]
pub(crate) struct TipKey {
    tip: TipShape,
    // StoredTile equality intentionally ignores full publication. Loading it can change both the traced outline
    // and sampled registration even when its content key, dimensions and eligibility fields stay the same.
    bitmap_loaded: bool,
    angle: f32,
    /// As drawn: a thin tip gets rounder as the brush shrinks.
    roundness: f32,
    hardness: f32,
    flip_x: bool,
    flip_y: bool,
    /// The size of a plain round tip, 0 for a traced one.
    size: f32,
    sampled: Option<SampledCursorKey>,
}

/// Only tips with an odd axis can change registration, and only fractional reduced sizes the diameter. Keep their eligibility in the
/// cache without keying every traced outline by size or rebuilding it on pointer moves.
#[derive(Clone, PartialEq)]
struct SampledCursorKey {
    format: Option<photocraft_color::PixelFormat>,
    /// A size the renderer may round to whole pixels, so the diameter is rebuilt with it.
    fractional_size: Option<f32>,
    /// How far the stroke turns the dab ([`engine_turn`]) while the measured mapping holds, else 0: the mapping's offset is
    /// in the turned tip's own axes, so the outline takes it turned back.
    turn: f32,
    /// The renderer's own gate reads the roundness as set, which can differ while the drawn one stays the same.
    full_roundness: bool,
    aliased: bool,
    dual: bool,
    active_shape_dynamics: bool,
    pressure_size: bool,
}

impl TipKey {
    /// The key of `b`, for a stroke whose angle from its press is `held`, or else a press now ([`cursor_view_angle`]).
    fn of(app: &PhotocraftApp, b: &BrushSettings, held: Option<f64>) -> Self {
        let turn = engine_turn(held_view_angle(app, b, held));
        Self {
            tip: (*b.tip).clone(),
            bitmap_loaded: b.tip.is_loaded(),
            angle: b.angle,
            roundness: photocraft_paint::outline::effective_roundness(b),
            hardness: b.hardness,
            flip_x: b.flip_x,
            flip_y: b.flip_y,
            size: if is_plain(b) { b.size } else { 0.0 },
            sampled: photocraft_paint::outline::sampled_cursor_source(b).map(|_| {
                // The engine's dab angle is the brush's plus the turn: only a dab left at 0 by both takes the measured mapping.
                let format = paint_format(app).filter(|_| b.angle + turn == 0.0);
                SampledCursorKey {
                    turn: if format.is_some() { turn } else { 0.0 },
                    format,
                    fractional_size: photocraft_paint::outline::fractional_reduced_size(b),
                    full_roundness: b.roundness >= 1.0,
                    aliased: b.aliased,
                    dual: b.dual_brush.enabled,
                    active_shape_dynamics: b.shape_dynamics.is_active(),
                    pressure_size: b.pressure_size,
                }
            }),
        }
    }
}

/// A round tip with no angle or flattening: the circle says it all.
fn is_plain(b: &BrushSettings) -> bool {
    matches!(*b.tip, TipShape::Round) && b.angle == 0.0 && b.roundness >= 1.0
}

/// The size and kind of the aliased cursor tip the `tool` has: the Pencil's, the Eraser's in Pencil mode, and the
/// Eraser's square Block (`true`), which takes the block size. With the stylus eraser projecting a painting tool's
/// tip, the Pencil-mode size is that tip's, unless it erases to history, which paints with the Eraser's own.
pub(crate) fn aliased(app: &PhotocraftApp, tool: Tool) -> Option<(f32, bool)> {
    if crate::eraser_ui::block_mode(app, tool) {
        return Some((crate::eraser_ui::block_size(app), true));
    }
    // A stylus eraser erases at the projected tip's size, so the cell takes it too; not while it erases to history.
    let brush = painted_brush(app, tool);
    (tool == Tool::Pencil || crate::eraser_ui::pencil_mode(app, tool)).then_some((brush.size, false))
}

/// The whole-pixel cell the [`aliased`] tip of `size` fills with the pointer at `at`, in document coordinates, and
/// whether it is outlined as a disc: from 4 px up, but not the Eraser's `block` nor a square brush tip.
pub(crate) fn aliased_cell(app: &PhotocraftApp, at: Point, size: f32, block: bool) -> (Rect, bool) {
    use photocraft_engine::paint::{block_square, grid_center, grid_square, pointer_on_grid};
    // The Block's square is the one it erases around the pointer (#17667). A square tip the brush itself carries fills
    // such a block too, around the grid point the press snaps to (`snap_aliased_tip`).
    let square_tip = !block && app.session.tools.brush.square;
    let [x0, y0, x1, y1] = if block {
        block_square(at.x, at.y, size)
    } else {
        let (x, y) = pointer_on_grid(at.x, at.y, size);
        if square_tip {
            let (x, y) = grid_center(x, y, size);
            block_square(f64::from(x), f64::from(y), size)
        } else {
            grid_square(x, y, size)
        }
    };
    let round = !block && !square_tip && crate::canvas::cursor_policy::pencil_tip_is_round(size);
    (Rect::new(x0, y0, x1, y1), round)
}

/// Whether Caps Lock swaps the Precise crosshair of `tool` for the Normal Brush Tip ring: not for the aliased tips,
/// which [`cursor`] builds with `caps_lock_precise(false)` under Precise.
pub(crate) fn caps_lock_swaps_precise(app: &PhotocraftApp, tool: Tool) -> bool {
    aliased(app, tool).is_none()
}

/// Builds the held tip for the active brush when its outline changed; a size change alone only updates the
/// diameter. Runs at the start of a pass and again just before [`cursor`], once the pass's events have started or ended a stroke, so [`cursor`] only reads. `held` is the angle from the press of
/// the stroke in progress (`PaintStroke::view_angle`), if any.
pub(crate) fn sync_tip(app: &mut PhotocraftApp, held: Option<f64>) {
    if aliased(app, app.ui.tool).is_some() {
        return;
    }
    let brush = painted_brush(app, app.ui.tool);
    let key = TipKey::of(app, brush, held);
    let size = f64::from(brush.size);
    // A fractional reduced size is in the key, so the held diameter is already its own.
    let fractional = key.sampled.as_ref().is_some_and(|sampled| sampled.fractional_size.is_some());
    // The round ring's radii are in pixels, so it is rebuilt with the size, also where it stands in for a bitmap
    // without a traceable outline (#27511).
    let fits = |tip: &BrushTip| fractional || !matches!(tip.outline, BrushTipOutline::Round { .. }) || tip.diameter == size;
    if app.brush_tip.as_ref().is_some_and(|(held, tip)| *held == key && fits(tip)) {
        if let Some((_, tip)) = app.brush_tip.as_mut().filter(|_| !fractional) {
            tip.diameter = size;
        }
    } else {
        let tip = build(brush, key.sampled.as_ref().and_then(|sampled| sampled.format), key.sampled.as_ref().map_or(0.0, |sampled| sampled.turn));
        app.brush_tip = Some((key, tip));
    }
}

/// Only regular Brush/Eraser strokes use the format-aware renderer path corrected by #19071.
/// Read the actual target (a mask/channel can differ from the document's depth), without cloning
/// or materializing it. Other tools and Erase to History retain their existing cursor.
fn paint_format(app: &PhotocraftApp) -> Option<photocraft_color::PixelFormat> {
    if !matches!(app.ui.tool, Tool::Brush | Tool::Eraser) {
        return None;
    }
    if planned_tool(app) != Some(app.ui.tool) {
        return None;
    }
    target_format(app)
}

/// The tool a press now would paint with: the History Brush for an Eraser that erases to history, which ⌥ reverses.
fn planned_tool(app: &PhotocraftApp) -> Option<Tool> {
    let alt = craft::ui::runtime::pointer::mods(app.ctx()).alt || app.ui.shell.latched.alt;
    crate::eraser_ui::planned_drag_tool(app, app.ui.tool, alt, false)
}

/// The angle in degrees by which a stroke of `tool` turns its tip in a view rotated by `rotation`, so that the tip keeps
/// its angle on the screen (#28481). Only the Brush and the Eraser in Brush mode were measured, and only in views that
/// are not flipped: everything else keeps the document's angle.
pub(crate) fn tip_view_angle(app: &PhotocraftApp, tool: Tool, rotation: f64) -> f64 {
    let measured = matches!(tool, Tool::Brush | Tool::Eraser) && aliased(app, tool).is_none() && !crate::view_cmds::flip_checked(app);
    if measured && rotation.is_finite() { rotation } else { 0.0 }
}

/// How far the running stroke, whose angle from its press is `held`, or else a press now, turns the tip of `brush` in a
/// view rotated by `rotation`: 0 for a tip that does not follow the screen.
fn cursor_view_angle(app: &PhotocraftApp, brush: &BrushSettings, rotation: f64, held: Option<f64>) -> f64 {
    // The stroke takes its dynamics from the session brush, also with a stylus eraser's borrowed tip.
    if !BrushSettings::follows_screen(&brush.tip, brush.roundness, &app.session.tools.brush.shape_dynamics) {
        return 0.0;
    }
    held.unwrap_or_else(|| planned_tool(app).map_or(0.0, |tool| tip_view_angle(app, tool, rotation)))
}

/// [`cursor_view_angle`] in the active document's view, for the stroke in progress `held` or else a press now.
fn held_view_angle(app: &PhotocraftApp, brush: &BrushSettings, held: Option<f64>) -> f64 {
    let view = app.session.active_index().and_then(|i| app.ui.views.get(i));
    match held {
        Some(_) => cursor_view_angle(app, brush, 0.0, held),
        None => view.map_or(0.0, |view| cursor_view_angle(app, brush, f64::from(view.rotation), None)),
    }
}

/// `angle` as the engine adds it to the dab's angle: single precision, less whole turns (`viewAngle` of `paint.stroke`),
/// and none when it is not a number.
fn engine_turn(angle: f64) -> f32 {
    let angle = angle as f32;
    if angle.is_finite() { angle % 360.0 } else { 0.0 }
}

/// The brush whose tip the stroke `tool` would paint now has: a stylus eraser's borrowed tip, except for an Eraser that
/// erases to history, which paints with the session brush as the History Brush does.
fn painted_brush(app: &PhotocraftApp, tool: Tool) -> &BrushSettings {
    let alt = craft::ui::runtime::pointer::mods(app.ctx()).alt || app.ui.shell.latched.alt;
    let to_history = tool == Tool::Eraser && crate::eraser_ui::planned_drag_tool(app, tool, alt, false) == Some(Tool::HistoryBrush);
    let borrowed = if to_history { None } else { crate::stylus::Stylus::eraser_tip_brush(app) };
    borrowed.unwrap_or(&app.session.tools.brush)
}

/// The brush the tip's pose is worked out from: the session brush, with the tip, roundness and size of a stylus eraser's
/// borrowed tip (`Stylus::eraser_tip_params`), whose projection the stroke decides from them. Its shape dynamics stay the
/// session brush's, as they do in the stroke.
pub(crate) fn posed_brush(app: &PhotocraftApp, tool: Tool) -> std::borrow::Cow<'_, BrushSettings> {
    use std::borrow::Cow;
    let session = &*app.session.tools.brush;
    let painted = painted_brush(app, tool);
    if std::ptr::eq(painted, session) {
        return Cow::Borrowed(session);
    }
    Cow::Owned(BrushSettings { tip: painted.tip.clone(), roundness: painted.roundness, size: painted.size, ..session.clone() })
}

/// The sample format of the surface a stroke paints into: the layer, or the mask or channel targeted instead.
fn target_format(app: &PhotocraftApp) -> Option<photocraft_color::PixelFormat> {
    let st = app.session.active()?;
    let params = serde_json::json!({"target": crate::canvas::paint_target(app)});
    photocraft_engine::channel_cmds::read_target_surface(&st.doc, st.active_layer, &params).ok().map(|surface| surface.format())
}

/// The pixels the aliased tip fills around a dab at the origin, with what they were traced for.
#[derive(Clone)]
pub(crate) struct AliasedOutline {
    key: AliasedKey,
    /// `None` for a tip that cannot be traced ([`photocraft_paint::outline::aliased_outline`]).
    rings: Option<Vec<Vec<[i32; 2]>>>,
}

/// What the pixels of an aliased dab depend on.
#[derive(Clone, PartialEq)]
struct AliasedKey {
    tip: TipShape,
    /// See [`TipKey::bitmap_loaded`].
    bitmap_loaded: bool,
    size: f32,
    angle: f32,
    roundness: f32,
    /// The hardness that picks the measured rim (`BrushSettings::pencil_rim_hardness`).
    rim: f32,
    flip: [bool; 2],
    square: bool,
    format: Option<photocraft_color::PixelFormat>,
}

/// How far under one device pixel a document pixel at exactly 100 % may come out: the view's zoom is per point, so at a
/// fractional display scale it is rounded on the way there and back. No zoom a user can tell from 100 % is this close.
const PIXEL_ROUNDING: f32 = 1e-5;

/// The boundary of the pixels a click of the aliased tip at document point `at` fills, in document units, traced again
/// only when the brush or the target's format changed. `None` while a document pixel is under a device pixel on screen,
/// where the steps cannot be told from the smooth disc, and for a tip that cannot be traced.
fn pixel_footprint(app: &mut PhotocraftApp, at: Point, view: &CanvasView, pixels_per_point: f32) -> Option<BezPath> {
    let shows_pixels = [Vec2::new(1.0, 0.0), Vec2::new(0.0, 1.0)].iter().all(|axis| view.map_vec(*axis).length() * pixels_per_point >= 1.0 - PIXEL_ROUNDING);
    if !shows_pixels || !(at.x.is_finite() && at.y.is_finite()) {
        return None;
    }
    let format = target_format(app);
    let to_history = app.ui.tool == Tool::Eraser && planned_tool(app) == Some(Tool::HistoryBrush);
    let brush = painted_brush(app, app.ui.tool);
    let size = brush.size;
    let key = AliasedKey {
        tip: (*brush.tip).clone(),
        bitmap_loaded: brush.tip.is_loaded(),
        size,
        angle: brush.angle,
        roundness: brush.roundness,
        // Erase to History has the hard rim whatever the tip's hardness, as its command paints.
        rim: if to_history { 1.0 } else { brush.hardness },
        flip: [brush.flip_x, brush.flip_y],
        // A stylus eraser's borrowed tip (`Stylus::eraser_tip_params`) leaves the stroke this flag of the tool's own brush.
        square: app.session.tools.brush.square,
        format,
    };
    if app.aliased_outline.as_ref().is_none_or(|held| held.key != key) {
        let brush = BrushSettings { pencil_rim_hardness: Some(key.rim), square: key.square, ..brush.clone() };
        let rings = photocraft_paint::outline::aliased_outline(&brush, format);
        app.aliased_outline = Some(AliasedOutline { key, rings });
    }
    let rings = app.aliased_outline.as_ref()?.rings.as_ref()?;
    // The dab lands on the pixel grid, where the press puts it (`strokes::aliased_point`), so its pixels move by whole ones.
    let (x, y) = photocraft_paint::pointer_on_grid(at.x, at.y, size);
    let ((cx, cy), (ox, oy)) = (photocraft_paint::grid_center(x, y, size), photocraft_paint::grid_center(0.0, 0.0, size));
    let (dx, dy) = (f64::from(cx - ox), f64::from(cy - oy));
    // In an upright view every side lies on whole device pixels, so the line stays crisp at any zoom.
    let snap = |p: Point| {
        if !view.axis_aligned() {
            return p;
        }
        let on_screen = view.to_screen(p).to_vec2() * pixels_per_point;
        view.to_doc((on_screen.round() / pixels_per_point).to_pos2())
    };
    let mut path = BezPath::new();
    for ring in rings {
        for (i, [x, y]) in ring.iter().enumerate() {
            let p = snap(Point::new(f64::from(*x) + dx, f64::from(*y) + dy));
            if i == 0 {
                path.move_to(p);
            } else {
                path.line_to(p);
            }
        }
        path.close_path();
    }
    Some(path)
}

/// The tip of `brush`: two circles for a plain round tip, else the engine's traced outlines. `turn` is how far the cursor's
/// pose turns the tip on top of the brush's angle ([`SampledCursorKey::turn`]): the dab is measured at the sum of both.
fn build(brush: &BrushSettings, format: Option<photocraft_color::PixelFormat>, turn: f32) -> BrushTip {
    let turned;
    let measured = if turn == 0.0 {
        brush
    } else {
        turned = BrushSettings { angle: brush.angle + turn, ..brush.clone() };
        &turned
    };
    let size = f64::from(photocraft_paint::outline::sampled_cursor_size(measured, format));
    if !is_plain(brush)
        && let (Some(mut normal), Some(mut full)) = (photocraft_paint::outline::tip_outline(brush, false), photocraft_paint::outline::tip_outline(brush, true))
    {
        if let Some(mut offset) = photocraft_paint::outline::sampled_cursor_offset(measured, format) {
            if turn != 0.0 {
                // The pose turns the outline and the offset with it, so the offset goes in turned back.
                let pose = TipPose::pen(f64::from(turn), None);
                let back = Vec2::new(f64::from(offset[0]), f64::from(offset[1]));
                offset = [back.dot(pose.x_axis) as f32, back.dot(pose.y_axis) as f32];
            }
            for point in normal.iter_mut().chain(full.iter_mut()).flatten() {
                // Keep an already-correct even axis bit-exact, including signed zero.
                for (value, delta) in point.iter_mut().zip(offset) {
                    if delta != 0.0 {
                        *value += delta;
                    }
                }
            }
        }
        return BrushTip::new(size, BrushTipOutline::traced(TipRings::new(normal), TipRings::new(full)));
    }
    // The reference application's rings for a round tip of radius r, fitted to its outer widths at 100 % zoom, which
    // include about 3 px of stroke (#16831, #25362, #25431). Each ring has a soft and a hard end with the hardness mixing
    // them; at a soft end the larger of two lines counts, the first for small tips and the second for large ones:
    // - Normal, a little inside the nominal edge: soft 40 px -> 31, 100 -> 78, 2000 -> 1565; hard 40 px -> 41, 1000 -> 999,
    //   2000 -> 1999, with a share that grows with the log of the size from 40 to 2000 px.
    // - Full Size, out to most of the soft falloff: soft 20 px -> 33, 40 -> 65, 1000 -> 1649; hard at the nominal edge. It
    //   may cut through the dab's faint outer tail.
    // Normal is not clamped: a plain round tip under 5 points across shows at its own size inside the framework's
    // small-tip arms (#13602, #28576), unless a tilted pen flattens or lengthens it.
    let radius = size / 2.0;
    let hardness = f64::from(brush.hardness).clamp(0.0, 1.0);
    let mix = |soft: f64, hard: f64| soft + (hard - soft) * hardness;
    let large = ((size.max(40.0) / 40.0).ln() / 50.0_f64.ln()).clamp(0.0, 1.0);
    if !is_plain(brush) {
        // A shaped or angled tip with nothing to trace keeps the placeholder ring it had before #25431, which only
        // measured plain round tips.
        let normal = radius * (0.68 + 0.30 * hardness + large * (0.101 - 0.083 * hardness));
        let full = (radius * (1.0 + 0.5 * (1.0 - hardness))).max(normal);
        return BrushTip::new(size, BrushTipOutline::round(normal, full));
    }
    let normal = mix((0.68 * radius).max(0.7825 * radius - 1.5), radius * (0.98 + 0.018 * large));
    let full = mix((1.5 * radius).max(1.65 * radius - 2.0), radius).max(normal);
    BrushTip::new(size, BrushTipOutline::round(normal, full))
}

/// The tip's axes for the pen's pose, in document space before the view: the brush angle from the shape dynamics
/// (pen tilt or barrel rotation), plus the barrel rotation and the tip's projection along the tilt under Brush Projection. Upright
/// without shape dynamics or a pen. `view_angle` turns the tip against the view ([`cursor_view_angle`]).
pub(crate) fn pose(brush: &BrushSettings, pen: Option<PointerSample>, view_angle: f64) -> TipPose {
    let sd = &brush.shape_dynamics;
    let Some(pen) = pen.filter(|_| sd.enabled) else { return TipPose::pen(view_angle, None) };
    let pen = pen.sanitized();
    let point = apply_pose(
        brush,
        photocraft_paint::StrokePoint {
            pressure: pen.pressure.clamp(0.0, 1.0),
            tilt_x: pen.tilt[0].to_degrees(),
            tilt_y: pen.tilt[1].to_degrees(),
            rotation: pen.rotation.to_degrees(),
            ..Default::default()
        },
    );
    let step = StepInput { point, direction: 0.0, initial_direction: 0.0, step: 0, path: 0.0, timed: false };
    let mut angle = match sd.angle.control {
        Control::PenTilt | Control::Rotation => control_angle(sd.angle.control, sd.angle.fade_steps, &step),
        _ => 0.0,
    };
    if sd.brush_projection {
        angle += point.rotation;
    }
    // The factor the painted dab has, along the lean (the engine's angle is y up). The ring is the nominal size, so
    // the cap on its length is the nominal size's too, whatever the pressure.
    let (lean, scale) = pen_projection(brush, &point, brush.size);
    let (sin, cos) = f64::from(lean).sin_cos();
    let along = Vec2::new(cos, -sin);
    let project = |axis: Vec2| axis + along * (axis.dot(along) * (f64::from(scale) - 1.0));
    let turned = TipPose::pen(f64::from(angle) + view_angle, None);
    TipPose::new(project(turned.x_axis), project(turned.y_axis))
}

/// How far from 1 the length of an axis of a pose that only turns the tip may come out.
const TURN_ROUNDING: f64 = 1e-3;

/// Whether `pose` shortens or lengthens the tip (a tilted pen under Brush Projection) rather than only turning it.
fn reshapes(pose: &TipPose) -> bool {
    [pose.x_axis, pose.y_axis].iter().any(|axis| (axis.length() - 1.0).abs() > TURN_ROUNDING)
}

/// Preferences › Cursors › Painting Cursors as the framework names it.
fn painting_cursor(pref: PaintingPref) -> PaintingCursor {
    match pref {
        PaintingPref::Standard => PaintingCursor::Standard,
        PaintingPref::Precise => PaintingCursor::Precise,
        PaintingPref::NormalTip => PaintingCursor::NormalBrushTip,
        PaintingPref::FullSizeTip => PaintingCursor::FullSizeBrushTip,
    }
}

/// The brightness (Rec.601 luma of the sRGB values, 0 to 1) at and above which the ring is black: the reference
/// application shows grey 102 white, grey 103 and green 0,174,0 (luma 102.1) black.
const DARK_RING_LUMA: f32 = 102.1 / 255.0;
/// The ring reads a square of this many screen pixels on each side of the hotspot's pixel, at 100 % and below in
/// document pixels: a 10 px light square centred under the pointer on black is too small to turn the ring black, a
/// 60 px one is not.
const BACKDROP_REACH: f32 = 32.0;
/// How soon a pass looks again for the answer of a read still running, in seconds. The canvas is a memoized view: a
/// repaint the worker thread asks for replays its last run, so the run that takes the answer is asked for from inside
/// the canvas while a read runs.
const READ_POLL_SECONDS: f64 = 0.03;

/// What the last [`ring_tone`] read: the document, its revision, the hotspot's pixel, the reach in document pixels and
/// the luma transparency shows.
#[derive(Clone, Copy, PartialEq)]
pub(crate) struct BackdropKey {
    doc: u64,
    revision: u64,
    pixel: [i64; 2],
    reach: i32,
    clear: u32,
    display: u64,
    channel: Option<(u64, Option<photocraft_doc::LayerId>)>,
}

/// What [`ring_tone`] keeps between passes: the last answer with the key it was read for, and the read still
/// running on a worker thread (at most one).
#[derive(Default)]
pub(crate) struct RingBackdrop {
    seen: Option<(BackdropKey, RingTone)>,
    pending: Option<(BackdropKey, std::sync::Arc<std::sync::Mutex<Option<RingTone>>>)>,
    /// Tests read on the calling thread unless they set this: a cursor compared between passes then does not depend on
    /// when the worker finishes.
    #[cfg(test)]
    pub(crate) on_worker: bool,
}

impl RingBackdrop {
    /// Whether a read is still running on the worker thread.
    #[cfg(test)]
    pub(crate) fn is_reading(&self) -> bool {
        self.pending.as_ref().is_some_and(|(_, result)| result.lock().unwrap_or_else(std::sync::PoisonError::into_inner).is_none())
    }

    /// Whether a read was started that the ring has not taken yet, finished or not.
    #[cfg(test)]
    pub(crate) fn is_pending(&self) -> bool {
        self.pending.is_some()
    }
}

/// Rec.601 luma of straight sRGB `rgb`.
fn luma([r, g, b]: [f32; 3]) -> f32 {
    0.299 * r + 0.587 * g + 0.114 * b
}

/// The ring's look for the `side` by `side` pixel square at `shown` of `doc`: black when more than half of its
/// pixels are light. Composites the square, which on a layer with effects can take seconds (their maps are built over
/// the whole layer), so it never runs on the UI thread.
fn read_tone(
    doc: &photocraft_doc::Document,
    shown: photocraft_geom::Rect,
    side: i64,
    clear: f32,
    display: Option<&CanvasDisplay>,
    channel: Option<&Overlay>,
) -> RingTone {
    let light = if shown.is_empty() {
        0
    } else {
        let overlay = channel.and_then(|channel| channel.render(doc, shown, 1));
        // A view in place of the composite has only the checkerboard under it.
        let alone = channel.is_some_and(Overlay::replaces_composite);
        match overlay.as_deref() {
            Some(pixels) if alone => pixels.iter().filter(|p| p.intensity() + clear * (1.0 - f32::from(p.a()) / 255.0) >= DARK_RING_LUMA).count(),
            Some(pixels) if pixels.iter().all(|p| p.a() == 255) => pixels.iter().filter(|p| p.intensity() >= DARK_RING_LUMA).count(),
            overlay => composite_light_pixels(doc, shown, clear, display, overlay),
        }
    };
    if (light as i64) * 2 > side * side { RingTone::Dark } else { RingTone::Light }
}

fn composite_light_pixels(
    doc: &photocraft_doc::Document,
    shown: photocraft_geom::Rect,
    clear: f32,
    display: Option<&CanvasDisplay>,
    overlay: Option<&[egui::Color32]>,
) -> usize {
    let composite = photocraft_compose::render(doc, shown);
    let is_light = |i: usize, [r, g, b, a]: [f32; 4]| {
        let alpha = a.clamp(0.0, 1.0);
        let base = luma([r, g, b]) * alpha + clear * (1.0 - alpha);
        // The canvas overlay is already premultiplied. Only the backdrop takes the remaining alpha.
        let shown = overlay.and_then(|pixels| pixels.get(i)).map_or(base, |p| p.intensity() + base * (1.0 - f32::from(p.a()) / 255.0));
        shown >= DARK_RING_LUMA
    };
    if let Some(display) = display.filter(|d| !d.is_identity()) {
        let shown = display.to_rgba8(&composite);
        shown.pixels.as_chunks::<4>().0.iter().enumerate().filter(|&(i, rgba)| is_light(i, rgba.map(|v| f32::from(v) / 255.0))).count()
    } else {
        composite.px.iter().enumerate().filter(|&(i, &rgba)| is_light(i, rgba)).count()
    }
}

/// The ring's look at the pointer: black ([`RingTone::Dark`]) when at least half of the square around the hotspot's
/// pixel is at or above [`DARK_RING_LUMA`] in the displayed composite, white ([`RingTone::Light`]) otherwise. Pixels
/// off the canvas count as the dark pasteboard; transparency counts as the checkerboard it shows. A stroke in progress
/// (`stroking`: the tool's own stroke state, which is out of the app while the tool runs) keeps the look it started
/// with. The answer is kept until the pointer reaches another pixel or the document, display or channel view changes,
/// so a move within one pixel composites nothing. The composite runs on a worker thread (a layer with effects can
/// take seconds to build its maps after each stroke): until it arrives the ring keeps the look it had, and the canvas
/// runs again every [`READ_POLL_SECONDS`] to take it.
pub(crate) fn ring_tone(app: &mut PhotocraftApp, cx: &ToolContext<'_>, stroking: bool) -> RingTone {
    // A finished read is taken first, whichever pixel it was for: it is the newest answer there is.
    let done = app
        .ring_backdrop
        .pending
        .as_ref()
        .and_then(|(asked, result)| result.lock().unwrap_or_else(std::sync::PoisonError::into_inner).map(|tone| (*asked, tone)));
    if let Some(done) = done {
        app.ring_backdrop.seen = Some(done);
        app.ring_backdrop.pending = None;
    }
    let held = app.ring_backdrop.seen.map_or(RingTone::Light, |(_, tone)| tone);
    if stroking || crate::canvas::paint_tool::stroking(app).is_some() {
        return held;
    }
    let (Some(space), Some(pointer), Some(st)) = (cx.space(), cx.pointer.as_ref(), app.session.active()) else { return RingTone::Light };
    let at = space.view.to_doc(pointer.pos);
    if !(at.x.is_finite() && at.y.is_finite()) {
        return RingTone::Light;
    }
    let zoom = app.current_zoom();
    let reach = if zoom.is_finite() && zoom > 1.0 { (BACKDROP_REACH / zoom).ceil() } else { BACKDROP_REACH } as i32;
    // The checkerboard's two colours average to what a transparent pixel shows; no checkerboard shows white.
    let transparency = &app.session.prefs().transparency_and_gamut;
    let clear = if transparency.square().is_some() {
        let [a, b] = transparency.colors().map(|c| luma(c.map(|v| f32::from(v) / 255.0)));
        (a + b) / 2.0
    } else {
        1.0
    };
    // Saturating float-to-int casts: a point far off the canvas still names a pixel, which then reads only pasteboard.
    let pixel = [at.x.floor() as i64, at.y.floor() as i64];
    let output = crate::monitor_status::view_display(app, app.ctx());
    let (display, display_key) = crate::canvas::canvas_display(app, &st.doc, output);
    let channel = app.session.active_index().and_then(|idx| Overlay::of(app, idx, &st.doc, output));
    let channel_key = channel.as_ref().map(|overlay| (overlay.key, st.active_layer));
    let key = BackdropKey { doc: st.doc.id.0, revision: st.revision, pixel, reach, clear: clear.to_bits(), display: display_key, channel: channel_key };
    if let Some((seen, tone)) = app.ring_backdrop.seen
        && seen == key
    {
        return tone;
    }
    // One read at a time: the look stays as it was until the running one arrives.
    if app.ring_backdrop.pending.is_some() {
        craft::ui::runtime::frame::request_repaint_after(app.ctx(), READ_POLL_SECONDS);
        return held;
    }
    let side = i64::from(reach) * 2 + 1;
    let clamp = |v: i64| v.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32;
    let area = photocraft_geom::Rect::new(
        clamp(pixel[0].saturating_sub(i64::from(reach))),
        clamp(pixel[1].saturating_sub(i64::from(reach))),
        clamp(pixel[0].saturating_add(i64::from(reach) + 1)),
        clamp(pixel[1].saturating_add(i64::from(reach) + 1)),
    );
    let shown = area.intersect(&st.doc.bounds());
    let channel = channel.map(std::sync::Arc::new);
    // Under View › Show Active Layer Only the ring reads the layers the canvas draws (#9705); the display key carries the
    // view, so the read is taken again when it changes.
    let drawn = st
        .active_layer
        .filter(|_| st.active_layer_only)
        .and_then(|layer| photocraft_engine::select_extra_cmds::active_layer_only(&st.doc, &st.doc, layer))
        .map_or_else(|| st.doc.clone(), std::sync::Arc::new);
    #[cfg(test)]
    if !app.ring_backdrop.on_worker {
        let tone = read_tone(&drawn, shown, side, clear, display.as_deref(), channel.as_deref());
        app.ring_backdrop.seen = Some((key, tone));
        return tone;
    }
    let doc = drawn.clone();
    let result = std::sync::Arc::new(std::sync::Mutex::new(None));
    let shared = result.clone();
    let worker_display = display.clone();
    let worker_channel = channel.clone();
    let started = std::thread::Builder::new().name("brush-ring-backdrop".into()).spawn(move || {
        let read = || read_tone(&doc, shown, side, clear, worker_display.as_deref(), worker_channel.as_deref());
        let tone = std::panic::catch_unwind(std::panic::AssertUnwindSafe(read)).unwrap_or(RingTone::Light);
        *shared.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(tone);
    });
    if started.is_err() {
        // No thread to read on (the web build): read here.
        let tone = read_tone(&drawn, shown, side, clear, display.as_deref(), channel.as_deref());
        app.ring_backdrop.seen = Some((key, tone));
        return tone;
    }
    app.ring_backdrop.pending = Some((key, result));
    craft::ui::runtime::frame::request_repaint_after(app.ctx(), READ_POLL_SECONDS);
    held
}

/// Preferences › Cursors › Brush Tip Outline as the framework names it.
pub(crate) fn outline_weight(pref: BrushTipOutlineWeight) -> OutlineWeight {
    match pref {
        BrushTipOutlineWeight::Thin => OutlineWeight::Thin,
        BrushTipOutlineWeight::Normal => OutlineWeight::Normal,
        BrushTipOutlineWeight::Bold => OutlineWeight::Bold,
        BrushTipOutlineWeight::ExtraBold => OutlineWeight::ExtraBold,
    }
}

/// The Pencil's pointer: only the small cross of a brush ring, on the hotspot. The pixels it fills move by whole pixels,
/// so they cannot say where in a pixel the pointer is (#27044).
fn pencil_cross(tone: RingTone) -> Cursor {
    Cursor::Painted(PaintedCursor::outline(Vec::new()).marked(true, None).toned(tone))
}

/// The widest brush outline, in screen pixels, that the reference application draws; a wider tip shows the precise
/// crosshair instead (#25361).
const MAX_OUTLINE_PX: f32 = 2000.0;
/// Rounding the view's zoom may add to a tip that is exactly at the limit, in screen pixels.
const LIMIT_SLACK_PX: f32 = 0.01;

/// `options` with the size limit as the framework takes it, in screen points. Only the two brush tip cursors have it:
/// under Precise, Caps Lock shows the brush tip, and whether that has a limit was not measured.
fn limit_outline(options: BrushCursorOptions, painting: PaintingPref, pixels_per_point: f32) -> BrushCursorOptions {
    match painting {
        PaintingPref::NormalTip | PaintingPref::FullSizeTip => options.max_outline((MAX_OUTLINE_PX + LIMIT_SLACK_PX) / pixels_per_point),
        PaintingPref::Standard | PaintingPref::Precise => options,
    }
}

/// The cursor of the active painting tool over the canvas. Reads the tip [`sync_tip`] built; with no view or no
/// tip it is the system arrow. `stroke` is the running stroke's modifiers, whose sign Quick Selection's ring keeps until the
/// release, and `view_angle` the angle its press gave the tip; the ring takes the [`ring_tone`] of the backdrop, held
/// during a stroke.
pub(crate) fn cursor(app: &mut PhotocraftApp, cx: &ToolContext<'_>, stroke: Option<Mods>, view_angle: Option<f64>) -> Cursor {
    let painting = stroke.is_some();
    let arrow = Cursor::System(CursorIcon::Default);
    let Some(space) = cx.space() else { return arrow };
    let tool = app.ui.tool;
    // "Choose an object" on the Adjustment Brush: the pointer is Object Selection's, the crosshair
    // with the small dotted square at its lower right, instead of the brush tip (#17619).
    if crate::adjustment_brush::choosing(app, tool) {
        return crate::canvas::cursor_policy::object_selection_cursor(None, cx.precise());
    }
    let prefs = &app.session.prefs().cursors;
    let options = BrushCursorOptions::new(painting_cursor(prefs.painting))
        .show_only_crosshair_while_painting(prefs.show_only_crosshair_while_painting)
        .outline_weight(outline_weight(prefs.brush_tip_outline))
        .caps_lock_precise(true);
    let options = limit_outline(options, prefs.painting, space.pixels_per_point);
    let option = cx.mods.alt || app.ui.shell.latched.alt;
    let resize = super::brush_resize::PaintResize::chord(tool, craft::behavior::PointerButton::Primary, cx.mods);
    if crate::canvas::cursor_policy::source_target(tool, option, resize, prefs.painting, cx.caps_lock) {
        return crate::canvas::cursor_policy::sample_target();
    }
    if painting && prefs.no_cursor_while_painting && !prefs.show_only_crosshair_while_painting && !cx.caps_lock {
        return Cursor::Painted(PaintedCursor::Hidden);
    }
    let centre = crate::canvas::cursor_policy::brush_tip_centre(tool, option, prefs.show_crosshair_in_brush_tip);
    // The framework's Standard cursor is the tool's icon.
    let icon = crate::icons::tool_icon(tool);
    if let Some((size, block)) = aliased(app, tool) {
        // The whole-pixel cell the dab fills at the pointer; without a pointer there is nothing to outline.
        let Some(pointer) = cx.pointer.as_ref() else { return arrow };
        let at = space.view.to_doc(pointer.pos);
        let (cell, round) = aliased_cell(app, at, size, block);
        let tip = BrushTip::new(f64::from(size), BrushTipOutline::pixels(cell, round));
        // The Eraser's Block square stays as it is with Caps Lock on; Brush and Pencil mode and the Pencil keep
        // the precise crosshair (#17697). Under Precise, Caps Lock would swap to the Normal Brush Tip; the Pencil and
        // the Eraser's Pencil mode keep Precise's crosshair.
        let options = if block || prefs.painting == PaintingPref::Precise { options.caps_lock_precise(false) } else { options };
        // A cell small enough for the framework's small tip draws it in the backdrop's tone, like the round ring.
        let tone = ring_tone(app, cx, painting);
        // Show Crosshair in Brush Tip swaps the Block's square for the crosshair; the Pencil has its cross without it.
        let brush = BrushCursor::new(&tip).centre(block && centre).painting(painting).icon(icon).tone(tone);
        let cursor = brush.cursor(cx, &options, &space.view);
        // The framework hides the pointer for a cell as wide as the crosshair and leaves the cell to the tool: the
        // canvas shows it after the tools run (`brush_feedback::show_tip_cell`).
        if cursor == Cursor::Painted(PaintedCursor::Hidden) {
            use crate::tools::brush_feedback::{TipCellOutline, TipFootprint};
            if !block && let Some(path) = pixel_footprint(app, at, &space.view, space.pixels_per_point) {
                app.tip_cell = Some(TipFootprint::Pixels(path));
                return pencil_cross(tone);
            }
            let square_pixels = (space.view.aspect - 1.0).abs() <= f64::EPSILON;
            let boxed = space.view.axis_aligned() && (!round || square_pixels);
            app.tip_cell = Some(TipFootprint::Cell(TipCellOutline { cell, round, boxed }));
            if !block {
                return pencil_cross(tone);
            }
        }
        return cursor;
    }
    if app.brush_tip.is_none() {
        return arrow;
    }
    let tone = ring_tone(app, cx, painting);
    let Some((_, tip)) = &app.brush_tip else { return arrow };
    let brush = posed_brush(app, tool);
    let view_angle = cursor_view_angle(app, &brush, space.view.rotation, view_angle);
    let pose = pose(&brush, cx.pointer.as_ref().map(|p| p.sample), view_angle);
    // The brush the tip was built from: only a plain round one shows small under 5 points across (#28576). A ring standing
    // in for a shaped tip, or one a tilted pen flattens or lengthens, keeps the framework's limit of 3.
    let plain = is_plain(painted_brush(app, tool)) && !reshapes(&pose);
    let cursor = BrushCursor::new(tip).round_brush(plain).pose(pose).centre(centre).painting(painting).icon(icon).tone(tone).cursor(cx, &options, &space.view);
    // Quick Selection's sign takes the place of the ring's centre mark, and stands beside the arms of a small tip. The icon and
    // crosshair the other Painting Cursors settings or Caps Lock give were not measured and stay as they are.
    let held = stroke.filter(|_| tool == Tool::QuickSelection).unwrap_or(Mods { alt: option, shift: cx.mods.shift || app.ui.shell.latched.shift, ..cx.mods });
    match (cursor, crate::canvas::cursor_policy::quick_selection_badge(app, held)) {
        (Cursor::Painted(ring), Some(badge)) => Cursor::Painted(ring.marked(false, Some(badge))),
        (cursor, _) => cursor,
    }
}

#[cfg(test)]
#[path = "brush_ring_backdrop_tests.rs"]
mod brush_ring_backdrop_tests;
#[cfg(test)]
#[path = "../canvas/eraser_block_caps_lock_cursor_tests.rs"]
mod eraser_block_caps_lock_cursor_tests;

#[cfg(test)]
#[path = "sampled_cursor_hotspot_tests.rs"]
mod sampled_cursor_hotspot_tests;

#[cfg(test)]
#[path = "brush_cursor_small_tip_limit_tests.rs"]
mod brush_cursor_small_tip_limit_tests;

#[cfg(test)]
#[path = "brush_cursor_hard_small_tip_tests.rs"]
mod brush_cursor_hard_small_tip_tests;

#[cfg(test)]
#[path = "../canvas/brush_tip_outline_tests.rs"]
mod brush_tip_outline_tests;

#[cfg(test)]
#[path = "../canvas/pencil_tip_cell_tests.rs"]
mod pencil_tip_cell_tests;

#[cfg(test)]
#[path = "../canvas/pencil_cursor_cross_tests.rs"]
mod pencil_cursor_cross_tests;

#[cfg(test)]
#[path = "../canvas/no_cursor_while_painting_tests.rs"]
mod no_cursor_while_painting_tests;

#[cfg(test)]
#[path = "brush_cursor_soft_size_tests.rs"]
mod brush_cursor_soft_size_tests;

#[cfg(test)]
#[path = "brush_cursor_large_size_limit_tests.rs"]
mod brush_cursor_large_size_limit_tests;

#[cfg(test)]
#[path = "brush_cursor_soft_ring_size_tests.rs"]
mod brush_cursor_soft_ring_size_tests;
