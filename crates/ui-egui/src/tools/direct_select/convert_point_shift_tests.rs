//! #12739: ⇧ while dragging with the Convert Point tool locks the dragged point onto a 45°
//! step about its anchor, keeping the drag's x component (measured in the reference app on the
//! document below). The two measured gestures differ at one angle: a drag FROM THE ANCHOR
//! prefers the horizontal step — (+60,+25) gives (+60,0) — while a handle-END drag takes the
//! nearest band — (+60,+25) gives (+60,+60) and (−78,+140) gives (−78,+78), the table's two
//! handle rows. ⇧ decides at the gesture's release: pressed during the drag it constrains from
//! then on, released during it the drag ends as today. Without ⇧, with other tools, and for
//! the vertical band whose component choice was not measured, the behaviour stays today's. The
//! lock is a rule of the pointer gesture only: an arrow-key nudge of a focused handle arrives
//! as a `Set` with nothing dragged, and ⇧ there stays the larger step (`NUDGE_FAR`). The
//! framework turns every ⇧ handle drag itself (a diagonal keeping the SHORTER offset), so the
//! Convert Point handle lock reads the pointer's own move instead of the turned handle.

use egui::Modifiers;
use photocraft_geom::Point;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::state::Tool;

/// The issue's measured test document: 800×600 px, a Work Path with a closed corner square
/// (100,300)(300,300)(300,500)(100,500), an open S-curve (400,450) smooth with out-handle
/// (500,350) to (700,450) smooth with in-handle (600,550), and (since the table's second handle
/// row) an open corner path (400,100) → (600,100) whose anchor (600,100) has its in-handle at
/// (500,200) and its out handle retracted at the anchor.
pub(super) fn app(tool: Tool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 600})).unwrap();
    let path = json!({"subpaths": [
        {"closed": true, "knots": [[100, 300], [300, 300], [300, 500], [100, 500]]},
        {"closed": false, "knots": [
            {"anchor": [400, 450], "out": [500, 350], "smooth": true},
            {"anchor": [700, 450], "in": [600, 550], "smooth": true},
        ]},
        {"closed": false, "knots": [
            [400, 100],
            {"anchor": [600, 100], "in": [500, 200]},
        ]},
    ]});
    app.run("path.set", json!({"name": "work", "path": path})).unwrap();
    app.sync_views();
    app.ui.tool = tool;
    app
}

pub(super) fn work(app: &PhotocraftApp) -> photocraft_doc::vector::Path {
    app.session.active().unwrap().doc.work_path.clone().unwrap()
}

pub(super) fn knot(app: &PhotocraftApp, subpath: usize, k: usize) -> photocraft_doc::Knot {
    work(app).subpaths[subpath].knots[k]
}

pub(super) fn steps(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.entries().len()
}

pub(super) fn p(x: f64, y: f64) -> Point {
    Point::new(x, y)
}

/// The pointer round-trips doc→screen→doc through the fit-zoomed view, so a dragged point can
/// land a few 1e-5 off; the measured steps are a whole component apart (25 px and more), so a
/// 1e-3 tolerance pins them exactly.
pub(super) fn close(a: Point, b: Point) -> bool {
    (a.x - b.x).abs() < 1e-3 && (a.y - b.y).abs() < 1e-3
}

/// A four-point drag with `mods` held on every event.
pub(super) fn drag(app: &mut PhotocraftApp, from: [f64; 2], to: [f64; 2], mods: Modifiers) {
    testing::press(app, from, mods);
    let mid = [(from[0] + to[0]) / 2.0, (from[1] + to[1]) / 2.0];
    testing::move_to(app, mid, mods);
    testing::move_to(app, to, mods);
    testing::release(app, to, mods);
}

