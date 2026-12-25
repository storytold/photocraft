//! ⇧ with painting tools and the Gradient tool (#178), as in Photoshop:
//!
//! - ⇧ while dragging a painting stroke keeps it on a straight line at 0°, 45° or 90° from where
//!   the constraint began (the stroke's start, or the point where ⇧ went down mid-stroke). The
//!   direction locks once the pointer has moved a few screen points.
//! - ⇧ while dragging with the **Brush** (#11889) or the **Eraser** in any mode (#17668), Erase to
//!   History included (#28497), locks to the dominant axis. Exact diagonal drags paint only their
//!   start dab. The **Background Eraser** (#18054) locks to the dominant axis through the press,
//!   retaining its exact diagonal behaviour.
//! - ⇧-click after a stroke paints a straight line from the end of the previous stroke to the
//!   click. The line is part of the new stroke, so it is one `paint.stroke` and one undo step.
//!   The endpoint remembers pen pressure so size and opacity interpolate between the strokes.
//! - The Gradient tool's ⇧ snaps the gradient angle to 45° increments.
//!
//! Points go through the normal drag/`LiveStroke`/commit path, so the live preview, pen dynamics
//! and Smoothing treat them like any other stroke points.

use craft::behavior::kurbo::{Point, Rect};
use craft::ui::canvas_controls::StraightLinePreview;
use craft::ui::contract::Show as _;

use crate::state::Tool;

/// Screen points the pointer must travel before a ⇧-constrained stroke locks its direction.
const LOCK_DISTANCE: f64 = 3.0;

/// View points of rounding slack for a Brush axis tie. Pointer positions and the view centre
/// are f32, so converting each point to document coordinates can perturb equal deltas.
/// A thousandth of a point is well below a physical input pixel at normal display scales.
const AXIS_TIE_TOLERANCE: f64 = 0.001;

/// A ⇧ constraint in progress: its origin and, once locked, the unit direction of the line.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Axis {
    pub origin: [f64; 2],
    pub dir: Option<[f64; 2]>,
}

/// Tools whose drag ⇧ constrains: every painting tool and the Gradient tool. The Freeform Pen draws freehand with ⇧
/// too (#12832).
pub fn applies(tool: Tool) -> bool {
    tool.is_brushlike() || tool == Tool::Gradient
}

/// Tools that ⇧-click connects to the previous stroke with a straight line.
/// The Art History Brush paints a separate cluster at the new click instead (#12627).
pub fn connects(tool: Tool) -> bool {
    tool.is_brushlike() && tool != Tool::ArtHistoryBrush || tool == Tool::SelectionBrush
}

/// How a ⇧-constrained drag locks its direction. One shared lock (`constrain`) serves every
/// tool, so the difference between them is just this mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Snap {
    /// The nearest multiple of 45° (#178).
    Degrees45,
    /// Horizontal or vertical only, from the axis that dominates the movement (#11889).
    Axis,
}

/// The ⇧ drag lock `tool` uses. The Brush (#11889), the Eraser in all its modes (#17668), and the
/// Background Eraser (#18054) take the reference application's horizontal/vertical lock.
/// The Freeform Pen keeps its 45° snap (#7304), and other painting tools keep #178's behaviour.
pub fn snap_mode(tool: Tool) -> Snap {
    if matches!(tool, Tool::Brush | Tool::Eraser | Tool::BackgroundEraser) { Snap::Axis } else { Snap::Degrees45 }
}

/// The unit direction from `origin` towards `p`, snapped to the nearest multiple of `step`
/// radians; None when the points coincide (or aren't finite).
pub fn snapped_dir(origin: [f64; 2], p: [f64; 2], step: f64) -> Option<[f64; 2]> {
    let (dx, dy) = (p[0] - origin[0], p[1] - origin[1]);
    if !(dx.is_finite() && dy.is_finite()) || dx.hypot(dy) < 1e-9 || step <= 0.0 {
        return None;
    }
    let a = (dy.atan2(dx) / step).round() * step;
    Some([a.cos(), a.sin()])
}

/// `p` projected onto the line through `origin` along unit `dir`.
pub fn project(origin: [f64; 2], dir: [f64; 2], p: [f64; 2]) -> [f64; 2] {
    let t = (p[0] - origin[0]) * dir[0] + (p[1] - origin[1]) * dir[1];
    [origin[0] + dir[0] * t, origin[1] + dir[1] * t]
}

/// The direction a ⇧-constrained drag locks to, in `mode`. None means "not decided yet": the
/// pointer has not moved, or `Snap::Axis` met an exact 45° tie.
fn lock_dir(mode: Snap, origin: [f64; 2], p: [f64; 2], zoom: f64) -> Option<[f64; 2]> {
    match mode {
        Snap::Degrees45 => snapped_dir(origin, p, std::f64::consts::FRAC_PI_4),
        Snap::Axis => axis_dir(origin, p, AXIS_TIE_TOLERANCE / zoom),
    }
}

/// The horizontal or vertical unit direction of `origin` → `p`: the axis that dominates the
/// movement (#11889). An exact 45° tie decides neither axis, so it returns None and the drag stays
/// on its start point -- as in the reference application, where a 45° ⇧-drag paints only its start
/// dab. The lock is retried on the next point, so any later movement breaks the tie.
fn axis_dir(origin: [f64; 2], p: [f64; 2], tolerance: f64) -> Option<[f64; 2]> {
    let (dx, dy) = ((p[0] - origin[0]).abs(), (p[1] - origin[1]).abs());
    if !(dx.is_finite() && dy.is_finite()) || dx.hypot(dy) < 1e-9 {
        return None;
    }
    if (dx - dy).abs() <= tolerance {
        return None;
    }
    Some(if dx > dy { [1.0, 0.0] } else { [0.0, 1.0] })
}

