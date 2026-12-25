//! #12751: a Shift-click with the Curvature Pen keeps the new anchor at 0, 45 or 90 degrees from the previous one.

use egui::Modifiers;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::state::Tool;

#[test]
fn a_shift_click_puts_the_anchor_on_a_45_degree_ray_from_the_last_one() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", json!({"width": 800, "height": 600, "background": "white"})).unwrap();
    app.sync_views();
    app.ui.tool = Tool::CurvaturePen;
    app.ui.tool_options.vector_mode = craft::draw::ui::VectorMode::Path;

    testing::click(&mut app, [100.0, 300.0], Modifiers::NONE);
    testing::click(&mut app, [300.0, 340.0], Modifiers::SHIFT);
    testing::click(&mut app, [400.0, 440.0], Modifiers::SHIFT);
    testing::click(&mut app, [500.0, 350.0], Modifiers::NONE);
    testing::key(&mut app, egui::Key::Escape, Modifiers::NONE);

    let path = app.session.active().unwrap().doc.work_path.clone().expect("the finished path is the Work Path");
    let anchors: Vec<_> = path.subpaths[0].knots.iter().map(|k| [k.anchor.x, k.anchor.y]).collect();
    // Where the reference application puts them: on the axis, on the diagonal at the shorter offset, and without
    // Shift where clicked.
    let expected = [[100.0, 300.0], [300.0, 300.0], [400.0, 400.0], [500.0, 350.0]];
    assert_eq!(anchors.len(), expected.len(), "one anchor for each click: {anchors:?}");
    for (at, want) in anchors.iter().zip(expected) {
        assert!((at[0] - want[0]).abs() < 1e-3 && (at[1] - want[1]).abs() < 1e-3, "{anchors:?}, not {expected:?}");
    }
}