/// Measured: a ⇧-drag from a corner by (+60,+25) gives the handles (+60,0) and (−60,0) in one history step. ⇧ counts at
/// the release. The vertical band, where the reference's component was not measured, keeps today's handles.
#[test]
fn shift_at_the_release_puts_a_corner_drags_handles_on_the_horizontal_step() {
    const OFF: Modifiers = Modifiers::NONE;
    const ON: Modifiers = Modifiers::SHIFT;
    let mut app = app(Tool::ConvertPoint);
    // One corner of the square per drag: the pull, ⇧ at the press and at the release, and where the out handle ends.
    for (k, by, start, end, out) in [
        (1, [60.0, 25.0], ON, ON, [60.0, 0.0]),
        (0, [60.0, 25.0], OFF, ON, [60.0, 0.0]),
        (2, [60.0, 25.0], ON, OFF, [60.0, 25.0]),
        (3, [10.0, 80.0], ON, ON, [10.0, 80.0]),
    ] {
        let (before, n) = (work(&app), steps(&app));
        let at = knot(&app, 0, k).anchor;
        let to = [at.x + by[0], at.y + by[1]];
        testing::press(&mut app, [at.x, at.y], start);
        testing::move_to(&mut app, [at.x + by[0] / 2.0, at.y + by[1] / 2.0], start);
        testing::move_to(&mut app, to, end);
        testing::release(&mut app, to, end);
        let made = knot(&app, 0, k);
        assert!(close(made.anchor, at), "corner {k}: the anchor stays: {made:?}");
        assert!(close(made.out_ctrl, p(at.x + out[0], at.y + out[1])), "corner {k}: the out handle: {made:?}");
        assert!(close(made.in_ctrl, p(at.x - out[0], at.y - out[1])), "corner {k}: the in handle mirrors it: {made:?}");
        assert!(made.smooth, "corner {k}: the drag makes a smooth point: {made:?}");
        assert_eq!(steps(&app), n + 1, "corner {k}: one history step");
        if k == 1 {
            assert!(app.session.undo());
            assert_eq!(work(&app), before);
        }
    }
}

/// Measured, both handle rows of the table: a ⇧-drag of a handle's end lands on the nearest 45° ray about the anchor
/// with the pointer's x kept, (−78,+140) on (−78,+78) and (+60,+25) on (+60,+60). The second is grabbed 2 px right and
/// 1 px below its end: the lock works on the handle as the pointer moved it, not on the release point.
#[test]
fn shift_drag_of_a_handle_end_lands_on_the_diagonal_step_keeping_the_x_component() {
    let mut app = app(Tool::ConvertPoint);
    for (s, from, to, end) in [(1, [600.0, 550.0], [622.0, 590.0], p(622.0, 528.0)), (2, [502.0, 201.0], [662.0, 126.0], p(660.0, 160.0))] {
        let (anchor, neighbour) = (knot(&app, s, 1).anchor, knot(&app, s, 0));
        testing::click(&mut app, [anchor.x, anchor.y], Modifiers::COMMAND);
        assert_eq!(app.ui.direct_selection.anchors, vec![[s, 1]], "⌘-click shows the handles");
        let n = steps(&app);
        drag(&mut app, from, to, Modifiers::SHIFT);
        let k = knot(&app, s, 1);
        assert!(close(k.in_ctrl, end), "the handle ends on the diagonal, x kept: {k:?}");
        assert!(close(k.out_ctrl, anchor), "the opposite handle is unchanged: {k:?}");
        assert_eq!(knot(&app, s, 0), neighbour, "the neighbour knot is unchanged");
        assert_eq!(steps(&app), n + 1, "one history step for the handle drag");
    }
}

#[test]
fn direct_selection_shift_anchor_drag_keeps_todays_lock() {
    // The #5475 lock: ⇧ keeps a Direct Selection anchor drag on the axis the framework's 30°
    // AXIS_BAND rule picks (#13243: (+60,+25) flattens to (+60,0)); the Convert Point step lock
    // must not reach it.
    let mut app = app(Tool::DirectSelection);
    drag(&mut app, [300.0, 500.0], [360.0, 525.0], Modifiers::SHIFT);
    assert!(close(knot(&app, 0, 2).anchor, p(360.0, 500.0)), "the anchor drag keeps its own 45° rule");
}

