//! Live on-canvas brush size preview while resizing the brush from a UI control: the Brush Preset
//! picker (canvas right-click or options bar), the Brushes panel, Brush Settings › Brush Tip
//! Shape, or a tool bar's Size field.
//!
//! While a slider/scrub/ellipse drag runs — or briefly after a discrete step (keyboard arrow,
//! track click, typed value, Flip X/Y toggle) — the active canvas paints the brush tip's actual
//! outline at the canvas's current displayed zoom, rotation, flip and pixel aspect ratio, using
//! the same contour rules and outline weight as [`crate::brush_cursor`]. Beside a Brush Preset
//! picker popover it sits on the wider side of the open canvas next to the picker's head
//! (preferring the left when equal) so the picker never hides the tip whenever either side fits;
//! from docked panels or tool bars it sits at the centre of the active canvas.
//!
//! Painting happens onto the active canvas's layer after the options bar, document area and docked
//! panels have all run for the pass, clipped to the canvas body (`body.rect`): zero-frame lag from
//! every control, above the document picture, under floating popovers/menus, and without
//! invalidating settled memoized views.

use craft::behavior::kurbo::Vec2 as DocVec2;
use craft::behavior::{CanvasView, EditEvent, EditEvents, GestureId, OutlineWeight, PaintedCursor};
use craft::ui::canvas_controls::brush::BrushTipOutline;
use craft::ui::primitives::{PaintShape, ellipse, outline_with};
use craft::ui::style::StyleCx;
use egui::{Color32, CornerRadius, LayerId, Pos2, Rect, Shape, Stroke, Vec2, ViewportId, pos2, vec2};
use photocraft_doc::DocId;
use photocraft_engine::prefs::PaintingCursor as PaintingPref;

use crate::PhotocraftApp;
use crate::state::Tool;

/// How long a discrete step (keyboard arrow, track click, typed entry) keeps the preview on screen,
/// in seconds.
pub(crate) const PULSE_SECONDS: f64 = 0.65;
/// Safety timeout for a drag whose `Commit`/`Cancel` was never delivered (for example a panel
/// hidden mid-drag or mid-wheel-run), only checked once no pointer button is held.
pub(crate) const DRAG_IDLE_TIMEOUT: f64 = 1.0;
/// Vertical offset from a popover's top edge to the middle of its Size / tip head.
const HEAD_CENTER_OFFSET: f32 = 56.0;
/// Two mapped tip axes are equal and perpendicular within this share of their squared length.
const ISOTROPY_TOLERANCE: f32 = 0.001;

/// Which UI control owns the running brush-size preview.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PreviewSource {
    /// Canvas right-click Brush Preset picker (`brush_picker::show_at`).
    CanvasPicker,
    /// Options bar Brush Preset picker (`brush_picker::show_field`).
    OptionsPicker,
    /// Brushes panel (`panels/brush_panel/brushes.rs`).
    BrushesPanel,
    /// Brush Settings › Brush Tip Shape (`panels/brush_sections.rs`).
    BrushSettings,
    /// Contextual task bar Size field (`tools/adjustment_brush.rs`).
    TaskBar,
}

/// Where the preview anchors on the active canvas.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum PreviewAnchor {
    /// Beside an open Brush Preset picker popover (in screen points).
    Popover(Rect),
    /// At the centre of the active canvas body.
    Center,
}

/// The active canvas's paint target, recorded by `document_display::show` for the active document's
/// primary canvas.
#[derive(Clone, Copy, Debug)]
pub(crate) struct CanvasTarget {
    pub(crate) doc_id: DocId,
    pub(crate) view: CanvasView,
    pub(crate) rect: Rect,
    pub(crate) layer: LayerId,
    pub(crate) viewport: ViewportId,
    pub(crate) pass: (u64, ViewportId),
    pub(crate) ppp: f32,
}

/// How long the active preview lasts.
#[derive(Clone, Copy, Debug)]
enum PreviewKind {
    /// Held while a slider, label scrub, tip ellipse or wheel gesture runs.
    Drag { id: GestureId, last_at: f64 },
    /// Brief display after a discrete `Set` (keyboard step, typed value, single track click).
    Pulse { until: f64 },
}

/// An active preview request.
#[derive(Clone, Copy, Debug)]
struct ActivePreview {
    source: PreviewSource,
    anchor: PreviewAnchor,
    kind: PreviewKind,
    tool: Tool,
}

