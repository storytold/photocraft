//! #11806: a double-click inside a pending Perspective Crop quad commits it, in one "Perspective Crop" history
//! state; a double-click on a corner or edge midpoint handle (#11801) or outside does nothing, and a single click leaves the quad as it was.

use craft::behavior::kurbo::Point;
use egui::Modifiers;
use serde_json::json;

use super::*;
use crate::canvas::testing::{click, double_click, shown};

const QUAD: [[f64; 2]; 4] = [[100.0, 50.0], [300.0, 50.0], [300.0, 250.0], [100.0, 250.0]];
/// The same box flipped on one axis (wound the other way): it still applies, mirrored.
const MIRRORED: [[f64; 2]; 4] = [[300.0, 50.0], [100.0, 50.0], [100.0, 250.0], [300.0, 250.0]];

fn app_with(quad: [[f64; 2]; 4]) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.sync_views();
    app.ui.tool = Tool::PerspectiveCrop;
    app.ui.extras.snap = false;
    shown(&mut app);
    app.canvas_tools.perspective.tool.set(Some(quad.map(|[x, y]| Point::new(x, y))));
    shown(&mut app);
    app
}

fn steps(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

#[test]
fn a_double_click_inside_the_quad_commits_it() {
    let mut app = app_with(QUAD);
    let before = steps(&app);
    double_click(&mut app, [200.0, 150.0], Modifiers::NONE);
    assert!(!pending(&app), "committed");
    assert_eq!(steps(&app), before + 1);
    let st = app.session.active().unwrap();
    assert_eq!(st.history.undo_label(), Some("Perspective Crop"));
    assert!(st.doc.size.width < 400 && st.doc.size.height < 300, "cropped to the quad");
}

#[test]
fn a_double_click_inside_a_mirrored_quad_commits_it_too() {
    let mut app = app_with(MIRRORED);
    let before = steps(&app);
    double_click(&mut app, [200.0, 150.0], Modifiers::NONE);
    assert!(!pending(&app), "committed");
    assert_eq!(steps(&app), before + 1);
}

#[test]
fn a_double_click_outside_the_quad_does_nothing() {
    let mut app = app_with(QUAD);
    let before = steps(&app);
    double_click(&mut app, [20.0, 20.0], Modifiers::NONE);
    assert!(pending(&app), "still pending");
    assert_eq!(steps(&app), before);
}

#[test]
fn a_double_click_on_a_corner_handle_does_nothing() {
    let mut app = app_with(QUAD);
    let before = steps(&app);
    double_click(&mut app, QUAD[0], Modifiers::NONE);
    assert!(pending(&app), "still pending");
    assert_eq!(steps(&app), before);
}

#[test]
fn a_double_click_on_an_edge_midpoint_handle_does_nothing() {
    let mut app = app_with(QUAD);
    let before = steps(&app);
    double_click(&mut app, [200.0, 250.0], Modifiers::NONE);
    assert!(pending(&app), "still pending");
    assert_eq!(steps(&app), before);
}

#[test]
fn a_single_click_inside_the_quad_keeps_it_pending_and_unmoved() {
    let mut app = app_with(QUAD);
    let before = steps(&app);
    click(&mut app, [200.0, 150.0], Modifiers::NONE);
    assert!(pending(&app));
    assert_eq!(quad(&app), Some(QUAD));
    assert_eq!(steps(&app), before);
}
