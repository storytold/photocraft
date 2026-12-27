//! #13214: with Constrain Path Dragging on, a Direct Selection drag commits the measured constrained curve.

use egui::Modifiers;
use serde_json::json;

use super::convert_point_history_tests::{added, drag};
use crate::PhotocraftApp;
use crate::state::Tool;

#[test]
fn a_segment_drag_keeps_the_handle_directions_only_with_the_option_on() {
    // The handles measured in the reference application, with the option on and off.
    for (on, out, into, within) in [(true, [527.5, 322.5], [620.9, 529.1], 1.0), (false, [500.1, 282.3], [600.1, 483.8], 2.0)] {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 800, "height": 600})).unwrap();
        app.sync_views();
        app.ui.tool = Tool::DirectSelection;
        app.ui.tool_options.path_constrain_dragging = on;
        let path = json!({"subpaths": [{"closed": false, "knots": [
            {"anchor": [400, 450], "in": [400, 450], "out": [500, 350], "smooth": true},
            {"anchor": [700, 450], "in": [600, 550], "out": [700, 450], "smooth": true},
        ]}]});
        app.run("path.set", json!({"name": "work", "path": path})).unwrap();
        assert_eq!(added(&mut app, |a| drag(a, [550.0, 450.0], [550.0, 400.0], Modifiers::NONE)), ["Drag Segment"]);
        let work = app.session.active().unwrap().doc.work_path.clone().unwrap();
        let knots = &work.subpaths[0].knots;
        for (p, expected) in [(knots[0].out_ctrl, out), (knots[1].in_ctrl, into)] {
            assert!((p.x - expected[0]).abs() < within && (p.y - expected[1]).abs() < within, "option {on}: {p:?} is not {expected:?}");
        }
    }
}