/// `p` moved onto the nearest 45° ray from `origin` (the Gradient tool's ⇧).
pub fn snap45(origin: [f64; 2], p: [f64; 2]) -> [f64; 2] {
    match snapped_dir(origin, p, std::f64::consts::FRAC_PI_4) {
        Some(d) => project(origin, d, p),
        None => p,
    }
}

/// The ⇧ lock of the Convert Point tool's drags FROM AN ANCHOR (#12739), measured in the
/// reference app: a drag from the corner (300,300) by (+60,+25) lands its handles at (360,300).
/// Of the steps that keep the offset's x component — the horizontal step (dx, 0) and the 45°
/// diagonal (dx, ±|dx|) — the one nearest the pointer wins, which puts the axis band at
/// atan(½) ≈ 26.6°. The tool's handle-END drags do NOT take this preference: both measured
/// handle rows take the nearest band instead, see [`handle_step_nearest_band`].
/// None means "leave the offset as it is": a zero or non-finite offset, and the vertical band
/// (|dx| ≤ |dy|/2, its half-open side), where which component the reference keeps was *not
/// measured* (#12739), so that drag stays today's.
pub fn handle_step_keep_x(dx: f64, dy: f64) -> Option<[f64; 2]> {
    if !dx.is_finite() || !dy.is_finite() || (dx == 0.0 && dy == 0.0) {
        return None;
    }
    let (ax, ay) = (dx.abs(), dy.abs());
    if 2.0 * ay <= ax {
        Some([dx, 0.0])
    } else if 2.0 * ax <= ay {
        None
    } else {
        Some([dx, dy.signum() * ax])
    }
}

/// The ⇧ lock of the Convert Point tool's handle-END drags (#12739's measured table, both rows):
/// the offset snaps onto the nearest of the 45° rays about the anchor — nearest by ray, so the
/// horizontal band ends at plain 45° rounding (tan 22.5° = √2 − 1) — and lands on that band's
/// x-keeping step. The table's two rows: (+60,+25) at 22.6° from the axis is nearer the diagonal
/// than the axis and gives (+60,+60); (−78,+140), 29.1° past the vertical, takes its diagonal
/// (−78,+78) as [`handle_step_keep_x`] does. As there, None leaves the offset as it is: a zero
/// or non-finite offset, and the vertical band at its unmeasured-region boundary |dx| ≤ |dy|/2
/// (which component the reference keeps there was not measured, and the band's own 67.5° side
/// lies inside that unmeasured region).
pub fn handle_step_nearest_band(dx: f64, dy: f64) -> Option<[f64; 2]> {
    if !dx.is_finite() || !dy.is_finite() || (dx == 0.0 && dy == 0.0) {
        return None;
    }
    let (ax, ay) = (dx.abs(), dy.abs());
    if 2.0 * ax <= ay {
        return None;
    }
    if ay <= ax * (std::f64::consts::SQRT_2 - 1.0) { Some([dx, 0.0]) } else { Some([dx, dy.signum() * ax]) }
}

/// Constrain the pointer at `p` for a drag of `tool` that started at `start` and has reached
/// `last`. `axis` carries the stroke's lock between events; `zoom` converts the lock distance
/// to document pixels. The lock follows the tool's [`snap_mode`]: horizontal/vertical for the
/// Brush and the erasers, a multiple of 45° for the other ⇧-constrained drags. For the Background
/// Eraser the axis runs through the original press even when ⇧ is pressed mid-drag. Without ⇧ the
/// point passes through and the lock is dropped.
pub fn constrain(tool: Tool, axis: &mut Option<Axis>, start: [f64; 2], last: [f64; 2], p: [f64; 2], shift: bool, zoom: f32) -> [f64; 2] {
    if !shift || !applies(tool) {
        *axis = None;
        return p;
    }
    if tool == Tool::Gradient {
        return snap45(start, p);
    }
    let mode = snap_mode(tool);
    let background_eraser = tool == Tool::BackgroundEraser;
    let a = axis.get_or_insert(Axis { origin: if background_eraser { start } else { last }, dir: None });
    if a.dir.is_none() {
        let zoom = f64::from(zoom.max(1e-3));
        let reach = LOCK_DISTANCE / zoom;
        if (p[0] - a.origin[0]).hypot(p[1] - a.origin[1]) < reach {
            return a.origin;
        }
        a.dir = lock_dir(mode, a.origin, p, zoom);
        // True diagonal ties were not measured for the Background Eraser. Keep its old
        // direction and origin for that case.
        if background_eraser
            && a.dir.is_none()
            && let Some(dir) = lock_dir(Snap::Degrees45, last, p, zoom)
        {
            a.origin = last;
            a.dir = Some(dir);
        }
    }
    match a.dir {
        Some(d) => project(a.origin, d, p),
        None => a.origin,
    }
}

/// Where the ⇧-click line preview starts (#257): the end of the last stroke on the active
/// document, while ⇧ is held with a painting tool and nothing is being painted.
pub fn line_preview_start(app: &crate::PhotocraftApp, tool: Tool, shift: bool) -> Option<[f64; 2]> {
    if !shift || !connects(tool) || crate::canvas::tools::in_gesture(app) {
        return None;
    }
    crate::canvas::strokes::previous_stroke_end(app, tool).map(|p| [p[0], p[1]])
}

/// Photoshop's rubber band: while ⇧ is held after a stroke, a thin line from where that stroke
/// ended to the pointer (`pointer`, document units) shows the line a click will paint, with the
/// brush footprint at the pointer (shown here only when the painting cursor doesn't already show
/// the tip). Nothing shows without a start (see [`line_preview_start`]) or with a non-finite one.
pub(crate) fn show_line_preview(ui: &mut egui::Ui, app: &crate::PhotocraftApp, canvas: egui::Rect, pointer: Point, tool: Tool, shift: bool) {
    let Some(from) = line_preview_start(app, tool, shift) else { return };
    if !(from[0].is_finite() && from[1].is_finite()) {
        return;
    }
    // These canvas overlays have no layout size of their own. Give them the canvas as their paint bounds.
    StraightLinePreview::new(tl!("Line preview"), Point::new(from[0], from[1]), pointer).show_at(ui, canvas);
    if let Some(outline) = line_preview_outline(app, tool, pointer) {
        crate::tools::brush_feedback::show_outline(ui, &outline, canvas);
    }
}

