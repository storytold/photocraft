//! #12700: ⌥ with the Curvature Pen on an anchor of a finished path makes it a corner, clicked or dragged, in one step.

use egui::Modifiers;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::state::Tool;

/// The Work Path's anchor 2 as place and smoothness, and the History steps.
fn seen(app: &PhotocraftApp) -> ([f64; 2], bool, Vec<String>) {
    let st = app.session.active().unwrap();
    let k = st.doc.work_path.as_ref().unwrap().subpaths[0].knots[2];
    ([k.anchor.x.round(), k.anchor.y.round()], k.smooth, st.history.entries())
}

#[test]
fn alt_on_an_anchor_of_a_finished_path_makes_it_a_corner() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", json!({"width": 800, "height": 600, "background": "white"})).unwrap();
    app.sync_views();
    app.ui.tool = Tool::CurvaturePen;
    app.ui.tool_options.vector_mode = craft::draw::ui::VectorMode::Path;
    for at in [[200.0, 200.0], [400.0, 200.0], [400.0, 400.0], [200.0, 400.0], [200.0, 200.0]] {
        testing::click(&mut app, at, Modifiers::NONE);
    }
    let (at, smooth, before) = seen(&app);
    assert!(smooth && app.ui.pen.is_none(), "the path is closed and finished");

    testing::click(&mut app, at, Modifiers::ALT);
    let (_, smooth, steps) = seen(&app);
    assert!(!smooth, "the click made the anchor a corner");
    assert_eq!(steps[before.len()..], ["Toggle Corner Point"]);

    testing::click(&mut app, at, Modifiers::ALT);
    let (_, smooth, steps) = seen(&app);
    assert!(smooth, "the second click made the anchor smooth again");
    assert_eq!(steps[before.len()..], ["Toggle Corner Point", "Toggle Corner Point"]);

    assert!(app.session.undo() && app.session.undo());
    let to = [460.0, 440.0];
    testing::press(&mut app, at, Modifiers::ALT);
    testing::move_to(&mut app, [430.0, 420.0], Modifiers::ALT);
    testing::move_to(&mut app, to, Modifiers::ALT);
    testing::release(&mut app, to, Modifiers::ALT);
    let (moved, smooth, steps) = seen(&app);
    assert_eq!((moved, smooth), (to, false), "the drag moved the anchor and made it a corner");
    assert_eq!(steps[before.len()..], ["Toggle Corner Point"]);

    // A drag that passes the click slop and comes back to the press point changes nothing and records no step.
    assert!(app.session.undo());
    let (_, smooth_before, steps_before) = seen(&app);
    assert!(smooth_before, "the undo made the anchor smooth again");
    testing::press(&mut app, at, Modifiers::ALT);
    testing::move_to(&mut app, [430.0, 420.0], Modifiers::ALT);
    testing::move_to(&mut app, at, Modifiers::ALT);
    testing::release(&mut app, at, Modifiers::ALT);
    let (back, smooth, steps) = seen(&app);
    assert_eq!((back, smooth, steps), (at, true, steps_before), "the drag given back left the anchor smooth and added no step");
}