/// App-level state of the brush size reference preview, kept in `PhotocraftApp::brush_size_preview`.
#[derive(Default)]
pub(crate) struct BrushSizePreview {
    active: Option<ActivePreview>,
    target: Option<CanvasTarget>,
    last_painted: Option<(u64, ViewportId)>,
    #[cfg(test)]
    last_centre: Option<Pos2>,
}

/// Whether `tool` currently paints with a resizable brush tip.
fn tool_has_brush(app: &PhotocraftApp, tool: Tool) -> bool {
    !crate::eraser_ui::block_mode(app, tool) && crate::paint_mouse::has_brush_picker(tool)
}

impl BrushSizePreview {
    /// Records the active document's primary canvas target for this pass.
    pub(crate) fn record_canvas(&mut self, target: CanvasTarget) {
        self.target = Some(target);
    }

    /// Whether a preview is currently armed.
    #[cfg(test)]
    pub(crate) fn active(&self) -> bool {
        self.active.is_some()
    }

    /// The screen centre where the preview last painted, for tests.
    #[cfg(test)]
    pub(crate) fn last_centre(&self) -> Option<Pos2> {
        self.last_centre
    }

    /// Feeds one edit stream (`Size`, `Hardness`, `Angle`, `Roundness` or `TipEllipse`) into the
    /// preview state.
    pub(crate) fn note_events<T>(&mut self, ctx: &egui::Context, tool: Tool, source: PreviewSource, anchor: PreviewAnchor, events: &EditEvents<T>) {
        if events.is_empty() {
            return;
        }
        let now = ctx.input(|i| i.time);
        for event in events.iter() {
            match event {
                EditEvent::Begin { id, .. } | EditEvent::Update { id, .. } => {
                    self.active = Some(ActivePreview { source, anchor, kind: PreviewKind::Drag { id: *id, last_at: now }, tool });
                }
                EditEvent::Commit { id, .. } | EditEvent::Cancel { id, .. } => {
                    if let Some(active) = self.active {
                        let matches_drag = matches!(active.kind, PreviewKind::Drag { id: held, .. } if held == *id);
                        if matches_drag || active.source == source {
                            self.active = None;
                        }
                    }
                }
                EditEvent::Set { .. } => {
                    // Don't replace an active drag gesture with a short pulse.
                    let in_drag = matches!(self.active, Some(ActivePreview { kind: PreviewKind::Drag { .. }, .. }));
                    if !in_drag {
                        self.active = Some(ActivePreview { source, anchor, kind: PreviewKind::Pulse { until: now + PULSE_SECONDS }, tool });
                        craft::ui::runtime::frame::request_repaint_after(ctx, PULSE_SECONDS);
                    }
                }
                _ => {}
            }
        }
    }

    /// Updates the popover anchor rect of a running preview owned by `source` so a moving or
    /// resizing popover never leaves the preview behind.
    pub(crate) fn update_anchor(&mut self, source: PreviewSource, anchor: PreviewAnchor) {
        if let Some(active) = &mut self.active
            && active.source == source
        {
            active.anchor = anchor;
        }
    }

    /// Clears the preview if it belongs to `source` (for example when its popover closes).
    pub(crate) fn clear_source(&mut self, source: PreviewSource) {
        if self.active.is_some_and(|a| a.source == source) {
            self.active = None;
        }
    }

    /// Clears any active preview unconditionally.
    pub(crate) fn clear(&mut self) {
        self.active = None;
    }
}