/// The #12736 fixture: a 200×200 document, a square whose knot 1 at (120,40) is smooth with its
/// handles at (100,40) and (140,40). Its out-handle sits 20 px right of the anchor, inside the ⇧
/// lock's axis band, so a lock applied to a 10 px move lands the handle back where it started.
fn square_app(tool: Tool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 200})).unwrap();
    let path = json!({"subpaths": [{"closed": true, "knots": [
        [40, 40],
        {"anchor": [120, 40], "in": [100, 40], "out": [140, 40], "smooth": true},
        [120, 120],
        [40, 120],
    ]}]});
    app.run("path.set", json!({"name": "work", "path": path})).unwrap();
    app.sync_views();
    app.ui.tool = tool;
    app
}

#[test]
fn a_shift_arrow_nudge_of_a_convert_point_handle_keeps_todays_axis_move() {
    // An arrow-key nudge is no gesture: it arrives as a `Set` with nothing dragged, and ⇧ there is
    // only the larger 10 px step (craft-libs NUDGE_FAR). The ⇧ handle lock of #12739 belongs to
    // pointer drags, so this nudge keeps today's axis move: the out-handle (140,40) goes to
    // (140,50) and the smooth mirror follows.
    let mut app = square_app(Tool::ConvertPoint);
    testing::click(&mut app, [120.0, 40.0], Modifiers::COMMAND);
    assert_eq!(app.ui.direct_selection.anchors, vec![[0, 1]], "⌘-click shows the handles");
    testing::click(&mut app, [140.0, 40.0], Modifiers::NONE);
    let n = steps(&app);
    testing::key(&mut app, egui::Key::ArrowDown, Modifiers::SHIFT);
    let k = knot(&app, 0, 1);
    assert!(close(k.out_ctrl, p(140.0, 50.0)), "⇧⬇ nudges the handle 10 px, in {} step(s): {k:?}", steps(&app) - n);
    // The nudge is not independent (`independent: mods.alt`), so the engine keeps the point smooth:
    // the in-handle keeps its own 20 px length on the ray opposite the moved out one.
    assert!(close(k.in_ctrl, p(102.11146, 31.05573)), "the smooth mirror follows: {k:?}");
    assert_eq!(steps(&app), n + 1, "one history step for the nudge");
}

#[test]
fn direct_selection_shift_handle_drag_keeps_todays_turn() {
    // A Direct Selection handle drag with ⇧ is not the Convert Point lock of #12739: it keeps the
    // framework's own turn (craft-libs 45c8a4a3f, the nearest 45° about the anchor, a diagonal
    // keeping the shorter offset: (−78,+140) gives (−78,+78)). The anchor's retracted other
    // handle has no length to turn, so it stays at the anchor and the point stays smooth.
    let mut app = app(Tool::DirectSelection);
    testing::click(&mut app, [700.0, 450.0], Modifiers::NONE);
    drag(&mut app, [600.0, 550.0], [622.0, 590.0], Modifiers::SHIFT);
    let k = knot(&app, 1, 1);
    assert!(close(k.in_ctrl, p(622.0, 528.0)), "the dragged handle takes the framework's turn: {k:?}");
    assert!(close(k.out_ctrl, p(700.0, 450.0)), "the retracted other handle stays put: {k:?}");
    assert!(k.smooth, "and the point stays smooth: {k:?}");
}

