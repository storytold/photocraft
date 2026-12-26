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

/// Drags along the square, one move to each corner, and lets go at its start.
fn drag_square(app: &mut PhotocraftApp) {
    drag_square_in(app, 1);
}

/// `drag_square` with `moves` moves to each corner.
fn drag_square_in(app: &mut PhotocraftApp, moves: usize) {
    testing::press(app, SQUARE[0], Modifiers::NONE);
    for side in SQUARE.windows(2) {
        for k in 1..=moves {
            let t = k as f64 / moves as f64;
            testing::move_to(app, [side[0][0] + (side[1][0] - side[0][0]) * t, side[0][1] + (side[1][1] - side[0][1]) * t], Modifiers::NONE);
        }
    }
    testing::release(app, SQUARE[4], Modifiers::NONE);
}

#[test]
fn a_closed_drag_fills_the_inside_in_one_step_without_selecting() {
    let mut app = app();
    let before = past(&app);
    // A few pixels per move, as a slow hand gives them.
    drag_square_in(&mut app, 20);
    assert!(!white(&px(&app, 80, 65)), "the inside takes the foreground: {:?}", px(&app, 80, 65));
    assert!(white(&px(&app, 20, 20)), "outside stays white");
    assert!(white(&px(&app, 150, 120)), "outside stays white");
    assert_eq!(past(&app), before + 1);
    assert_eq!(last_step(&app).as_deref(), Some("Outline Fill"));
    assert!(app.session.active().unwrap().doc.selection.is_none(), "the outline fills; it does not select");
    assert!(!app.canvas_tools.outline_fill.outline_open());

    app.run("edit.undo", json!({})).unwrap();
    app.ui.tool_options.outline_fill_feather = 4.0;
    drag_square(&mut app);
    assert!(!white(&px(&app, 80, 65)), "the middle is filled");
    let edge = px(&app, 40, 65);
    assert!(!white(&edge) && edge[1] > 0.05, "Feather fills the edge partly: {edge:?}");
    app.ui.tool_options.outline_fill_feather = 0.0;

    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.fill", json!({"contents": "color", "color": "#0000ff"})).unwrap();
    app.ui.tool_options.outline_fill_clear = true;
    drag_square(&mut app);
    assert!(px(&app, 80, 65)[3] < 0.01, "Clear erases the inside: {:?}", px(&app, 80, 65));
    assert!(px(&app, 20, 20)[3] > 0.99, "outside keeps its paint");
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
fn an_alt_click_outline_fills_when_alt_is_let_go_or_on_enter() {
    let mut app = app();
    let before = past(&app);
    for enter in [false, true] {
        alt_clicks(&mut app, &SQUARE[..4]);
        assert!(app.canvas_tools.outline_fill.outline_open(), "straight segments keep the outline open");
        assert_eq!(past(&app), before, "nothing fills until the outline closes");
        if enter {
            testing::key(&mut app, Key::Enter, Modifiers::ALT);
        } else {
            testing::modifiers(&mut app, Modifiers::NONE);
        }
        assert!(!app.canvas_tools.outline_fill.outline_open(), "Enter {enter}");
        assert!(!white(&px(&app, 80, 65)), "Enter {enter}");
        assert!(white(&px(&app, 20, 20)), "Enter {enter}");
        testing::modifiers(&mut app, Modifiers::NONE);
        assert_eq!(past(&app), before + 1, "Enter {enter}: one fill, also once Alt is up");
        app.run("edit.undo", json!({})).unwrap();
    }
}

#[test]
fn escape_another_tool_or_another_shape_drops_an_open_outline() {
    let mut app = app();
    let before = past(&app);
    for case in ["Escape", "tool", "shape"] {
        app.ui.tool = Tool::OutlineFill;
        alt_clicks(&mut app, &SQUARE[..3]);
        assert!(app.canvas_tools.outline_fill.outline_open(), "{case}");
        match case {
            "Escape" => testing::key(&mut app, Key::Escape, Modifiers::ALT),
            "tool" => {
                app.ui.tool = Tool::Brush;
                testing::frame(&mut app);
            }
            _ => {
                app.ui.tool_options.outline_fill_shape = "rectangle".into();
                testing::frame(&mut app);
            }
        }
        assert!(!app.canvas_tools.outline_fill.outline_open(), "{case}");
        testing::modifiers(&mut app, Modifiers::NONE);
        assert!(white(&px(&app, 100, 50)), "{case}");
        assert_eq!(past(&app), before, "{case}: the dropped outline fills nothing");
    }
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
fn average_reads_the_layer_or_the_image_and_says_so_on_an_empty_layer() {
    let mut app = app();
    // The square's left half black on the white Background: the mean inside it is a middle grey.
    app.run("select.rect", json!({"x": 40, "y": 30, "width": 40, "height": 70, "antiAlias": false})).unwrap();
    app.run("edit.fill", json!({"contents": "color", "color": "#000000"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app.ui.tool_options.outline_fill_average = true;
    let grey = |p: &[f32]| p[3] > 0.99 && p[..3].iter().all(|v| (v - 0.5).abs() < 0.03);
    drag_square(&mut app);
    assert!(grey(&px(&app, 60, 65)), "Average fills with the mean inside: {:?}", px(&app, 60, 65));
    app.run("edit.undo", json!({})).unwrap();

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
    assert!(grey(&q), "All Layers averages the image below: {q:?}");
}

/// A straight marquee drag from `a` to `b`.
fn drag_box(app: &mut PhotocraftApp, a: [f64; 2], b: [f64; 2]) {
    testing::press(app, a, Modifiers::NONE);
    for k in 1..=2 {
        let t = f64::from(k) / 2.0;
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