/// Computes the screen-space centre for the preview on `canvas` given its `anchor`, the tip
/// outline's `half_extents` in screen points and the theme `gap`.
///
/// For a popover overlapping the canvas, the side (left vs. right of the popover) depends only on
/// the popover's position inside `canvas`, never on `half_extents`, so dragging Size from 1 px to
/// 5000 px moves smoothly without jumping across the popover.
pub(crate) fn anchor_centre(canvas: Rect, anchor: PreviewAnchor, half_extents: Vec2, gap: f32) -> Pos2 {
    let half = vec2(if half_extents.x.is_finite() { half_extents.x.max(0.0) } else { 0.0 }, if half_extents.y.is_finite() { half_extents.y.max(0.0) } else { 0.0 });
    let gap = if gap.is_finite() { gap.max(0.0) } else { 0.0 };
    let PreviewAnchor::Popover(popover) = anchor else {
        return canvas.center();
    };
    if !popover.is_positive() || !popover.intersects(canvas) {
        return canvas.center();
    }
    let left_room = (popover.left() - canvas.left()).max(0.0);
    let right_room = (canvas.right() - popover.right()).max(0.0);
    if left_room < 1.0 && right_room < 1.0 {
        let top_room = (popover.top() - canvas.top()).max(0.0);
        let bottom_room = (canvas.bottom() - popover.bottom()).max(0.0);
        if top_room >= bottom_room && top_room >= 1.0 {
            let strip_mid = canvas.top() + top_room * 0.5;
            let cy = (popover.top() - gap - half.y).max(strip_mid);
            return pos2(canvas.center().x, cy);
        }
        if bottom_room >= 1.0 {
            let strip_mid = popover.bottom() + bottom_room * 0.5;
            let cy = (popover.bottom() + gap + half.y).min(strip_mid);
            return pos2(canvas.center().x, cy);
        }
        return canvas.center();
    }
    // Pick the wider open strip beside the popover (preferring the left on a tie). Because this
    // depends only on `canvas` and `popover`, the chosen side never jumps while dragging Size, yet
    // whenever either side can hold the full outline inside `canvas` and clear of `popover`, the
    // wider side always does.
    let place_left = left_room >= right_room;
    let cx = if place_left {
        let strip_mid = canvas.left() + left_room * 0.5;
        (popover.left() - gap - half.x).max(strip_mid)
    } else {
        let strip_mid = popover.right() + right_room * 0.5;
        (popover.right() + gap + half.x).min(strip_mid)
    };
    let head_y = popover.top() + (popover.height() * 0.5).min(HEAD_CENTER_OFFSET);
    let top_limit = (canvas.top() + gap + half.y).min(canvas.center().y);
    let bottom_limit = (canvas.bottom() - gap - half.y).max(canvas.center().y);
    let cy = head_y.clamp(top_limit, bottom_limit);
    pos2(cx, cy)
}

/// Resolved outline geometry of the active brush tip centred at the origin (`Pos2::ZERO`), paired
/// with its screen-space half-extents for placement.
struct TipGeometry {
    shapes: Vec<PaintShape>,
    half_extents: Vec2,
    small: bool,
    small_extent: f32,
}

/// The farthest distance from the origin of an ellipse with semi-axes `axes`.
fn semi_major([x, y]: [Vec2; 2]) -> f32 {
    let (a, b, d) = (x.length_sq(), y.length_sq(), x.dot(y));
    ((a + b) / 2.0 + (((a - b) / 2.0).powi(2) + d * d).sqrt()).sqrt()
}

/// Screen-space half-extents of an ellipse with semi-axes `axes`.
fn ellipse_half_extents([x, y]: [Vec2; 2]) -> Vec2 {
    vec2(x.x.hypot(y.x), x.y.hypot(y.y))
}

/// Scales rings smaller than `SMALL_TIP_DOT` up to the minimum visible dot around `Pos2::ZERO`.
fn small_tip_shapes(rings: Vec<Vec<Pos2>>, extent: f32) -> (Vec<PaintShape>, f32) {
    let dot = PaintedCursor::SMALL_TIP_DOT;
    if extent <= 0.0 || !rings.iter().any(|r| r.len() >= 2) {
        return (vec![PaintShape::Circle(Pos2::ZERO, dot)], dot);
    }
    if extent >= dot {
        let shapes = rings.into_iter().filter(|r| r.len() >= 2).map(ring_shape).collect();
        return (shapes, extent);
    }
    let grow = dot / extent;
    let shapes = rings
        .into_iter()
        .filter(|r| r.len() >= 2)
        .map(|ring| ring_shape(ring.into_iter().map(|p| Pos2::ZERO + p.to_vec2() * grow).collect()))
        .collect();
    (shapes, dot)
}

fn ring_shape(points: Vec<Pos2>) -> PaintShape {
    // Two points are a stroke, not a closed polygon (matches pointer_art.rs).
    if points.len() > 2 { PaintShape::Polygon(points) } else { PaintShape::Path(points) }
}

