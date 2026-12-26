//! #34074: the Lasso selects only what lies on the canvas, as measured in the reference application. (The Polygonal
//! Lasso keeps the part past the canvas, #18117.)

use egui::Modifiers;
use photocraft_geom::Rect;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::state::Tool;

fn drag(app: &mut PhotocraftApp, points: &[[f64; 2]]) {
    testing::press(app, points[0], Modifiers::NONE);
    for &p in &points[1..] {
        testing::move_to(app, p, Modifiers::NONE);
    }
    testing::release(app, points[points.len() - 1], Modifiers::NONE);
}

fn selection(app: &PhotocraftApp) -> Option<Rect> {
    app.session.active().unwrap().doc.selection.as_ref().map(|s| s.content_bounds())
}

/// An 80 x 60 document with the Lasso active.
fn lasso_app() -> PhotocraftApp {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 80, "height": 60})).unwrap();
    app.sync_views();
    app.ui.extras.snap = false;
    app.ui.tool = Tool::Lasso;
    app
}

#[test]
fn a_lasso_past_the_canvas_edge_selects_only_canvas_pixels() {
    let mut app = lasso_app();
    // Over the bottom right corner, then moved inward: the part past the canvas does not come in.
    drag(&mut app, &[[60.0, 40.0], [100.0, 40.0], [100.0, 80.0], [60.0, 80.0]]);
    assert_eq!(selection(&app), Some(Rect::new(60, 40, 80, 60)));
    drag(&mut app, &[[70.0, 50.0], [50.0, 40.0], [40.0, 30.0]]);
    assert_eq!(selection(&app), Some(Rect::new(30, 20, 50, 40)));
}

#[test]
fn a_lasso_that_encloses_no_canvas_pixels_warns() {
    // Right of the canvas, past its top right corner, and left of it with a side on the edge.
    for outline in [[[81.0, 10.0], [85.0, 10.0], [85.0, 30.0]], [[70.0, -20.0], [100.0, -20.0], [100.0, 20.0]], [[-30.0, 10.0], [0.0, 10.0], [0.0, 40.0]]] {
        let mut app = lasso_app();
        let steps = app.session.active().unwrap().history.past_len();
        drag(&mut app, &outline);
        assert_eq!(selection(&app), None, "{outline:?}");
        let history = &app.session.active().unwrap().history;
        assert_eq!((history.past_len(), history.undo_label()), (steps + 1, Some("Lasso")), "{outline:?}");
        assert_eq!(crate::dialogs::alerts::alerts(&app).len(), 1, "{outline:?}");
    }
}

#[test]
fn a_subtracting_lasso_removes_the_part_past_the_canvas() {
    let mut app = lasso_app();
    app.run("select.lasso", json!({"points": [[60, 10], [100, 10], [100, 30], [60, 30]]})).unwrap();
    assert_eq!(selection(&app), Some(Rect::new(60, 10, 100, 30)));
    app.ui.set_selection_mode(2); // Subtract
    drag(&mut app, &[[80.0, 0.0], [110.0, 0.0], [110.0, 40.0], [80.0, 40.0]]);
    assert_eq!(selection(&app), Some(Rect::new(60, 10, 80, 30)));
}
