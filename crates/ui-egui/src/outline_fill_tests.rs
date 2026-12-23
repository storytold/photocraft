//! The Outline Fill tool on the canvas: a closed drag fills, Alt-click points fill when Alt is let go or on Enter,
//! Escape fills nothing, and the Mode list's Clear erases. Shape drags a rectangle or an ellipse instead; Style,
//! Feather and New Layer reach `paint.outlineFill`.

use egui::{Key, Modifiers};
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::state::Tool;

/// A square outline well inside the 200 × 150 document, ending back at its start.
const SQUARE: [[f64; 2]; 5] = [[40.0, 30.0], [120.0, 30.0], [120.0, 100.0], [40.0, 100.0], [40.0, 30.0]];

/// A white 200 × 150 document with the Outline Fill tool, anti-aliasing off so edges are exact.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 150, "background": "white"})).unwrap();
    app.sync_views();
    app.ui.tool = Tool::OutlineFill;
    app.ui.tool_options.anti_alias = false;
    app
}

fn px(app: &PhotocraftApp, x: i32, y: i32) -> Vec<f32> {
    let st = app.session.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().pixel(x, y)
}

fn white(p: &[f32]) -> bool {
    p[..3].iter().all(|&v| v > 0.99)
}

fn past(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

fn last_step(app: &PhotocraftApp) -> Option<String> {
    app.session.active().unwrap().history.entries().last().cloned()
}

/// Drags along the square in 4 px steps, as a hand would, and lets go at its start.
fn drag_square(app: &mut PhotocraftApp) {
    testing::press(app, SQUARE[0], Modifiers::NONE);
    for w in SQUARE.windows(2) {
        let n = ((w[1][0] - w[0][0]).abs().max((w[1][1] - w[0][1]).abs()) / 4.0).ceil() as usize;
        for k in 1..=n {
            let t = k as f64 / n as f64;
            testing::move_to(app, [w[0][0] + (w[1][0] - w[0][0]) * t, w[0][1] + (w[1][1] - w[0][1]) * t], Modifiers::NONE);
        }
    }
    testing::release(app, SQUARE[4], Modifiers::NONE);
}

#[test]
fn a_closed_drag_fills_the_inside_in_one_step_without_selecting() {
    let mut app = app();
    let before = past(&app);
    drag_square(&mut app);
    assert!(!white(&px(&app, 80, 65)), "the inside takes the foreground: {:?}", px(&app, 80, 65));
    assert!(white(&px(&app, 20, 20)), "outside stays white");
    assert!(white(&px(&app, 150, 120)), "outside stays white");
    assert_eq!(past(&app), before + 1);
    assert_eq!(last_step(&app).as_deref(), Some("Outline Fill"));
    assert!(app.session.active().unwrap().doc.selection.is_none(), "the outline fills; it does not select");
    assert!(!app.canvas_tools.outline_fill.outline_open());
}

/// Holds Alt and clicks `points`: straight segments, the outline left open while Alt stays down. Each click is a
/// press and a release, so quick clicks are not counted as the double-click that closes the outline.
fn alt_clicks(app: &mut PhotocraftApp, points: &[[f64; 2]]) {
    testing::modifiers(app, Modifiers::ALT);
    for p in points {
        testing::press(app, *p, Modifiers::ALT);
        testing::release(app, *p, Modifiers::ALT);
    }
}

#[test]
fn alt_click_points_fill_when_alt_is_let_go() {
    let mut app = app();
    let before = past(&app);
    alt_clicks(&mut app, &SQUARE[..4]);
    assert!(app.canvas_tools.outline_fill.outline_open(), "straight segments keep the outline open");
    assert_eq!(past(&app), before, "nothing fills until the outline closes");
    testing::modifiers(&mut app, Modifiers::NONE);
    assert!(!app.canvas_tools.outline_fill.outline_open());
    assert!(!white(&px(&app, 80, 65)));
    assert!(white(&px(&app, 20, 20)));
    assert_eq!(past(&app), before + 1);
}

#[test]
fn enter_closes_and_fills() {
    let mut app = app();
    let before = past(&app);
    alt_clicks(&mut app, &SQUARE[..4]);
    testing::key(&mut app, Key::Enter, Modifiers::ALT);
    assert!(!app.canvas_tools.outline_fill.outline_open());
    assert!(!white(&px(&app, 80, 65)));
    assert_eq!(past(&app), before + 1);
}

#[test]
fn escape_ends_the_outline_without_a_fill() {
    let mut app = app();
    let before = past(&app);
    alt_clicks(&mut app, &SQUARE[..3]);
    assert!(app.canvas_tools.outline_fill.outline_open());
    testing::key(&mut app, Key::Escape, Modifiers::ALT);
    assert!(!app.canvas_tools.outline_fill.outline_open());
    testing::modifiers(&mut app, Modifiers::NONE);
    assert!(white(&px(&app, 100, 50)));
    assert_eq!(past(&app), before, "no history step");
}

#[test]
fn clear_mode_erases_the_inside() {
    let mut app = app();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.fill", json!({"contents": "color", "color": "#0000ff"})).unwrap();
    app.ui.tool_options.outline_fill_clear = true;
    drag_square(&mut app);
    assert!(px(&app, 80, 65)[3] < 0.01, "the inside is cleared: {:?}", px(&app, 80, 65));
    assert!(px(&app, 20, 20)[3] > 0.99, "outside keeps its paint");
}

#[test]
fn switching_tools_drops_an_open_outline() {
    let mut app = app();
    let before = past(&app);
    alt_clicks(&mut app, &SQUARE[..3]);
    assert!(app.canvas_tools.outline_fill.outline_open());
    app.ui.tool = Tool::Brush;
    testing::frame(&mut app);
    assert!(!app.canvas_tools.outline_fill.outline_open());
    testing::modifiers(&mut app, Modifiers::NONE);
    assert_eq!(past(&app), before, "the dropped outline fills nothing");
}

#[test]
fn changing_shape_drops_an_open_outline() {
    let mut app = app();
    let before = past(&app);
    alt_clicks(&mut app, &SQUARE[..3]);
    assert!(app.canvas_tools.outline_fill.outline_open());
    app.ui.tool_options.outline_fill_shape = "rectangle".into();
    testing::frame(&mut app);
    assert!(!app.canvas_tools.outline_fill.outline_open());
    testing::modifiers(&mut app, Modifiers::NONE);
    assert_eq!(past(&app), before, "the dropped outline fills nothing");
}

#[test]
fn new_layer_fills_over_a_hidden_layer() {
    let mut app = app();
    app.run("layer.hideLayers", json!({})).unwrap();
    app.ui.tool_options.outline_fill_new_layer = true;
    let before = past(&app);
    drag_square(&mut app);
    assert_eq!(past(&app), before + 1, "the press is not refused: {}", app.ui.status);
    assert!(px(&app, 80, 65)[3] > 0.99, "the new layer takes the fill");
}

#[test]
fn clear_with_new_layer_checked_is_refused_at_the_press_on_a_hidden_layer() {
    // Clear erases, so the fill stays in place and the hidden layer refuses it before any outline is drawn.
    let mut app = app();
    app.run("layer.hideLayers", json!({})).unwrap();
    app.ui.tool_options.outline_fill_new_layer = true;
    app.ui.tool_options.outline_fill_clear = true;
    let before = past(&app);
    testing::press(&mut app, SQUARE[0], Modifiers::NONE);
    assert!(!app.canvas_tools.outline_fill.outline_open(), "the press does not start an outline");
    assert_eq!(app.ui.status, photocraft_engine::hidden_target::HIDDEN);
    testing::release(&mut app, SQUARE[0], Modifiers::NONE);
    assert_eq!(past(&app), before);
}

#[test]
fn average_fills_with_the_mean_colour_inside_and_all_layers_reads_the_image() {
    let mut app = app();
    // The square's left half red and its right half yellow, on the Background.
    app.run("select.rect", json!({"x": 40, "y": 30, "width": 40, "height": 70, "antiAlias": false})).unwrap();
    app.run("edit.fill", json!({"contents": "color", "color": "#ff0000"})).unwrap();
    app.run("select.rect", json!({"x": 80, "y": 30, "width": 40, "height": 70, "antiAlias": false})).unwrap();
    app.run("edit.fill", json!({"contents": "color", "color": "#ffff00"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app.ui.tool_options.outline_fill_average = true;
    drag_square(&mut app);
    let p = px(&app, 60, 65);
    assert!(p[0] > 0.98 && (p[1] - 0.5).abs() < 0.03 && p[2] < 0.02, "the inside is the red/yellow average, orange: {p:?}");
    assert_eq!(px(&app, 100, 65), p, "both halves take the same colour");

    // On an empty layer there is nothing to average until All Layers reads the image below.
    app.run("layer.new.layer", json!({})).unwrap();
    let before = past(&app);
    drag_square(&mut app);
    assert_eq!(past(&app), before, "nothing to average: no state");
    let open = app.framework.dialogs.open_dialogs();
    let says = |d: &&_| -> bool { format!("{:?}", d).contains("no pixels inside the outline") };
    let alert = open.iter().find(says).map(|d| d.id).expect("an alert says why nothing was filled");
    let ctx = app.ctx().clone();
    app.framework.dialogs.cancel_by_id(&ctx, alert);
    app.ui.tool_options.outline_fill_all_layers = true;
    drag_square(&mut app);
    let q = px(&app, 60, 65);
    assert!(q[3] > 0.99 && (q[1] - 0.5).abs() < 0.03, "All Layers averages the orange below: {q:?}");
}

/// A straight marquee drag from `a` to `b`.
fn drag_box(app: &mut PhotocraftApp, a: [f64; 2], b: [f64; 2]) {
    testing::press(app, a, Modifiers::NONE);
    for k in 1..=10 {
        let t = f64::from(k) / 10.0;
        testing::move_to(app, [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t], Modifiers::NONE);
    }
    testing::release(app, b, Modifiers::NONE);
}

#[test]
fn rectangle_shape_strokes_a_dragged_box_on_a_new_layer() {
    let mut app = app();
    let layers = app.session.active().unwrap().doc.walk().len();
    let below = app.session.active().unwrap().active_layer;
    let before = past(&app);
    let o = &mut app.ui.tool_options;
    o.outline_fill_shape = "rectangle".into();
    o.outline_fill_style = "stroke".into();
    o.outline_fill_stroke_width = 4.0;
    o.outline_fill_stroke_location = "inside".into();
    o.outline_fill_new_layer = true;
    drag_box(&mut app, [40.0, 30.0], [120.0, 100.0]);
    assert_eq!(past(&app), before + 1, "one history step");
    assert_eq!(app.session.active().unwrap().doc.walk().len(), layers + 1, "a new layer");
    assert_ne!(app.session.active().unwrap().active_layer, below, "the new layer is active");
    assert!(px(&app, 41, 65)[3] > 0.99, "the band inside the box's edge is painted: {:?}", px(&app, 41, 65));
    assert!(px(&app, 80, 65)[3] < 0.01, "the middle is not: {:?}", px(&app, 80, 65));
    assert!(px(&app, 38, 65)[3] < 0.01, "nor outside the box: {:?}", px(&app, 38, 65));
    assert!(app.session.active().unwrap().doc.selection.is_none(), "no selection is made");
}

#[test]
fn ellipse_shape_fills_the_ellipse_in_the_dragged_box() {
    let mut app = app();
    app.ui.tool_options.outline_fill_shape = "ellipse".into();
    drag_box(&mut app, [40.0, 30.0], [120.0, 100.0]);
    assert!(!white(&px(&app, 80, 65)), "the middle is filled");
    assert!(!white(&px(&app, 43, 65)), "near the left of the ellipse is filled");
    assert!(white(&px(&app, 42, 32)), "the box's corner is outside the ellipse");
}

#[test]
fn feather_softens_the_edge() {
    let mut app = app();
    app.ui.tool_options.outline_fill_feather = 4.0;
    drag_square(&mut app);
    assert!(!white(&px(&app, 80, 65)), "the middle is filled");
    let edge = px(&app, 40, 65);
    assert!(!white(&edge) && edge[1] > 0.05, "the edge is partly filled: {edge:?}");
}