/// Builds the active brush tip's geometry in screen offsets around `Pos2::ZERO`, matching
/// [`crate::brush_cursor`] and `craft`'s `BrushCursor`.
fn tip_geometry(app: &PhotocraftApp, view: &CanvasView, ppp: f32, weight: OutlineWeight, thin: f32) -> Option<TipGeometry> {
    let tool = app.ui.tool;
    let full = app.session.prefs().cursors.painting == PaintingPref::FullSizeTip;
    // Aliased tips (Pencil, Eraser in Pencil mode) draw their whole-pixel cell.
    if let Some((size, block)) = crate::brush_cursor::aliased(app, tool) {
        let square = if block { photocraft_engine::paint::block_square } else { photocraft_engine::paint::grid_square };
        let [x0, y0, x1, y1] = square(0.0, 0.0, size);
        let cell = craft::behavior::kurbo::Rect::new(x0, y0, x1, y1);
        let corners = view.quad(cell);
        if !corners.iter().all(|p| p.x.is_finite() && p.y.is_finite()) {
            return None;
        }
        let centre = corners[0] + (corners[2] - corners[0]) * 0.5;
        let shifted: Vec<Pos2> = corners.iter().map(|p| Pos2::ZERO + (*p - centre)).collect();
        let round = !block && crate::canvas::cursor_policy::pencil_tip_is_round(size);
        let (min, max) = shifted.iter().fold((shifted[0], shifted[0]), |(lo, hi), p| (lo.min(*p), hi.max(*p)));
        let half_extents = (max - min) * 0.5;
        let side = (max.x - min.x).min(max.y - min.y);
        if side < PaintedCursor::SMALL_TIP {
            let ring = if round {
                ellipse(Pos2::ZERO, [(shifted[1] - shifted[0]) * 0.5, (shifted[3] - shifted[0]) * 0.5])
            } else {
                shifted
            };
            let extent = ring.iter().fold(0.0f32, |far, p| far.max(p.to_vec2().length()));
            let (shapes, extent) = small_tip_shapes(vec![ring], extent);
            let arm_reach = extent + PaintedCursor::SMALL_TIP_GAP + PaintedCursor::SMALL_TIP_ARM;
            return Some(TipGeometry { shapes, half_extents: Vec2::splat(arm_reach), small: true, small_extent: extent });
        }
        let shape = if round {
            let axes = [(shifted[1] - shifted[0]) * 0.5, (shifted[3] - shifted[0]) * 0.5];
            let anisotropic = (axes[0].length_sq() - axes[1].length_sq()).abs() > ISOTROPY_TOLERANCE || axes[0].dot(axes[1]).abs() > ISOTROPY_TOLERANCE;
            if anisotropic { PaintShape::Polygon(ellipse(Pos2::ZERO, axes)) } else { PaintShape::Circle(Pos2::ZERO, axes[0].length()) }
        } else if view.axis_aligned() {
            let ppp = if ppp.is_finite() && ppp > 0.0 { ppp } else { 1.0 };
            let snap = |v: f32| (v * ppp).round() / ppp;
            let rect = Rect::from_min_max(pos2(snap(min.x), snap(min.y)), pos2(snap(max.x), snap(max.y)));
            PaintShape::Rect(rect, CornerRadius::ZERO)
        } else {
            PaintShape::Polygon(shifted)
        };
        return Some(TipGeometry { shapes: vec![shape], half_extents, small: false, small_extent: 0.0 });
    }

    let (_, tip) = app.brush_tip.as_ref()?;
    let unit = if tip.diameter.is_finite() { tip.diameter.max(0.0) / 2.0 } else { 0.0 };
    let axes_for = |radius: f64| [view.map_vec(DocVec2::new(radius, 0.0)), view.map_vec(DocVec2::new(0.0, radius))];
    let unit_axes = axes_for(unit);

    match &tip.outline {
        BrushTipOutline::Round { normal_radius, full_radius, .. } => {
            let r = if full { *full_radius } else { *normal_radius };
            let r = if r.is_finite() { r.max(0.0) } else { 0.0 };
            let axes = axes_for(r);
            let extent = semi_major(axes);
            if !extent.is_finite() {
                return None;
            }
            let reach = extent.max(semi_major(unit_axes));
            if reach < PaintedCursor::SMALL_TIP / 2.0 || extent <= 0.0 {
                let ring = ellipse(Pos2::ZERO, axes);
                let (shapes, extent) = small_tip_shapes(vec![ring], extent);
                let arm_reach = extent + PaintedCursor::SMALL_TIP_GAP + PaintedCursor::SMALL_TIP_ARM;
                return Some(TipGeometry { shapes, half_extents: Vec2::splat(arm_reach), small: true, small_extent: extent });
            }
            let anisotropic = (axes[0].length_sq() - axes[1].length_sq()).abs() > ISOTROPY_TOLERANCE || axes[0].dot(axes[1]).abs() > ISOTROPY_TOLERANCE;
            let shape = if anisotropic {
                PaintShape::Polygon(ellipse(Pos2::ZERO, axes))
            } else {
                // Keep the outer halo edge aligned across OutlineWeight choices (matches pointer_art.rs).
                let halo_w = thin * weight.hairlines();
                let radius = axes[0].length() + (thin * OutlineWeight::ExtraBold.hairlines() - halo_w) / 2.0;
                PaintShape::Circle(Pos2::ZERO, radius.max(0.0))
            };
            Some(TipGeometry { shapes: vec![shape], half_extents: ellipse_half_extents(axes), small: false, small_extent: 0.0 })
        }
        BrushTipOutline::Traced { normal, full: widest, .. } => {
            let rings = if full { widest } else { normal };
            let mapped: Vec<Vec<Pos2>> =
                rings.rings().iter().map(|ring| ring.iter().map(|p| (unit_axes[0] * p[0] + unit_axes[1] * p[1]).to_pos2()).collect()).collect();
            if !mapped.iter().flatten().all(|p| p.x.is_finite() && p.y.is_finite()) {
                return None;
            }
            let extent = mapped.iter().flatten().fold(0.0f32, |far, p| far.max(p.to_vec2().length()));
            if !extent.is_finite() {
                return None;
            }
            let reach = extent.max(semi_major(unit_axes));
            if !mapped.iter().any(|r| r.len() >= 2) || reach < PaintedCursor::SMALL_TIP / 2.0 || extent <= 0.0 {
                let (shapes, extent) = small_tip_shapes(mapped, extent);
                let arm_reach = extent + PaintedCursor::SMALL_TIP_GAP + PaintedCursor::SMALL_TIP_ARM;
                return Some(TipGeometry { shapes, half_extents: Vec2::splat(arm_reach), small: true, small_extent: extent });
            }
            let half_extents = mapped.iter().flatten().fold(Vec2::ZERO, |acc, p| vec2(acc.x.max(p.x.abs()), acc.y.max(p.y.abs())));
            let shapes = mapped.into_iter().filter(|r| r.len() >= 2).map(ring_shape).collect();
            Some(TipGeometry { shapes, half_extents, small: false, small_extent: 0.0 })
        }
        _ => None,
    }
}

