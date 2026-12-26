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
fn lasso_app() -> Box<PhotocraftApp> {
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
    assert!(crate::dialogs::alerts::alerts(&app).is_empty());
    drag(&mut app, &[[70.0, 50.0], [50.0, 40.0], [40.0, 30.0]]);
    assert_eq!(selection(&app), Some(Rect::new(30, 20, 50, 40)));
}

#[test]
fn a_lasso_that_encloses_no_canvas_pixels_deselects_and_warns() {
    // Right of the canvas, past its top right corner, and left of it with a side on the edge.
    let outlines = [[[81.0, 10.0], [85.0, 10.0], [85.0, 30.0]], [[70.0, -20.0], [100.0, -20.0], [100.0, 20.0]], [[-30.0, 10.0], [0.0, 10.0], [0.0, 40.0]]];
    for (outline, selected) in outlines.into_iter().flat_map(|outline| [(outline, false), (outline, true)]) {
        let mut app = lasso_app();
        if selected {
            app.run("select.rect", json!({"x": 20, "y": 20, "width": 10, "height": 10})).unwrap();
        }
        let steps = app.session.active().unwrap().history.past_len();
        drag(&mut app, &outline);
        assert_eq!(selection(&app), None, "{outline:?} {selected}");
        let history = &app.session.active().unwrap().history;
        assert_eq!((history.past_len(), history.undo_label()), (steps + 1, Some("Lasso")), "{outline:?} {selected}");
        assert_eq!(crate::dialogs::alerts::alerts(&app).len(), 1, "{outline:?} {selected}");
    }
}

/// The Lasso adds nothing past the canvas, but keeps or removes what is already selected there.
#[test]
fn a_lasso_changes_a_selection_that_reaches_past_the_canvas() {
    let modes = [
        ("add", 1, [70.0, 5.0], Rect::new(60, 5, 100, 40)),
        ("subtract", 2, [80.0, 0.0], Rect::new(60, 10, 80, 30)),
        ("intersect", 3, [50.0, 0.0], Rect::new(60, 10, 100, 30)),
    ];
    for (name, mode, [x, y], expected) in modes {
        let mut app = lasso_app();
        app.run("select.lasso", json!({"points": [[60, 10], [100, 10], [100, 30], [60, 30]]})).unwrap();
        assert_eq!(selection(&app), Some(Rect::new(60, 10, 100, 30)));
        app.ui.set_selection_mode(mode);
        drag(&mut app, &[[x, y], [110.0, y], [110.0, 40.0], [x, 40.0]]);
        assert_eq!(selection(&app), Some(expected), "{name}");
    }
}
