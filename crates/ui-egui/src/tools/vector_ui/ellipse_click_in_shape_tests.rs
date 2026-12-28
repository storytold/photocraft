//! #13231: with the Ellipse tool, a click inside the active live ellipse does nothing; elsewhere it
//! opens Create Ellipse. Ellipse 1 is 400,300 to 600,400 in an 800 x 600 document.

use super::rectangle_click_in_shape_tests::{app, gesture, shape, state};
use crate::PhotocraftApp;
use crate::state::Tool;
use craft::draw::ui::VectorMode;
use craft::draw::ui::shape_drag::{CreateShapeDialog, ShapeKind};

fn ellipse_app() -> Box<PhotocraftApp> {
    let mut app = app();
    app.ui.tool = Tool::EllipseShape;
    shape(&mut app, "ellipse", 0.0);
    app
}

fn assert_create_ellipse(app: &PhotocraftApp) {
    let dialog = app.framework.dialogs.get::<CreateShapeDialog>().expect("one Create Ellipse dialog");
    assert_eq!(dialog.options().kind, ShapeKind::Ellipse);
}

#[test]
fn inside_the_active_live_ellipse_is_a_no_op() {
    let mut app = ellipse_app();
    let before = state(&app);
    // The centre, a click with two pixels of travel, and a point just inside the right end.
    for (at, end) in [([500.0, 350.0], [500.0, 350.0]), ([500.0, 350.0], [502.0, 350.0]), ([598.0, 350.0], [598.0, 350.0])] {
        gesture(&mut app, at, end);
        assert!(app.framework.dialogs.is_empty(), "{at:?}");
        assert_eq!(state(&app), before, "{at:?}");
    }
    // A click in Path mode makes no dialog and no path either; one in Pixels mode opens the dialog.
    app.ui.tool_options.shape_mode = VectorMode::Path;
    gesture(&mut app, [500.0, 350.0], [500.0, 350.0]);
    assert!(app.framework.dialogs.is_empty());
    assert!(app.session.active().unwrap().doc.work_path.is_none());
    app.ui.tool_options.shape_mode = VectorMode::Pixels;
    gesture(&mut app, [500.0, 350.0], [500.0, 350.0]);
    assert_create_ellipse(&app);
    assert_eq!(state(&app), before);
}

#[test]
fn outside_the_ellipse_opens_create_ellipse() {
    // In the bounding box outside the ellipse, clear of the corner handle.
    let point = [420.0, 315.0];
    let mut app = ellipse_app();
    let before = state(&app);
    gesture(&mut app, point, point);
    assert_create_ellipse(&app);
    assert_eq!(state(&app), before, "{point:?}");
}

#[test]
fn another_shape_leaves_the_dialog_available() {
    let mut app = ellipse_app();
    shape(&mut app, "rect", 0.0);
    let before = state(&app);
    gesture(&mut app, [500.0, 350.0], [500.0, 350.0]);
    assert_create_ellipse(&app);
    assert_eq!(state(&app), before);
}

#[test]
fn a_drag_inside_still_draws_an_ellipse() {
    let mut app = ellipse_app();
    let (layers, history) = state(&app);
    gesture(&mut app, [500.0, 350.0], [540.0, 380.0]);
    assert!(app.framework.dialogs.is_empty());
    assert_eq!(state(&app), (layers + 1, history + 1));
}

#[test]
fn a_bounding_box_handle_drag_still_scales_the_ellipse() {
    let mut app = ellipse_app();
    let (layers, history) = state(&app);
    gesture(&mut app, [600.0, 400.0], [650.0, 450.0]);
    assert!(app.framework.dialogs.is_empty());
    assert_eq!(state(&app), (layers, history + 1));
    assert_eq!(app.session.active().unwrap().history.entries().last().map(String::as_str), Some("Transform Path"));
}