/// Space held during the Convert Point drag moves the anchor with its handles, and the result is what the preview showed:
/// the anchor stays where Space took it, `out` is where the pointer ended and the in handle mirrors it through the moved
/// anchor, in one history step. Without the move passed on, the anchor went back to the press point.
#[test]
fn space_during_the_drag_moves_the_anchor_with_its_handles() {
    use craft::keymap::{Key, Mods};
    use craft::ui::runtime::windows::{Released, WindowHost};

    const NONE: Modifiers = Modifiers::NONE;
    let mut app = app(Tool::ConvertPoint);
    let (before, n) = (work(&app), steps(&app));
    testing::press(&mut app, [300.0, 300.0], NONE);
    testing::move_to(&mut app, [350.0, 330.0], NONE);
    let window = WindowHost::of(&testing::ctx(&app));
    window.inject_key(egui::ViewportId::ROOT, Key::Space, Mods::NONE, true);
    testing::frame(&mut app);
    testing::move_to(&mut app, [350.0, 370.0], NONE);
    window.inject_release(egui::ViewportId::ROOT, None, Released::Key(Key::Space));
    testing::frame(&mut app);
    testing::move_to(&mut app, [360.0, 370.0], NONE);
    testing::release(&mut app, [360.0, 370.0], NONE);
    window.end_injection();
    let made = knot(&app, 0, 1);
    assert!(close(made.anchor, p(300.0, 340.0)), "the anchor moved with Space: {made:?}");
    assert!(close(made.out_ctrl, p(360.0, 370.0)), "the out handle is where the pointer ended: {made:?}");
    assert!(close(made.in_ctrl, p(240.0, 310.0)), "the in handle mirrors it through the moved anchor: {made:?}");
    assert!(made.smooth, "the drag makes a smooth point: {made:?}");
    assert_eq!(steps(&app), n + 1, "one history step");
    assert!(app.session.undo());
    assert_eq!(work(&app), before);
}

/// Captures the painted shapes of one frame while a drag is still in progress.
fn painted_shapes(app: &mut PhotocraftApp) -> Vec<egui::epaint::ClippedShape> {
    app.canvas_tools.frames.as_mut().expect("frames ran").record_paint();
    testing::frame(app);
    let mut paint = app.canvas_tools.frames.as_mut().and_then(|f| f.take_paint()).expect("paint recorded");
    paint.textures_delta.clear();
    paint.shapes
}

/// Whether `shapes` paints an untextured mark vertex (a handle end dot or handle line end) within
/// 1.5 screen points of `screen`.
fn paints_mark_at(shapes: &[egui::epaint::ClippedShape], screen: egui::Pos2) -> bool {
    fn has_vertex(shape: &egui::Shape, screen: egui::Pos2) -> bool {
        match shape {
            egui::Shape::Mesh(mesh) if mesh.texture_id == egui::TextureId::default() => mesh.vertices.iter().any(|v| v.pos.distance(screen) <= 1.5),
            egui::Shape::Vec(list) => list.iter().any(|s| has_vertex(s, screen)),
            egui::Shape::PaintChunk(chunk) => chunk.iter().any(|s| has_vertex(&s.shape, screen)),
            _ => false,
        }
    }
    shapes.iter().any(|s| has_vertex(&s.shape, screen))
}

/// #15881: during a ⇧-drag from corner (300,300) by (+60,+25), the drawn out-handle and its mirror
/// already sit at (360,300) and (240,300) while the button is still down, not under the pointer.
/// The vertical band keeps its unconstrained preview.
#[test]
fn corner_shift_drag_draws_locked_handles_while_dragging() {
    let mut app = app(Tool::ConvertPoint);
    let n = steps(&app);
    testing::press(&mut app, [300.0, 300.0], Modifiers::SHIFT);
    testing::move_to(&mut app, [330.0, 312.5], Modifiers::SHIFT);
    testing::move_to(&mut app, [360.0, 325.0], Modifiers::SHIFT);
    let shapes = painted_shapes(&mut app);
    assert!(paints_mark_at(&shapes, testing::to_screen(&app, [360.0, 300.0])), "out-handle preview sits at locked (360,300)");
    assert!(paints_mark_at(&shapes, testing::to_screen(&app, [240.0, 300.0])), "mirrored in-handle preview sits at locked (240,300)");
    assert!(!paints_mark_at(&shapes, testing::to_screen(&app, [360.0, 325.0])), "unconstrained pointer position (360,325) is not drawn");
    assert!(!paints_mark_at(&shapes, testing::to_screen(&app, [240.0, 275.0])), "unconstrained mirror (240,275) is not drawn");
    testing::release(&mut app, [360.0, 325.0], Modifiers::SHIFT);
    let made = knot(&app, 0, 1);
    assert!(close(made.out_ctrl, p(360.0, 300.0)), "committed out-handle matches preview: {made:?}");
    assert!(close(made.in_ctrl, p(240.0, 300.0)), "committed in-handle matches preview: {made:?}");
    assert_eq!(steps(&app), n + 1, "one history step");

    // Vertical band (|dx| <= |dy|/2): preview stays unconstrained.
    testing::press(&mut app, [100.0, 500.0], Modifiers::SHIFT);
    testing::move_to(&mut app, [105.0, 540.0], Modifiers::SHIFT);
    testing::move_to(&mut app, [110.0, 580.0], Modifiers::SHIFT);
    let shapes = painted_shapes(&mut app);
    assert!(paints_mark_at(&shapes, testing::to_screen(&app, [110.0, 580.0])), "vertical band out-handle stays unconstrained");
    assert!(paints_mark_at(&shapes, testing::to_screen(&app, [90.0, 420.0])), "vertical band in-handle stays unconstrained");
    testing::release(&mut app, [110.0, 580.0], Modifiers::SHIFT);
}

