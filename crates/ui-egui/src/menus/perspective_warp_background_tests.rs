//! Perspective Warp on the Background: enabled with and without a selection, and a commit
//! turns the Background into "Layer 0" as one history step.

use photocraft_doc::Document;
use serde_json::json;

use crate::{PhotocraftApp, Services};

const PERSPECTIVE: &str = "edit.perspectiveWarp";

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 1000, "height": 700, "depth": 32, "background": "white"})).unwrap();
    app.sync_views();
    app
}

fn enabled(app: &PhotocraftApp) -> bool {
    let rows = crate::menus::menu_rows(app);
    crate::menus::items::row(&rows, PERSPECTIVE).unwrap_or_else(|| panic!("{PERSPECTIVE} is in the menu")).enabled
}

fn past(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

fn is_background(app: &PhotocraftApp) -> bool {
    app.session.active().unwrap().doc.background().is_some()
}

fn launch(app: &mut PhotocraftApp) {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, PERSPECTIVE, json!({})).unwrap();
    assert!(app.distort.perspective.is_some(), "the session opened");
}

fn planes(moved: bool) -> serde_json::Value {
    let src = json!([[200.0, 150.0], [600.0, 150.0], [600.0, 450.0], [200.0, 450.0]]);
    let dst = if moved { json!([[154.5, 104.5], [600.0, 150.0], [600.0, 450.0], [200.0, 450.0]]) } else { src.clone() };
    json!([{"src": src, "dst": dst}])
}

fn set_planes(app: &mut PhotocraftApp, moved: bool) {
    crate::tools::perspective_ui::control(app, &json!({"planes": planes(moved)})).unwrap();
    crate::tools::perspective_ui::control(app, &json!({"mode": "warp"})).unwrap();
}

fn bounds(app: &PhotocraftApp) -> (i32, i32, i32, i32) {
    let doc = &app.session.active().unwrap().doc;
    let b = doc.layers[0].surface().unwrap().content_bounds();
    (b.x0, b.y0, b.x1, b.y1)
}

fn near(got: i32, want: i32) -> bool {
    (got - want).abs() <= 2
}

#[test]
fn enabled_with_and_without_a_selection_but_not_in_indexed_color() {
    let mut app = app();
    assert!(enabled(&app), "without a selection");
    app.run("select.rect", json!({"x": 10, "y": 10, "width": 20, "height": 20})).unwrap();
    assert!(enabled(&app), "with a selection");
    app.run("image.mode.indexedColor", json!({"palette": "exact", "forced": "none", "dither": "none", "transparency": false})).unwrap();
    assert!(!enabled(&app), "Indexed Color");
}

#[test]
fn commit_turns_the_background_into_layer_zero_within_the_measured_bounds() {
    let mut app = app();
    launch(&mut app);
    set_planes(&mut app, true);
    let before = past(&app);
    crate::tools::perspective_ui::commit(&mut app);
    assert!(app.distort.perspective.is_none());
    let st = app.session.active().unwrap();
    assert_eq!((st.history.past_len(), st.history.undo_label()), (before + 1, Some("Perspective Warp")));
    assert!(!is_background(&app), "no longer the Background");
    assert_eq!(st.doc.layers.len(), 1);
    assert_eq!(st.doc.layers[0].name, "Layer 0");
    let (x0, y0, x1, y1) = bounds(&app);
    assert!(near(x0, -170) && near(y0, -147) && near(x1, 957) && near(y1, 704), "bounds {x0},{y0} to {x1},{y1}");
    let doc: &Document = &app.session.active().unwrap().doc;
    let surf = doc.layers[0].surface().unwrap();
    assert!((0..1000).any(|x| (0..700).any(|y| surf.rgba(x, y)[3] == 0.0)), "uncovered canvas is transparent");
    app.run("edit.undo", json!({})).unwrap();
    assert!(is_background(&app), "one undo brings the Background back");
}

#[test]
fn cancel_and_an_unchanged_commit_add_no_history() {
    let mut app = app();
    launch(&mut app);
    set_planes(&mut app, true);
    let before = past(&app);
    crate::tools::perspective_ui::control(&mut app, &json!({"cancel": true})).unwrap();
    assert!(app.distort.perspective.is_none());
    assert_eq!(past(&app), before);
    assert!(is_background(&app));

    launch(&mut app);
    set_planes(&mut app, false);
    crate::tools::perspective_ui::commit(&mut app);
    assert_eq!(past(&app), before);
    assert!(is_background(&app));
}

#[test]
fn a_selection_launches_the_session_and_cancel_leaves_the_background() {
    let mut app = app();
    app.run("select.rect", json!({"x": 10, "y": 10, "width": 20, "height": 20})).unwrap();
    launch(&mut app);
    let before = past(&app);
    crate::tools::perspective_ui::control(&mut app, &json!({"cancel": true})).unwrap();
    assert_eq!(past(&app), before);
    assert!(is_background(&app));
}

#[test]
fn unmeasured_grayscale_stays_greyed_with_and_without_a_selection() {
    let mut app = app();
    assert!(enabled(&app), "RGB without a selection");
    app.run("image.mode.grayscale", json!({})).unwrap();
    assert_eq!(app.session.active().unwrap().doc.mode, photocraft_color::ColorMode::Grayscale);
    assert!(!enabled(&app), "Grayscale without a selection");
    app.run("select.rect", json!({"x": 10, "y": 10, "width": 20, "height": 20})).unwrap();
    assert!(app.session.active().unwrap().doc.selection.is_some());
    assert!(!enabled(&app), "Grayscale with a selection");
}