/// The outline the line preview draws for the footprint at `pointer`: the Eraser's Block and a Pencil tip that paints a
/// square (up to 3 px, or a square brush tip) as that square, along its own path in a view turned by other than a
/// multiple of 90°, and the other footprints as discs.
fn line_preview_outline(app: &crate::PhotocraftApp, tool: Tool, pointer: Point) -> Option<crate::tools::brush_feedback::TipCellOutline> {
    let footprint = line_preview_footprint_cell(app, tool, pointer)?;
    let boxed = footprint.round || crate::canvas::document_display::active_view(app).is_none_or(|view| view.axis_aligned());
    Some(crate::tools::brush_feedback::TipCellOutline { cell: footprint.cell, round: footprint.round, boxed })
}

/// Whether the line preview for `tool` draws the brush footprint: exactly when the painting cursor shows no tip.
pub(crate) fn line_preview_footprint(app: &crate::PhotocraftApp, tool: Tool) -> bool {
    let swaps = crate::tools::brush_cursor::caps_lock_swaps_precise(app, tool);
    preview_shows_footprint(app.session.prefs().cursors.painting, app.caps_lock && swaps)
}

/// The footprint the Shift line preview draws at `pointer`, in document coordinates. Eraser Block
/// uses the same zoom-sized, independently rounded square as its cursor and stroke, the Pencil and the
/// Eraser's Pencil mode the whole pixels a click there fills; ordinary brush-shaped tools retain their
/// stored brush-size square.
fn line_preview_footprint_cell(app: &crate::PhotocraftApp, tool: Tool, pointer: Point) -> Option<LinePreviewFootprint> {
    if !line_preview_footprint(app, tool) {
        return None;
    }
    let Some((size, block)) = crate::tools::brush_cursor::aliased(app, tool) else {
        let half = f64::from(app.session.tools.brush.size) / 2.0;
        return Some(LinePreviewFootprint { cell: Rect::new(pointer.x - half, pointer.y - half, pointer.x + half, pointer.y + half), round: true });
    };
    let (cell, round) = crate::tools::brush_cursor::aliased_cell(app, pointer, size, block);
    Some(LinePreviewFootprint { cell, round })
}

/// The footprint of the line preview: its cell, and whether it is outlined as a disc. The Eraser's Block and a Pencil
/// tip that paints a square (up to 3 px, or a square brush tip) are not; the other tools' footprints are discs.
#[derive(Clone, Copy, Debug)]
struct LinePreviewFootprint {
    cell: Rect,
    round: bool,
}