/// #15881: during a ⇧ handle-end drag with Convert Point (both measured rows, including the one
/// where the overlay's shorter-offset turn differs from the x-keeping step) and with Direct
/// Selection's ⌥⇧ (#16597), the drawn handle already sits on the locked step before release.
#[test]
fn handle_end_shift_drag_draws_locked_handle_while_dragging() {
    let mut app = app(Tool::ConvertPoint);
    for (s, from, to, locked, not_drawn) in [
        (1, [600.0, 550.0], [622.0, 590.0], [622.0, 528.0], vec![[622.0, 590.0]]),
        (2, [502.0, 201.0], [662.0, 126.0], [660.0, 160.0], vec![[660.0, 125.0], [625.0, 125.0]]),
    ] {
        let anchor = knot(&app, s, 1).anchor;
        testing::click(&mut app, [anchor.x, anchor.y], Modifiers::COMMAND);
        let n = steps(&app);
        testing::press(&mut app, from, Modifiers::SHIFT);
        let mid = [(from[0] + to[0]) / 2.0, (from[1] + to[1]) / 2.0];
        testing::move_to(&mut app, mid, Modifiers::SHIFT);
        testing::move_to(&mut app, to, Modifiers::SHIFT);
        let shapes = painted_shapes(&mut app);
        assert!(paints_mark_at(&shapes, testing::to_screen(&app, locked)), "subpath {s}: drawn handle sits at locked {locked:?}");
        for wrong in not_drawn {
            assert!(!paints_mark_at(&shapes, testing::to_screen(&app, wrong)), "subpath {s}: handle is not drawn at {wrong:?}");
        }
        testing::release(&mut app, to, Modifiers::SHIFT);
        assert!(close(knot(&app, s, 1).in_ctrl, p(locked[0], locked[1])), "subpath {s}: committed handle matches preview");
        assert_eq!(steps(&app), n + 1, "subpath {s}: one history step");
    }

    // Regression: when the locked handle equals its pre-drag position (subpath 2: (500,200) -> (500,170)
    // locks back to (500,200), whereas the overlay's shorter-offset turn draws (530,170)), the preview
    // still replaces the overlay's paint and keeps the drawn handle at (500,200).
    let mut app = self::app(Tool::ConvertPoint);
    testing::click(&mut app, [600.0, 100.0], Modifiers::COMMAND);
    testing::press(&mut app, [500.0, 200.0], Modifiers::SHIFT);
    testing::move_to(&mut app, [500.0, 185.0], Modifiers::SHIFT);
    testing::move_to(&mut app, [500.0, 170.0], Modifiers::SHIFT);
    let shapes = painted_shapes(&mut app);
    assert!(paints_mark_at(&shapes, testing::to_screen(&app, [500.0, 200.0])), "handle stays drawn at pre-drag locked (500,200)");
    assert!(!paints_mark_at(&shapes, testing::to_screen(&app, [530.0, 170.0])), "overlay's shorter-offset (530,170) is not drawn");
    testing::release(&mut app, [500.0, 170.0], Modifiers::SHIFT);
    assert!(close(knot(&app, 2, 1).in_ctrl, p(500.0, 200.0)), "committed handle stays at (500,200)");

    // Direct Selection ⌥⇧ handle drag (#16597): live preview matches the x-keeping step, not the overlay's shorter-offset turn.
    let mut app = self::app(Tool::DirectSelection);
    let both = Modifiers { shift: true, ..Modifiers::ALT };
    testing::click(&mut app, [600.0, 100.0], Modifiers::COMMAND);
    testing::press(&mut app, [500.0, 200.0], both);
    testing::move_to(&mut app, [580.0, 160.0], both);
    testing::move_to(&mut app, [660.0, 125.0], both);
    let shapes = painted_shapes(&mut app);
    assert!(paints_mark_at(&shapes, testing::to_screen(&app, [660.0, 160.0])), "Direct Selection ⌥⇧ draws locked (660,160)");
    assert!(!paints_mark_at(&shapes, testing::to_screen(&app, [625.0, 125.0])), "Direct Selection ⌥⇧ does not draw shorter-offset (625,125)");
    testing::release(&mut app, [660.0, 125.0], both);
    assert!(close(knot(&app, 2, 1).in_ctrl, p(660.0, 160.0)), "Direct Selection ⌥⇧ commits locked (660,160)");
}

