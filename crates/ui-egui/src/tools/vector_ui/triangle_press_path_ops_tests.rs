//! #13366: the modifiers held when the Triangle tool's button goes down add the drag to the active
//! shape layer — Shift Combine Shapes, Alt Subtract Front Shape, both Intersect Shape Areas — each as
//! one History step. A plain press, and a modifier that only goes down after the press, still make a
//! new layer. The cases the issue leaves unmeasured keep the options bar's rule, as for the other shape
//! tools (`rectangle_press_path_ops_tests`).
//!
//! Every expected position here is computed from the drag's own corners, not read off a measurement:
//! see [`inscribed_equilateral`].

use egui::Modifiers;
use photocraft_doc::LayerContent;
use photocraft_doc::vector::{Path, PathOp};
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::{ToolEvent, tool_event};
use crate::state::Tool;

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 1000, "height": 800})).unwrap();
    app.sync_views();
    // The shape's contextual task bar (#29033) would take presses meant for the canvas.
    app.ui.panels.context_task_bar = false;
    // Each box is the drag's own, not pulled onto the other components' edges.
    app.ui.extras.snap = false;
    app.ui.tool = Tool::Triangle;
    app
}

/// A Triangle drag from `from` to `to`: `press_mods` held when the button goes down, `drag_mods` held
/// for the moves and the release.
fn drag(app: &mut PhotocraftApp, from: [f64; 2], to: [f64; 2], press_mods: Modifiers, drag_mods: Modifiers) {
    tool_event(app, ToolEvent::Down { x: from[0], y: from[1], pressure: 1.0 }, press_mods);
    let middle = [(from[0] + to[0]) / 2.0, (from[1] + to[1]) / 2.0];
    tool_event(app, ToolEvent::Move { x: middle[0], y: middle[1], pressure: 1.0 }, drag_mods);
    tool_event(app, ToolEvent::Move { x: to[0], y: to[1], pressure: 1.0 }, drag_mods);
    tool_event(app, ToolEvent::Up { x: to[0], y: to[1] }, drag_mods);
}

/// The reference drag: the plain triangle that becomes `Triangle 1`, in the box (400, 300) to
/// (600, 400) with its apex on the box's top edge at (500, 300).
fn base_triangle(app: &mut PhotocraftApp) {
    drag(app, [400.0, 300.0], [600.0, 400.0], Modifiers::NONE, Modifiers::NONE);
}

fn shape_layers(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().doc.layers.iter().filter(|l| matches!(l.content, LayerContent::Shape(_))).count()
}