/// Whether the line preview draws the brush footprint: only while the painting cursor shows no tip. Caps Lock swaps
/// Standard for the crosshair and Precise for the Normal Brush Tip ring (#16830); `precise_to_ring` is that swap of
/// Precise, which the aliased tips (the Pencil, the Eraser's Pencil and Block modes) don't take, so they keep the
/// crosshair and need the footprint.
fn preview_shows_footprint(painting: photocraft_engine::prefs::PaintingCursor, precise_to_ring: bool) -> bool {
    use photocraft_engine::prefs::PaintingCursor;
    match painting {
        PaintingCursor::Standard => true,
        PaintingCursor::Precise => !precise_to_ring,
        PaintingCursor::NormalTip | PaintingCursor::FullSizeTip => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::PhotocraftApp;
    use crate::canvas::{ToolEvent, tool_event};
    use serde_json::json;

    fn close(a: [f64; 2], b: [f64; 2]) -> bool {
        (a[0] - b[0]).abs() < 1e-6 && (a[1] - b[1]).abs() < 1e-6
    }

    /// Precise + Caps Lock shows the tip ring (#16830), so the line preview must not draw a second footprint over
    /// it; Precise alone and Standard with or without Caps Lock show no tip and keep it.
    #[test]
    fn line_preview_footprint_follows_caps_lock_swap() {
        use photocraft_engine::prefs::PaintingCursor;
        assert!(preview_shows_footprint(PaintingCursor::Precise, false));
        assert!(!preview_shows_footprint(PaintingCursor::Precise, true), "the cursor already shows the tip");
        assert!(preview_shows_footprint(PaintingCursor::Standard, true), "Standard + Caps Lock is the crosshair");
        assert!(!preview_shows_footprint(PaintingCursor::NormalTip, true));
    }

    #[test]
    fn line_preview_block_cell_matches_eraser_at_each_cursor_preference_and_scale() {
        use photocraft_engine::prefs::PaintingCursor;
        let preferences = [
            (PaintingCursor::Standard, "standard"),
            (PaintingCursor::Precise, "precise"),
            (PaintingCursor::NormalTip, "normalTip"),
            (PaintingCursor::FullSizeTip, "fullSizeTip"),
        ];
        let mut app = app();
        app.session.tools.brush.size = 40.0;
        app.ui.tool = Tool::Eraser;
        app.ui.tool_options.eraser_mode = "block".into();
        let pointer = Point::new(20.375, 30.625);

        for (zoom, ppp) in [(0.5, 1.0), (1.0, 1.0), (2.0, 1.0), (2.0, 2.0)] {
            app.ui.views[0].zoom = zoom;
            app.ppp = ppp;
            let (size, block) = crate::tools::brush_cursor::aliased(&app, Tool::Eraser).unwrap();
            assert!(block);
            let expected = photocraft_engine::paint::block_square(pointer.x, pointer.y, size);
            assert!((f64::from(size) * f64::from(zoom) - 16.0 * f64::from(ppp)).abs() < 1e-5, "Block remains 16 device pixels at zoom {zoom} and scale {ppp}");

            for (preference, value) in preferences {
                for caps_lock in [false, true] {
                    app.run("prefs.set", json!({"path": "cursors.painting", "value": value})).unwrap();
                    app.caps_lock = caps_lock;
                    let actual = line_preview_footprint_cell(&app, Tool::Eraser, pointer).map(|footprint| footprint.cell);
                    let shown = line_preview_footprint(&app, Tool::Eraser);
                    let expected_visible = matches!(preference, PaintingCursor::Standard | PaintingCursor::Precise);
                    assert_eq!(shown, expected_visible, "Block visibility: {preference:?}, Caps Lock {caps_lock}");
                    assert_eq!(actual.is_some(), expected_visible, "Block footprint presence: {preference:?}, Caps Lock {caps_lock}");
                    if let Some(cell) = actual {
                        assert_eq!([cell.x0, cell.y0, cell.x1, cell.y1], expected, "Block cell follows the cursor's actual erase square");
                        let outline = line_preview_outline(&app, Tool::Eraser, pointer).unwrap();
                        assert_eq!(outline.cell, cell);
                        assert!(!outline.round, "Block is outlined as the square it erases, not a disc");
                    }
                }
            }

            // Size-based controls stay on their stored brush diameter.
            app.run("prefs.set", json!({"path": "cursors.painting", "value": "standard"})).unwrap();
            app.ui.tool = Tool::Brush;
            let brush = line_preview_footprint_cell(&app, Tool::Brush, pointer).unwrap().cell;
            assert_eq!([brush.x0, brush.y0, brush.x1, brush.y1], [pointer.x - 20.0, pointer.y - 20.0, pointer.x + 20.0, pointer.y + 20.0]);
            app.ui.tool = Tool::Eraser;
            app.ui.tool_options.eraser_mode = "brush".into();
            let eraser = line_preview_footprint_cell(&app, Tool::Eraser, pointer).unwrap().cell;
            assert_eq!([eraser.x0, eraser.y0, eraser.x1, eraser.y1], [pointer.x - 20.0, pointer.y - 20.0, pointer.x + 20.0, pointer.y + 20.0]);
            assert!(line_preview_outline(&app, Tool::Eraser, pointer).unwrap().round, "Eraser Brush mode keeps the disc");
            app.ui.tool_options.eraser_mode = "block".into();
        }
    }

    /// The Pencil's footprint is the pixels a click there fills, wherever in its pixel the pointer is (#33053).
    #[test]
    fn line_preview_pencil_cell_is_the_pixels_a_click_fills() {
        let mut app = app();
        app.run("prefs.set", json!({"path": "cursors.painting", "value": "standard"})).unwrap();
        app.ui.tool = Tool::Pencil;
        app.session.tools.brush.size = 2.0;
        for at in [0.25, 0.75] {
            let cell = line_preview_footprint_cell(&app, Tool::Pencil, Point::new(30.0 + at, 20.0 + at)).unwrap().cell;
            assert_eq!([cell.x0, cell.y0, cell.x1, cell.y1], [29.0, 19.0, 31.0, 21.0], "+{at}");
        }
    }

    /// The Pencil's preview is outlined in the shape the click paints, as its cursor is: a square up to 3 px or with a
    /// square brush tip, a disc from 4 px.
    #[test]
    fn line_preview_pencil_outline_has_the_shape_a_click_paints() {
        let mut app = app();
        app.run("prefs.set", json!({"path": "cursors.painting", "value": "standard"})).unwrap();
        app.ui.tool = Tool::Pencil;
        let pointer = Point::new(30.25, 20.75);
        for (size, square, round) in [(2.0, false, false), (3.0, false, false), (4.0, false, true), (9.0, false, true), (9.0, true, false), (2.0, true, false)]
        {
            app.session.tools.brush.size = size;
            app.session.tools.brush.square = square;
            let outline = line_preview_outline(&app, Tool::Pencil, pointer).unwrap();
            assert_eq!(outline.round, round, "size {size}, square tip {square}");
        }
    }

    /// A square brush tip's preview covers the pixels a click there fills, which are not centred on the pointer.
    #[test]
    fn line_preview_square_pencil_tip_covers_the_pixels_a_click_fills() {
        for size in [2.0, 9.0, 24.0] {
            let mut app = app();
            app.run("prefs.set", json!({"path": "cursors.painting", "value": "standard"})).unwrap();
            app.run("layer.new.layer", json!({})).unwrap();
            app.ui.tool = Tool::Pencil;
            // The press swaps in the brush of the tool that owns it; the Pencil's own is a 1 px round one.
            app.ui.brush_tool = Tool::Pencil;
            app.session.tools.brush.size = size;
            app.session.tools.brush.square = true;
            let pointer = Point::new(30.25, 30.75);
            let outline = line_preview_outline(&app, Tool::Pencil, pointer).unwrap();
            let none = egui::Modifiers::NONE;
            tool_event(&mut app, ToolEvent::Down { x: pointer.x, y: pointer.y, pressure: 1.0 }, none);
            tool_event(&mut app, ToolEvent::Up { x: pointer.x, y: pointer.y }, none);
            let st = app.session.active().unwrap();
            let surface = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap();
            for (x, y) in (0..64).flat_map(|x| (0..64).map(move |y| (x, y))) {
                let inside = outline.cell.contains(Point::new(f64::from(x) + 0.5, f64::from(y) + 0.5));
                assert_eq!(surface.rgba(x, y)[3] > 0.0, inside, "{size} px: pixel ({x}, {y})");
            }
        }
    }

    /// In a turned view a square Pencil preview is drawn along the turned square, not as the upright box around it.
    #[test]
    fn line_preview_square_pencil_outline_turns_with_the_view() {
        let mut h = crate::guide_cursor_tests::harness(Tool::Pencil);
        h.state_mut().run("prefs.set", json!({"path": "cursors.painting", "value": "standard"})).unwrap();
        h.state_mut().session.tools.brush.size = 3.0;
        for (rotation, upright) in [(0.0, true), (45.0, false)] {
            let view = &mut h.state_mut().ui.views[0];
            view.rotation = rotation;
            view.clear_pending();
            h.run_steps(2);
            let outline = line_preview_outline(h.state(), Tool::Pencil, Point::new(100.0, 150.0)).unwrap();
            assert_eq!(outline.boxed, upright, "view turned {rotation} degrees");
        }
    }

    #[test]
    fn snapping_angles() {
        let o = [10.0, 10.0];
        // Gradient: 45° increments.
        assert!(close(snap45(o, [50.0, 13.0]), [50.0, 10.0]));
        assert!(close(snap45(o, [12.0, -40.0]), [10.0, -40.0]));
        let d = snap45(o, [40.0, 37.0]);
        assert!((d[0] - d[1]).abs() < 1e-9 && d[0] > 30.0, "45°: {d:?}");
        assert!(close(snap45(o, o), o));
        assert!(snap45(o, [f64::NAN, 1.0])[0].is_nan(), "non-finite input passes through");
        // Painting: the direction locks once the pointer has moved a few points.
        let mut axis = None;
        let p = |q, ax: &mut Option<Axis>| constrain(Tool::Brush, ax, o, o, q, true, 1.0);
        assert!(close(p([11.0, 11.0], &mut axis), o), "inside the lock distance");
        assert!(close(p([30.0, 12.0], &mut axis), [30.0, 10.0]), "horizontal");
        // Locked: wandering towards 45° stays on the horizontal line.
        assert!(close(p([60.0, 45.0], &mut axis), [60.0, 10.0]));
        // Releasing ⇧ frees the stroke and drops the lock.
        assert!(close(constrain(Tool::Brush, &mut axis, o, o, [70.0, 50.0], false, 1.0), [70.0, 50.0]) && axis.is_none());
        // Vertical lock.
        let mut axis = None;
        assert!(close(p([9.0, 60.0], &mut axis), [10.0, 60.0]));
        // The Brush never locks to a diagonal: this slightly-more-vertical movement goes vertical.
        let mut axis = None;
        assert!(close(p([40.0, 43.0], &mut axis), [10.0, 43.0]), "the Brush's near-diagonal goes vertical");
        // The Pencil keeps the 45° lock (#178).
        let q = constrain(Tool::Pencil, &mut None, o, o, [40.0, 43.0], true, 1.0);
        assert!((q[0] - 10.0 - (q[1] - 10.0)).abs() < 1e-9, "the Pencil should lock to 45°: {q:?}");
        // An exact 45° tie decides no axis, so the Brush holds at its start; a later point breaks
        // the tie (#11889).
        let mut axis = None;
        assert!(close(p([100.0, 100.0], &mut axis), o), "exact tie stays on the start point");
        assert!(close(p([160.0, 140.0], &mut axis), [160.0, 10.0]), "a later point breaks the tie");
        // Other tools pass through, the Freeform Pen too (#12832).
        assert!(close(constrain(Tool::Move, &mut None, o, o, [30.0, 12.0], true, 1.0), [30.0, 12.0]));
        assert!(close(constrain(Tool::FreeformPen, &mut None, o, o, [40.0, 43.0], true, 1.0), [40.0, 43.0]));
    }

    #[test]
    fn brush_ties_survive_fractional_view_rounding() {
        use craft::behavior::CanvasView;
        use egui::{Rect as ScreenRect, pos2, vec2};

        let rect = ScreenRect::from_min_size(pos2(20.0, 14.0), vec2(1039.0, 587.0));
        let cases = [
            (CanvasView::new(rect, Point::new(256.0, 256.0), 0.73), pos2(527.0, 297.0)),
            (CanvasView::new(rect, Point::new(740.0, 230.0), 1.17), pos2(24.0 + 1.0 / 32768.0, 280.0)),
        ];
        for (view, at) in cases {
            let start = view.to_doc(at);
            let origin = [start.x, start.y];
            for (sx, sy) in [(1.0, 1.0), (1.0, -1.0), (-1.0, 1.0), (-1.0, -1.0)] {
                let end = view.to_doc(at + vec2(sx * 24.0, sy * 24.0));
                let mut axis = None;
                let next = |axis: &mut Option<Axis>, p: Point| constrain(Tool::Brush, axis, origin, origin, [p.x, p.y], true, view.zoom as f32);
                assert_eq!(next(&mut axis, end), origin, "exact diagonal at {at:?}, zoom {} signs {sx}/{sy}", view.zoom);
                assert_eq!(axis.unwrap().dir, None, "a diagonal keeps the lock undecided");

                let wider = view.to_doc(at + vec2(sx * 24.0, sy * 23.0));
                assert_eq!(next(&mut axis, wider), [wider.x, start.y], "a one-point difference breaks the tie horizontally");
                assert_eq!(axis.unwrap().dir, Some([1.0, 0.0]));

                let taller = view.to_doc(at + vec2(sx * 23.0, sy * 24.0));
                assert_eq!(next(&mut None, taller), [start.x, taller.y], "a one-point difference still locks vertically");
                let p = constrain(Tool::Pencil, &mut None, origin, origin, [end.x, end.y], true, view.zoom as f32);
                let dx = (p[0] - start.x) * f64::from(sx);
                let dy = (p[1] - start.y) * f64::from(sy);
                assert!(dx > 10.0 && (dx - dy).abs() < 1e-9, "the Pencil keeps snapping diagonally");
            }
        }
    }

    fn app() -> Box<PhotocraftApp> {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
        app.run("file.new", json!({"width": 120, "height": 120, "background": "transparent"})).unwrap();
        app.run("tools.setBrush", json!({"brush": {"size": 4, "hardness": 1.0}})).unwrap();
        app.session.tools.brush.smoothing.amount = 0.0;
        app
    }

    fn last_stroke_points(app: &PhotocraftApp) -> Vec<[f64; 2]> {
        let p = app.session.journal.iter().rev().find(|(id, _)| id == "paint.stroke").map(|(_, p)| p.clone()).unwrap();
        p["points"].as_array().unwrap().iter().map(|q| [q[0].as_f64().unwrap(), q[1].as_f64().unwrap()]).collect()
    }

    fn alpha(app: &PhotocraftApp, x: i32, y: i32) -> f32 {
        app.session.documents()[0].doc.layers[0].surface().unwrap().rgba(x, y)[3]
    }

    #[test]
    fn fractional_zoom_shift_drag_leaves_only_the_brush_dab() {
        let mut app = app();
        app.ui.tool = Tool::Brush;
        app.sync_views();
        app.ui.views[0].zoom = 0.73;
        app.ui.views[0].center = [60.0, 60.0];
        app.ui.views[0].clear_pending();
        crate::canvas::testing::shown(&mut app);
        let view = crate::canvas::testing::view(&app).expect("the canvas shows the document");
        let center = view.rect.center().round();
        let (start, end) = (13..30)
            .find_map(|offset| {
                let at = center - egui::vec2(17.0, offset as f32);
                let from = view.to_doc(at);
                let to = view.to_doc(at + egui::vec2(22.0, 22.0));
                ((to.x - from.x).abs() != (to.y - from.y).abs()).then_some((from, to))
            })
            .expect("a screen diagonal whose mapped deltas round differently");

        let shift = egui::Modifiers::SHIFT;
        let before = app.session.documents()[0].history.past_len();
        tool_event(&mut app, ToolEvent::Down { x: start.x, y: start.y, pressure: 1.0 }, shift);
        tool_event(&mut app, ToolEvent::Move { x: end.x, y: end.y, pressure: 1.0 }, shift);
        tool_event(&mut app, ToolEvent::Up { x: end.x, y: end.y }, shift);

        let points = last_stroke_points(&app);
        assert!(points.iter().all(|&p| close(p, [start.x, start.y])), "a diagonal paints only its start: {points:?}");
        assert_eq!(app.session.documents()[0].history.past_len(), before + 1, "the dab is one undo step");
        let (x, y) = (start.x.floor() as i32, start.y.floor() as i32);
        let coverage = alpha(&app, x, y);
        assert!(coverage > 0.5, "the dab at {start:?} covers its centre pixel ({x}, {y}): {coverage}");
    }

    #[test]
    fn shift_click_draws_a_line_from_the_last_stroke_in_one_step() {
        let mut app = app();
        app.ui.tool = Tool::Brush;
        let none = egui::Modifiers::NONE;
        // A first (free) stroke ending at (20, 20).
        tool_event(&mut app, ToolEvent::Down { x: 10.0, y: 10.0, pressure: 1.0 }, none);
        tool_event(&mut app, ToolEvent::Move { x: 20.0, y: 20.0, pressure: 1.0 }, none);
        tool_event(&mut app, ToolEvent::Up { x: 20.0, y: 20.0 }, none);
        let before = app.session.documents()[0].history.past_len();
        // ⇧-click at (100, 100): a straight line from (20, 20).
        let shift = egui::Modifiers::SHIFT;
        tool_event(&mut app, ToolEvent::Down { x: 100.0, y: 100.0, pressure: 1.0 }, shift);
        tool_event(&mut app, ToolEvent::Up { x: 100.0, y: 100.0 }, shift);
        assert_eq!(last_stroke_points(&app), vec![[20.0, 20.0], [100.0, 100.0]]);
        assert_eq!(app.session.documents()[0].history.past_len(), before + 1, "one undo step per line");
        assert!(alpha(&app, 60, 60) > 0.9 && alpha(&app, 60, 70) == 0.0);
        // And the next ⇧-click continues from there.
        tool_event(&mut app, ToolEvent::Down { x: 100.0, y: 20.0, pressure: 1.0 }, shift);
        tool_event(&mut app, ToolEvent::Up { x: 100.0, y: 20.0 }, shift);
        assert_eq!(last_stroke_points(&app), vec![[100.0, 100.0], [100.0, 20.0]]);
        assert!(alpha(&app, 100, 60) > 0.9);
        // Undo removes just the last line.
        app.session.undo();
        assert!(alpha(&app, 100, 60) == 0.0 && alpha(&app, 60, 60) > 0.9);
        // The next line starts at the end of the last stroke still in effect, (100, 100), as measured
        // (#31941). With smoothing on, it still runs from there exactly to the click.
        app.session.tools.brush.smoothing.amount = 0.6;
        tool_event(&mut app, ToolEvent::Down { x: 20.0, y: 100.0, pressure: 1.0 }, shift);
        tool_event(&mut app, ToolEvent::Up { x: 20.0, y: 100.0 }, shift);
        assert_eq!(last_stroke_points(&app), vec![[100.0, 100.0], [20.0, 100.0]]);
        assert!(alpha(&app, 20, 100) > 0.9 && alpha(&app, 40, 100) > 0.9 && alpha(&app, 90, 30) == 0.0);
    }

    #[test]
    fn shift_click_line_ends_at_the_click_with_catch_up_on_stroke_end_off() {
        // Measured in Photoshop (#11887): smoothing doesn't apply to a ⇧-click line, whatever
        // Smoothing and Catch-up on Stroke End are set to.
        let mut app = app();
        app.ui.tool = Tool::Brush;
        app.session.tools.brush.smoothing.amount = 0.6;
        app.session.tools.brush.smoothing.catch_up_on_end = false;
        let none = egui::Modifiers::NONE;
        // A plain two-point drag at this smoothing ends short of the release point.
        tool_event(&mut app, ToolEvent::Down { x: 10.0, y: 60.0, pressure: 1.0 }, none);
        tool_event(&mut app, ToolEvent::Move { x: 100.0, y: 60.0, pressure: 1.0 }, none);
        tool_event(&mut app, ToolEvent::Up { x: 100.0, y: 60.0 }, none);
        assert!(alpha(&app, 100, 60) == 0.0, "a smoothed drag lags");
        // ⇧-click: the line runs from where the drag's paint ended (#17941) all the way to the
        // click.
        let shift = egui::Modifiers::SHIFT;
        tool_event(&mut app, ToolEvent::Down { x: 100.0, y: 110.0, pressure: 1.0 }, shift);
        tool_event(&mut app, ToolEvent::Up { x: 100.0, y: 110.0 }, shift);
        let points = last_stroke_points(&app);
        assert_eq!(points.len(), 2, "{points:?}");
        let [from, to] = [points[0], points[1]];
        assert_eq!(to, [100.0, 110.0]);
        assert!(from[1] == 60.0 && from[0] > 10.0 && from[0] < 100.0, "the line starts where the lagging paint ended: {points:?}");
        let mid = [(from[0] + to[0]) / 2.0, (from[1] + to[1]) / 2.0];
        assert!(alpha(&app, from[0] as i32, 60) > 0.9 && alpha(&app, mid[0] as i32, mid[1] as i32) > 0.9 && alpha(&app, 100, 110) > 0.9);
        // The options bar's Smoothing is unchanged.
        assert_eq!(app.session.tools.brush.smoothing.amount, 0.6);
    }

    #[test]
    fn retouch_shift_click_line_ends_at_the_click_with_catch_up_on_stroke_end_off() {
        // The retouching tools build their brush in the engine (`retouch_cmds::stroke_brush`, or
        // `resolve_brush` for the Background Eraser), so their lines need the override too (#11887).
        for tool in [Tool::Burn, Tool::BackgroundEraser] {
            let mut app = app();
            app.run("edit.fill", json!({"color": "#808080"})).unwrap();
            let px = |app: &PhotocraftApp, x, y| app.session.documents()[0].doc.layers[0].surface().unwrap().rgba(x, y);
            let gray = px(&app, 100, 60);
            app.ui.tool = tool;
            // The tool's own brush, which the press would swap in.
            crate::paint_mouse::sync_tool_brush(&mut app);
            if tool == Tool::BackgroundEraser {
                // Below 50% the mouse line is suppressed (#18100); use the first visible pitch.
                app.session.tools.brush.spacing = 0.5;
            }
            app.session.tools.brush.smoothing.amount = 0.6;
            app.session.tools.brush.smoothing.catch_up_on_end = false;
            let none = egui::Modifiers::NONE;
            tool_event(&mut app, ToolEvent::Down { x: 10.0, y: 60.0, pressure: 1.0 }, none);
            tool_event(&mut app, ToolEvent::Move { x: 100.0, y: 60.0, pressure: 1.0 }, none);
            tool_event(&mut app, ToolEvent::Up { x: 100.0, y: 60.0 }, none);
            // The Background Eraser has no Smoothing (#2138): its drag doesn't lag.
            if tool != Tool::BackgroundEraser {
                assert_eq!(px(&app, 100, 60), gray, "{tool:?}: a smoothed drag lags");
            }
            let shift = egui::Modifiers::SHIFT;
            tool_event(&mut app, ToolEvent::Down { x: 100.0, y: 110.0, pressure: 1.0 }, shift);
            tool_event(&mut app, ToolEvent::Up { x: 100.0, y: 110.0 }, shift);
            for y in [62, 85, 110] {
                assert_ne!(px(&app, 100, y), gray, "{tool:?}: the line reaches (100, {y})");
            }
            assert_eq!(app.session.tools.brush.smoothing.amount, 0.6);
        }
    }

    #[test]
    fn shift_click_interpolates_from_previous_strokes_endpoint_pressure() {
        let mut app = app();
        app.ui.tool = Tool::Brush;
        app.session.tools.brush.pressure_size = true;
        app.session.tools.brush.pressure_opacity = true;
        let none = egui::Modifiers::NONE;
        tool_event(&mut app, ToolEvent::Down { x: 10.0, y: 10.0, pressure: 0.2 }, none);
        tool_event(&mut app, ToolEvent::Move { x: 20.0, y: 20.0, pressure: 0.35 }, none);
        tool_event(&mut app, ToolEvent::Up { x: 20.0, y: 20.0 }, none);
        let before = app.session.documents()[0].history.past_len();

        let shift = egui::Modifiers::SHIFT;
        tool_event(&mut app, ToolEvent::Down { x: 100.0, y: 100.0, pressure: 0.85 }, shift);
        tool_event(&mut app, ToolEvent::Up { x: 100.0, y: 100.0 }, shift);
        let (_, stroke) = app.session.journal.iter().rev().find(|(id, _)| id == "paint.stroke").expect("connecting stroke committed");
        let points = stroke["points"].as_array().expect("stroke points array");
        assert_eq!(points.len(), 2, "one connecting segment, one stroke");
        assert_eq!(last_stroke_points(&app), vec![[20.0, 20.0], [100.0, 100.0]]);
        let pressure = |i: usize| points[i][2].as_f64().expect("pen pressure in stroke point");
        assert!((pressure(0) - 0.35).abs() < 1e-6, "line starts at previous pen pressure, not the new click's");
        assert!((pressure(1) - 0.85).abs() < 1e-6, "line ends at the new click's pen pressure");
        assert_eq!(app.session.documents()[0].history.past_len(), before + 1, "connecting line is one undo step");

        // Another Shift-click uses the just-completed endpoint, not the first stroke's.
        tool_event(&mut app, ToolEvent::Down { x: 80.0, y: 30.0, pressure: 0.55 }, shift);
        tool_event(&mut app, ToolEvent::Up { x: 80.0, y: 30.0 }, shift);
        let (_, next) = app.session.journal.iter().rev().find(|(id, _)| id == "paint.stroke").expect("next connecting stroke");
        let next = next["points"].as_array().expect("next stroke points");
        assert!((next[0][2].as_f64().unwrap() - 0.85).abs() < 1e-6);
        assert!((next[1][2].as_f64().unwrap() - 0.55).abs() < 1e-6);
    }

    #[test]
    fn shift_click_without_a_previous_stroke_is_a_dab() {
        let mut app = app();
        app.ui.tool = Tool::Brush;
        let shift = egui::Modifiers::SHIFT;
        tool_event(&mut app, ToolEvent::Down { x: 50.0, y: 50.0, pressure: 1.0 }, shift);
        tool_event(&mut app, ToolEvent::Up { x: 50.0, y: 50.0 }, shift);
        assert_eq!(last_stroke_points(&app), vec![[50.0, 50.0]]);
        // A new document doesn't connect to another document's stroke.
        app.run("file.new", json!({"width": 60, "height": 60, "background": "transparent"})).unwrap();
        tool_event(&mut app, ToolEvent::Down { x: 5.0, y: 5.0, pressure: 1.0 }, shift);
        tool_event(&mut app, ToolEvent::Up { x: 5.0, y: 5.0 }, shift);
        assert_eq!(last_stroke_points(&app), vec![[5.0, 5.0]]);
    }

    #[test]
    fn line_preview_needs_shift_a_previous_stroke_and_no_stroke_in_progress() {
        let mut app = app();
        app.ui.tool = Tool::Brush;
        assert_eq!(line_preview_start(&app, Tool::Brush, true), None, "no previous stroke");
        let none = egui::Modifiers::NONE;
        tool_event(&mut app, ToolEvent::Down { x: 10.0, y: 10.0, pressure: 1.0 }, none);
        tool_event(&mut app, ToolEvent::Move { x: 30.0, y: 20.0, pressure: 1.0 }, none);
        assert_eq!(line_preview_start(&app, Tool::Brush, true), None, "while painting");
        tool_event(&mut app, ToolEvent::Up { x: 30.0, y: 20.0 }, none);
        assert_eq!(line_preview_start(&app, Tool::Brush, true), Some([30.0, 20.0]));
        assert_eq!(line_preview_start(&app, Tool::Brush, false), None, "⇧ released");
        assert_eq!(line_preview_start(&app, Tool::Eraser, true), Some([30.0, 20.0]), "any painting tool");
        assert_eq!(line_preview_start(&app, Tool::Move, true), None);
        // Another document has no line start.
        app.run("file.new", json!({"width": 60, "height": 60})).unwrap();
        assert_eq!(line_preview_start(&app, Tool::Brush, true), None);
    }

    #[test]
    fn shift_click_guide_is_visible_between_the_stroke_and_pointer() {
        use crate::app::framework::BuildApp as _;
        use crate::canvas::testing::{document_area, to_screen};
        use egui::{Event, Modifiers, PointerButton, Pos2, Shape, vec2};
        use egui_kittest::Harness;

        fn shows_line(shape: &Shape, clip: egui::Rect, from: Pos2, to: Pos2) -> bool {
            if !clip.contains(from) || !clip.contains(to) {
                return false;
            }
            let spans = |a: Pos2, b: Pos2| a.distance(from) < 1.5 && b.distance(to) < 1.5;
            match shape {
                Shape::LineSegment { points: [a, b], .. } => spans(*a, *b) || spans(*b, *a),
                Shape::Path(path) if !path.closed => {
                    matches!(path.points.as_slice(), [a, b] if spans(*a, *b) || spans(*b, *a))
                }
                Shape::Vec(shapes) => shapes.iter().any(|shape| shows_line(shape, clip, from, to)),
                Shape::PaintChunk(shapes) => shapes.iter().any(|shape| shows_line(&shape.shape, clip.intersect(shape.clip_rect), from, to)),
                _ => false,
            }
        }

        let mut app = app();
        app.ui.tool = Tool::Brush;
        app.sync_views();
        let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(900.0, 600.0)).build_app(
            |ui, app: &mut PhotocraftApp| {
                egui::CentralPanel::default().show(ui, |ui| document_area(app, ui));
            },
            app,
        );
        h.run_steps(4);
        let start = to_screen(h.state(), [30.0, 35.0]);
        h.event(Event::PointerMoved(start));
        h.run_steps(1);
        for pressed in [true, false] {
            h.event(Event::PointerButton { pos: start, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
            h.run_steps(2);
        }
        let (_, [x, y, _]) = h.state().last_stroke_end.expect("the brush stroke supplies the guide's start");
        let from = to_screen(h.state(), [x, y]);
        let to = to_screen(h.state(), [90.0, 80.0]);
        let history = h.state().session.active().unwrap().history.past_len();
        let visible = |h: &Harness<'_, Box<PhotocraftApp>>| h.output().shapes.iter().any(|shape| shows_line(&shape.shape, shape.clip_rect, from, to));
        h.event(Event::PointerMoved(to));
        h.run_steps(2);
        assert!(!visible(&h), "no guide with Shift released");
        h.event(Event::ModifiersChanged(Modifiers::SHIFT));
        h.run_steps(2);
        assert!(visible(&h), "the guide is painted and its clip contains both ends");
        h.event(Event::ModifiersChanged(Modifiers::NONE));
        h.run_steps(2);
        assert!(!visible(&h), "releasing Shift hides the guide");
        assert_eq!(h.state().session.active().unwrap().history.past_len(), history, "previewing adds no history step");
    }
}

#[cfg(test)]
#[path = "eraser_shift_drag_axis_tests.rs"]
mod eraser_shift_drag_axis_tests;

#[cfg(test)]
#[path = "eraser_history_shift_drag_tests.rs"]
mod eraser_history_shift_drag_tests;

#[cfg(test)]
#[path = "stroke_constraint_background_eraser_axis_tests.rs"]
mod stroke_constraint_background_eraser_axis_tests;