/// Translates `shape` by `offset` screen points.
fn translate_shape(shape: PaintShape, offset: Vec2) -> PaintShape {
    match shape {
        PaintShape::Circle(c, r) => PaintShape::Circle(c + offset, r),
        PaintShape::Rect(r, cr) => PaintShape::Rect(r.translate(offset), cr),
        PaintShape::Polygon(pts) => PaintShape::Polygon(pts.into_iter().map(|p| p + offset).collect()),
        PaintShape::Path(pts) => PaintShape::Path(pts.into_iter().map(|p| p + offset).collect()),
        other => other,
    }
}

/// Paints the live brush size preview on the active canvas if one is active. Called once per pass
/// after the options bar, document area and docked panels have run.
pub(crate) fn paint(app: &mut PhotocraftApp, ui: &egui::Ui) {
    if ui.is_sizing_pass() {
        return;
    }
    let ctx = ui.ctx();
    let pass = (ctx.cumulative_pass_nr(), ctx.viewport_id());
    if app.brush_size_preview.last_painted == Some(pass) {
        return;
    }
    #[cfg(test)]
    {
        app.brush_size_preview.last_centre = None;
    }
    let Some(active) = app.brush_size_preview.active else { return };
    if app.brush_resize.active()
        || app.dialog_open()
        || app.home_screen_up()
        || crate::jobs_ui::batch_preview_key(app).is_some()
        || active.tool != app.ui.tool
        || !tool_has_brush(app, app.ui.tool)
    {
        app.brush_size_preview.active = None;
        return;
    }
    let now = ctx.input(|i| i.time);
    match active.kind {
        PreviewKind::Pulse { until } => {
            if now >= until {
                app.brush_size_preview.active = None;
                return;
            }
            craft::ui::runtime::frame::request_repaint_after(ctx, (until - now).max(1.0 / 60.0));
        }
        PreviewKind::Drag { last_at, .. } => {
            if !ctx.input(|i| i.pointer.any_down()) {
                let elapsed = now - last_at;
                if elapsed >= DRAG_IDLE_TIMEOUT {
                    app.brush_size_preview.active = None;
                    return;
                }
                craft::ui::runtime::frame::request_repaint_after(ctx, (DRAG_IDLE_TIMEOUT - elapsed).max(1.0 / 60.0));
            }
        }
    }
    let Some(active_idx) = app.session.active_index() else { return };
    let Some(st) = app.session.documents().get(active_idx) else { return };
    let Some(mut target) = app.brush_size_preview.target else { return };
    if target.doc_id != st.doc.id || target.viewport != ctx.viewport_id() || !target.rect.is_positive() {
        return;
    }
    // Preserve the displayed CanvasView recorded by `document_display::show` (including animated
    // zoom intermediate frames). When the canvas MemoView replayed without running
    // `document_display::show`, recover its last displayed transform rather than rebuilding from
    // the stored zoom target in `app.ui.views`.
    if target.pass != pass
        && let Some(shown) = crate::canvas::document_display::active_view(app)
    {
        target.view = shown;
    }

    crate::brush_cursor::sync_tip(app);

    let prefs = &app.session.prefs().cursors;
    let weight = crate::brush_cursor::outline_weight(prefs.brush_tip_outline);
    let centre_mark = crate::canvas::cursor_policy::brush_tip_centre(app.ui.tool, false, prefs.show_crosshair_in_brush_tip);
    let (line_color, halo_color, thin, gap) = StyleCx::with_root(ctx, |cx| {
        let overlay = &cx.tokens.color.overlay;
        let line = cx.color(overlay.cursor).egui();
        let halo = cx.color(overlay.halo).egui();
        (line, halo, cx.tokens.stroke.thin, cx.tokens.space.gap.section)
    });

    let Some(geom) = tip_geometry(app, &target.view, target.ppp, weight, thin) else { return };
    let centre = anchor_centre(target.rect, active.anchor, geom.half_extents, gap);
    let offset = centre.to_vec2();
    let shifted: Vec<PaintShape> = geom.shapes.into_iter().map(|s| translate_shape(s, offset)).collect();

    let halo_w = thin * weight.hairlines();
    let line_w = halo_w / OutlineWeight::ExtraBold.hairlines();
    let mut shapes: Vec<Shape> = outline_with(Stroke::new(halo_w, halo_color), Stroke::new(line_w, line_color), &shifted);

    if geom.small {
        let from = geom.small_extent.max(0.0) + PaintedCursor::SMALL_TIP_GAP;
        let to = from + PaintedCursor::SMALL_TIP_ARM;
        let arms: Vec<PaintShape> = [Vec2::X, -Vec2::X, Vec2::Y, -Vec2::Y]
            .into_iter()
            .map(|axis| PaintShape::Path(vec![centre + axis * from, centre + axis * to]))
            .collect();
        shapes.extend(outline_with(Stroke::new(thin * 3.0, halo_color), Stroke::new(thin, line_color), &arms));
    } else if centre_mark {
        let arm = PaintedCursor::CENTRE_ARM;
        let cross = [
            PaintShape::Path(vec![centre - vec2(arm, 0.0), centre + vec2(arm, 0.0)]),
            PaintShape::Path(vec![centre - vec2(0.0, arm), centre + vec2(0.0, arm)]),
        ];
        shapes.extend(outline_with(Stroke::new(thin * 3.0, halo_color), Stroke::new(thin, line_color), &cross));
    }

    // Ensure `halo_color` / `line_color` stay visible even if a theme has a transparent stroke.
    if shapes.is_empty() || (line_color == Color32::TRANSPARENT && halo_color == Color32::TRANSPARENT) {
        return;
    }

    ctx.layer_painter(target.layer).with_clip_rect(target.rect).extend(shapes);
    app.brush_size_preview.last_painted = Some(pass);
    #[cfg(test)]
    {
        app.brush_size_preview.last_centre = Some(centre);
    }
}

#[cfg(test)]
#[path = "brush_size_preview_tests.rs"]
mod tests;
