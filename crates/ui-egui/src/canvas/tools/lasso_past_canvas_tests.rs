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

#[test]
fn a_lasso_past_the_canvas_edge_selects_only_canvas_pixels() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 80, "height": 60})).unwrap();
    app.sync_views();
    app.ui.extras.snap = false;
    app.ui.tool = Tool::Lasso;

    // Over the bottom right corner, then moved inward: the part past the canvas does not come in.
    drag(&mut app, &[[60.0, 40.0], [100.0, 40.0], [100.0, 80.0], [60.0, 80.0]]);
    assert_eq!(selection(&app), Some(Rect::new(60, 40, 80, 60)));
    drag(&mut app, &[[70.0, 50.0], [50.0, 40.0], [40.0, 30.0]]);
    assert_eq!(selection(&app), Some(Rect::new(30, 20, 50, 40)));

    // Beside the canvas, past its top right corner: one step, no selection, and a warning.
    let steps = app.session.active().unwrap().history.past_len();
    drag(&mut app, &[[70.0, -20.0], [100.0, -20.0], [100.0, 20.0]]);
    assert_eq!(selection(&app), None);
    let history = &app.session.active().unwrap().history;
    assert_eq!((history.past_len(), history.undo_label()), (steps + 1, Some("Lasso")));
    assert_eq!(crate::dialogs::alerts::alerts(&app).len(), 1);
}