/// The path of the shape layer named `name`.
fn shape_named(app: &PhotocraftApp, name: &str) -> Path {
    let st = app.session.active().unwrap();
    st.doc
        .layers
        .iter()
        .find(|l| l.name == name)
        .and_then(|l| match &l.content {
            LayerContent::Shape(sh) => Some(sh.path.clone()),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no shape layer named {name}"))
}

/// The anchors of a subpath.
fn anchors(s: &photocraft_doc::vector::Subpath) -> Vec<(f64, f64)> {
    s.knots.iter().map(|k| (k.anchor.x, k.anchor.y)).collect()
}

/// The box around `a`, as (x0, y0, x1, y1).
fn box_of(a: &[(f64, f64)]) -> (f64, f64, f64, f64) {
    let x = |p: &(f64, f64)| p.0;
    let y = |p: &(f64, f64)| p.1;
    (
        a.iter().map(x).fold(f64::INFINITY, f64::min),
        a.iter().map(y).fold(f64::INFINITY, f64::min),
        a.iter().map(x).fold(f64::NEG_INFINITY, f64::max),
        a.iter().map(y).fold(f64::NEG_INFINITY, f64::max),
    )
}

/// `got` within `within` of `want` on every edge. Align Edges rounds the committed shape to document
/// pixels, so a drag lands up to a pixel off the box its corners ask for.
fn near(got: (f64, f64, f64, f64), want: (f64, f64, f64, f64), within: f64) -> bool {
    let off = |a: f64, b: f64| (a - b).abs() <= within;
    off(got.0, want.0) && off(got.1, want.1) && off(got.2, want.2) && off(got.3, want.3)
}

/// The three corners of the equilateral triangle the Triangle tool draws in a ⇧ box `b` (#13351's
/// rule, worked out from the box here): the square of the box's shorter side, and inside it the
/// triangle inscribed in that square's inscribed circle, apex up. So with `r` the shorter side's
/// half, the apex is the top edge's midpoint, and the base lies `r / 2` below the centre, `√3 · r / 2`
/// out to either side of it.
fn inscribed_equilateral(b: (f64, f64, f64, f64)) -> Vec<(f64, f64)> {
    let (x0, y0, x1, y1) = b;
    let (cx, cy) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
    let r = (x1 - x0).min(y1 - y0) / 2.0;
    vec![(cx, cy - r), (cx - r * 3f64.sqrt() / 2.0, cy + r / 2.0), (cx + r * 3f64.sqrt() / 2.0, cy + r / 2.0)]
}

/// The three side lengths of a triangle, shortest first.
fn sides(a: &[(f64, f64)]) -> Vec<f64> {
    let len = |p: (f64, f64), q: (f64, f64)| ((p.0 - q.0).powi(2) + (p.1 - q.1).powi(2)).sqrt();
    let mut v = vec![len(a[0], a[1]), len(a[1], a[2]), len(a[2], a[0])];
    v.sort_by(|x, y| x.total_cmp(y));
    v
}

/// The History length before the next command.
fn history_len(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

/// The drag left exactly one History step, under `label`.
fn one_step(app: &PhotocraftApp, before: usize, label: &str) {
    let st = app.session.active().unwrap();
    assert_eq!(st.history.past_len(), before + 1, "one History step");
    assert_eq!(st.history.undo_label(), Some(label), "named for the step");
}

/// Over the options bar's Exclude, which the next plain press uses again.
#[test]
fn the_press_modifiers_add_to_the_active_triangle_for_one_drag() {
    let (shift, alt) = (Modifiers::SHIFT, Modifiers::ALT);
    let mut app = app();
    base_triangle(&mut app);
    app.ui.tool_options.shape_path_op = "exclude".into();
    let layers = shape_layers(&app);
    for (mods, from, to, want) in [
        // The drag box is square, so the ⇧ square is the drag box.
        (shift, [450.0, 450.0], [550.0, 550.0], box_of(&inscribed_equilateral((450.0, 450.0, 550.0, 550.0)))),
        // ⌥ makes the press the box's centre: (450, 250) ± (100, 100).
        (alt, [450.0, 250.0], [550.0, 350.0], (350.0, 150.0, 550.0, 350.0)),
        (shift | alt, [450.0, 250.0], [550.0, 350.0], box_of(&inscribed_equilateral((350.0, 150.0, 550.0, 350.0)))),
    ] {
        let before = history_len(&app);
        drag(&mut app, from, to, mods, mods);
        let a = anchors(shape_named(&app, "Triangle 1").subpaths.last().unwrap());
        assert_eq!(a.len(), 3, "{mods:?}: the component is a triangle: {a:?}");
        assert!(near(box_of(&a), want, 2.0), "{mods:?}: got {:?}, want {want:?}", box_of(&a));
        one_step(&app, before, "Triangle Tool");
    }
    let before = history_len(&app);
    drag(&mut app, [450.0, 450.0], [550.0, 550.0], Modifiers::NONE, Modifiers::NONE);
    one_step(&app, before, "Add Shape");
    let ops: Vec<PathOp> = shape_named(&app, "Triangle 1").subpaths.iter().map(|s| s.op).collect();
    assert_eq!(ops, [PathOp::Combine, PathOp::Combine, PathOp::Subtract, PathOp::Intersect, PathOp::Exclude]);
    assert_eq!(shape_layers(&app), layers, "no new layer");
}

#[test]
fn a_modifier_held_only_after_the_press_still_makes_a_new_layer() {
    let mut app = app();
    base_triangle(&mut app);
    let (before, layers) = (history_len(&app), shape_layers(&app));
    // Shift goes down with the first move, not at the press: it still constrains the drag.
    drag(&mut app, [450.0, 450.0], [550.0, 550.0], Modifiers::NONE, Modifiers::SHIFT);
    assert_eq!(shape_layers(&app), layers + 1, "a new shape layer, as today");
    let path = shape_named(&app, "Triangle 2");
    assert_eq!(path.subpaths.len(), 1, "with one component of its own");
    let a = anchors(&path.subpaths[0]);
    let s = sides(&a);
    assert!((s[2] - s[0]).abs() < 1.0, "and still equilateral, so Shift reached the shape: {s:?}");
    one_step(&app, before, "Triangle Tool");
}

#[test]
fn a_press_holding_alt_over_no_shape_layer_is_the_colour_sample_and_draws_no_layer() {
    // Not measured by this issue and unchanged by it: with no shape layer active an Alt press is the
    // colour sample (#13364), which the tool host takes before the Shape tool sees the press, so no
    // shape layer is made at all - while the same drag with Shift, or with nothing held, makes one.
    let mut app = app();
    let layers = shape_layers(&app);
    drag(&mut app, [450.0, 450.0], [550.0, 550.0], Modifiers::ALT, Modifiers::ALT);
    assert_eq!(shape_layers(&app), layers, "no shape layer, as today");
}
