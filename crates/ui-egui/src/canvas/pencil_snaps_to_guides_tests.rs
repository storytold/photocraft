//! #33047: Pencil clicks and drags near a guide paint on the guide while View > Snap pulls to guides.

use egui::Modifiers;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing::{click, move_to, press, release};
use crate::state::Tool;

const NONE: Modifiers = Modifiers::NONE;

/// The painted columns of row `y`.
fn columns(app: &PhotocraftApp, y: i32) -> Vec<i32> {
    let st = app.session.active().unwrap();
    let layer = st.doc.layer(st.active_layer.unwrap()).unwrap();
    (0..200).filter(|x| layer.surface().is_some_and(|s| s.rgba(*x, y)[3] > 0.0)).collect()
}

const SHIFT: Modifiers = Modifiers::SHIFT;

/// Whether pixel (`x`, `y`) of the active layer is painted.
fn painted(app: &PhotocraftApp, x: i32, y: i32) -> bool {
    let st = app.session.active().unwrap();
    let layer = st.doc.layer(st.active_layer.unwrap()).unwrap();
    layer.surface().is_some_and(|s| s.rgba(x, y)[3] > 0.0)
}

/// A 200 x 150 document with a 1 px Pencil at 100 % and a vertical guide at x 100.
fn app_with_guide() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.background_jobs = false;
    app.run("file.new", json!({"width": 200, "height": 150, "background": "white"})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("view.newGuide", json!({"orientation": "vertical", "position": 100})).unwrap();
    app.ui.tool = Tool::Pencil;
    crate::paint_mouse::sync_tool_brush(&mut app);
    app.run("tools.setBrush", json!({"brush": {"size": 1.0, "smoothing": {"amount": 0.0}}})).unwrap();
    app.sync_views();
    app.ui.views[0].zoom = 1.0;
    app.ui.views[0].clear_pending();
    app
}

#[test]
fn a_shift_drag_follows_the_hand_not_the_guide() {
    let mut app = app_with_guide();
    // A diagonal drag from the guide in small steps passes through the guide's reach: it stays a diagonal.
    press(&mut app, [100.5, 40.5], NONE);
    for step in 1..=40 {
        let p = 100.5 + f64::from(step);
        move_to(&mut app, [p, p - 60.0], SHIFT);
    }
    release(&mut app, [140.5, 80.5], SHIFT);
    assert!(painted(&app, 120, 60) && painted(&app, 140, 80), "the line runs on the diagonal");
    assert!(!painted(&app, 100, 60), "it does not drop onto the guide");

    // A press pulled onto the guide and a drag that drifts a pixel sideways while going down: still vertical.
    press(&mut app, [93.5, 100.5], NONE);
    move_to(&mut app, [92.5, 102.5], SHIFT);
    move_to(&mut app, [92.5, 110.5], SHIFT);
    release(&mut app, [92.5, 130.5], SHIFT);
    assert!((100..=130).all(|y| columns(&app, y) == [100]), "the line goes down the guide, not along the row");
}

#[test]
fn a_shift_pressed_mid_stroke_measures_from_where_the_hand_is() {
    let mut app = app_with_guide();
    // Moves inside the guide's reach add no point, but the hand has moved: ⇧ then locks vertical.
    press(&mut app, [94.5, 40.5], NONE);
    move_to(&mut app, [99.5, 40.5], NONE);
    move_to(&mut app, [99.5, 44.5], SHIFT);
    move_to(&mut app, [99.5, 50.5], SHIFT);
    release(&mut app, [99.5, 60.5], SHIFT);
    assert!((40..=60).all(|y| columns(&app, y) == [100]), "the line goes down the guide, not along a diagonal");

    // The same when the unshifted move crossed the guide to the far side of its reach.
    press(&mut app, [93.5, 80.5], NONE);
    move_to(&mut app, [106.5, 80.5], NONE);
    move_to(&mut app, [106.5, 84.5], SHIFT);
    move_to(&mut app, [106.5, 90.5], SHIFT);
    release(&mut app, [106.5, 100.5], SHIFT);
    assert!((80..=100).all(|y| columns(&app, y) == [100]), "the stroke does not stay a dab on its row");
}

#[test]
fn a_click_beside_a_guide_on_the_far_edge_stays_on_the_canvas() {
    let mut app = app_with_guide();
    app.run("view.newGuide", json!({"orientation": "vertical", "position": 200})).unwrap();
    app.run("view.newGuide", json!({"orientation": "horizontal", "position": 150})).unwrap();
    click(&mut app, [195.5, 20.5], NONE);
    assert_eq!(columns(&app, 20), [199], "the last column takes the click, not the one beyond the canvas");
    click(&mut app, [20.5, 145.5], NONE);
    assert!(painted(&app, 20, 149), "the last row takes the click");
}

#[test]
fn pencil_points_near_a_guide_paint_on_it_only_with_snap_on() {
    let mut app = app_with_guide();

    click(&mut app, [94.5, 10.5], NONE);
    click(&mut app, [106.5, 20.5], NONE);
    assert_eq!((columns(&app, 10), columns(&app, 20)), (vec![100], vec![100]), "clicks on either side paint on the guide");
    click(&mut app, [80.5, 30.5], NONE);
    assert_eq!(columns(&app, 30), [80], "a click out of reach stays");

    press(&mut app, [94.5, 40.5], NONE);
    move_to(&mut app, [94.5, 50.5], NONE);
    move_to(&mut app, [100.0, 55.5], NONE);
    release(&mut app, [94.5, 60.5], NONE);
    assert!((40..=60).all(|y| columns(&app, y) == [100]), "a drag beside the guide paints one line on it");

    press(&mut app, [70.5, 80.5], NONE);
    for x in [90.5, 95.5, 104.5, 112.5] {
        move_to(&mut app, [x, 80.5], NONE);
    }
    release(&mut app, [130.5, 80.5], NONE);
    assert_eq!(columns(&app, 80), (70..=130).collect::<Vec<_>>(), "a stroke across the guide has no gap");

    app.set_snap(false);
    click(&mut app, [94.5, 100.5], NONE);
    assert_eq!(columns(&app, 100), [94], "Snap off pulls nothing");
}