/// #15881: pressing or releasing ⇧ mid-drag updates the drawn handle on the next pointer move.
#[test]
fn toggling_shift_mid_drag_updates_the_drawn_handle() {
    let mut app = app(Tool::ConvertPoint);
    let n = steps(&app);
    testing::press(&mut app, [300.0, 300.0], Modifiers::NONE);
    testing::move_to(&mut app, [330.0, 312.5], Modifiers::NONE);
    testing::move_to(&mut app, [360.0, 325.0], Modifiers::NONE);
    let shapes = painted_shapes(&mut app);
    assert!(paints_mark_at(&shapes, testing::to_screen(&app, [360.0, 325.0])), "without Shift, out-handle follows pointer");
    assert!(!paints_mark_at(&shapes, testing::to_screen(&app, [360.0, 300.0])), "without Shift, locked step is not drawn");

    // Press Shift mid-drag: next pointer move locks both drawn handles.
    testing::move_to(&mut app, [360.0, 326.0], Modifiers::SHIFT);
    let shapes = painted_shapes(&mut app);
    assert!(paints_mark_at(&shapes, testing::to_screen(&app, [360.0, 300.0])), "pressing Shift mid-drag locks out-handle to (360,300)");
    assert!(paints_mark_at(&shapes, testing::to_screen(&app, [240.0, 300.0])), "pressing Shift mid-drag locks in-handle to (240,300)");
    assert!(!paints_mark_at(&shapes, testing::to_screen(&app, [360.0, 326.0])), "unconstrained position is no longer drawn");

    // Release Shift mid-drag: next pointer move returns to unconstrained.
    testing::move_to(&mut app, [360.0, 325.0], Modifiers::NONE);
    let shapes = painted_shapes(&mut app);
    assert!(paints_mark_at(&shapes, testing::to_screen(&app, [360.0, 325.0])), "releasing Shift mid-drag unlocks out-handle");
    assert!(paints_mark_at(&shapes, testing::to_screen(&app, [240.0, 275.0])), "releasing Shift mid-drag unlocks in-handle");
    assert!(!paints_mark_at(&shapes, testing::to_screen(&app, [360.0, 300.0])), "locked step is no longer drawn");

    // Press Shift again and release: commits the locked step in one history step.
    testing::move_to(&mut app, [360.0, 324.0], Modifiers::SHIFT);
    let shapes = painted_shapes(&mut app);
    assert!(paints_mark_at(&shapes, testing::to_screen(&app, [360.0, 300.0])), "re-pressing Shift locks out-handle again");
    testing::release(&mut app, [360.0, 324.0], Modifiers::SHIFT);
    let made = knot(&app, 0, 1);
    assert!(close(made.out_ctrl, p(360.0, 300.0)), "committed out-handle is (360,300): {made:?}");
    assert!(close(made.in_ctrl, p(240.0, 300.0)), "committed in-handle is (240,300): {made:?}");
    assert_eq!(steps(&app), n + 1, "one history step for the whole drag");
}
