//! #29674: Puppet Warp on the Background needs a selection, and its session meshes and moves the selected pixels only.

use craft::behavior::kurbo::Point;
use craft::imaging::ui::warp::pin::{Pin, PinEdit, PinSolver as _};
use photocraft_doc::Document;
use serde_json::json;

use crate::tools::puppet_ui::{commit, session_apply};
use crate::{PhotocraftApp, Services};

const PUPPET: &str = "edit.puppetWarp";
const PERSPECTIVE: &str = "edit.perspectiveWarp";

/// A white Background with a red square, which is selected.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 100, "height": 80, "background": "white"})).unwrap();
    app.sync_views();
    app.run("select.rect", json!({"x": 10, "y": 20, "width": 30, "height": 30})).unwrap();
    app.run("edit.fill", json!({"contents": "color", "color": "#ff0000"})).unwrap();
    app
}

fn enabled(app: &PhotocraftApp, id: &str) -> bool {
    let rows = crate::menus::menu_rows(app);
    crate::menus::items::row(&rows, id).unwrap_or_else(|| panic!("{id} is in the menu")).enabled
}

/// The pixel at `x`, `y` of the only layer.
fn pixel(doc: &Document, x: i32, y: i32) -> [f32; 4] {
    doc.layers[0].surface().unwrap().rgba(x, y)
}

#[test]
fn the_background_takes_it_with_a_selection_except_in_indexed_color() {
    let mut app = app();
    assert!(enabled(&app, PUPPET) && !enabled(&app, PERSPECTIVE), "with a selection");
    app.run("image.mode.indexedColor", json!({"palette": "exact", "forced": "none", "dither": "none", "transparency": false})).unwrap();
    assert!(app.session.active().unwrap().doc.selection.is_some());
    assert!(!enabled(&app, PUPPET), "Indexed Color");
    app.run("edit.undo", json!({})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    assert!(!enabled(&app, PUPPET) && !enabled(&app, PERSPECTIVE), "without a selection");
}

#[test]
fn the_session_meshes_shows_and_moves_the_selected_pixels_only() {
    let mut app = app();
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, PUPPET, json!({})).unwrap();
    let session = app.distort.puppet.as_ref().expect("the session is open");
    let on_mesh = |x, y| session.solver.mesh().rest_of(Point::new(x, y));
    let rest = on_mesh(25.0, 35.0).expect("a selected pixel takes a pin");
    assert!(on_mesh(55.0, 35.0).is_none(), "an unselected pixel near it takes none");
    // The preview draws the mesh over what the commit leaves behind.
    assert!(pixel(&session.preview_doc, 44, 35)[3] > 0.0, "the unselected pixels stay in view");
    assert_eq!(pixel(&session.preview_doc, 25, 35)[3], 0.0, "the selected ones are on the mesh alone");

    session_apply(&mut app, PinEdit::replace(&[], vec![Pin::new(rest, Point::new(65.0, 35.0))], "Add Pin")).unwrap();
    let before = app.session.active().unwrap().doc.clone();
    commit(&mut app);
    let after = &app.session.active().unwrap().doc;
    assert_eq!(pixel(after, 65, 35), pixel(&before, 25, 35), "the square moved");
    assert_eq!(pixel(after, 25, 35)[3], 0.0);
    assert_eq!(pixel(after, 5, 5), pixel(&before, 5, 5), "the rest stayed");
}

#[test]
fn a_selection_changed_while_the_session_is_open_ends_it_and_commits_nothing() {
    let mut app = app();
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, PUPPET, json!({})).unwrap();
    let rest = app.distort.puppet.as_ref().unwrap().solver.mesh().rest_of(Point::new(25.0, 35.0)).unwrap();
    session_apply(&mut app, PinEdit::replace(&[], vec![Pin::new(rest, Point::new(65.0, 35.0))], "Add Pin")).unwrap();
    let before = app.session.active().unwrap().doc.clone();
    app.run("select.deselect", json!({})).unwrap();
    commit(&mut app);
    assert!(app.distort.puppet.is_none(), "the session ended");
    assert!(app.ui.status_error, "and said why");
    let after = &app.session.active().unwrap().doc;
    assert_eq!(pixel(after, 25, 35), pixel(&before, 25, 35), "nothing moved");
    assert_eq!(pixel(after, 5, 5), pixel(&before, 5, 5));
}

#[test]
fn an_unchanged_selection_keeps_the_session_open_across_frames() {
    let mut app = app();
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, PUPPET, json!({})).unwrap();
    ctx.run_ui(Default::default(), |ui| crate::tools::puppet_ui::options_bar(&mut app, ui)).textures_delta.clear();
    assert!(app.distort.puppet.is_some());
    app.run("select.deselect", json!({})).unwrap();
    ctx.run_ui(Default::default(), |ui| crate::tools::puppet_ui::options_bar(&mut app, ui)).textures_delta.clear();
    assert!(app.distort.puppet.is_none(), "a frame after the change ends it");
}

#[test]
fn a_smart_object_session_ends_when_the_selection_changes_as_well() {
    let mut app = app();
    app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    let ctx = app.ctx().clone();
    crate::tools::puppet_ui::begin(&mut app, &ctx, "layer.smartObjects.puppetWarp").unwrap();
    app.run("select.deselect", json!({})).unwrap();
    commit(&mut app);
    assert!(app.distort.puppet.is_none(), "the session ended");
    assert!(app.ui.status_error, "and said why");
}
