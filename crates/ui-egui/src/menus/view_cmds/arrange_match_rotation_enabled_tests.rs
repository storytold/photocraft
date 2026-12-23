//! #19791: Window › Arrange › Match Rotation is enabled as soon as one document is open, like the other Match entries.
//! With one document it changes nothing: the view keeps its angle, zoom and centre, and no history step is added. The
//! menu state is read as `ui.menu.list` reports it and the entry runs through the menu, as a click does.

use serde_json::json;

use super::*;

const MATCH_ROTATION: &str = "window.arrange.matchRotation";

/// A document area with `n` tabbed documents.
fn documents(n: usize) -> (Box<PhotocraftApp>, egui::Context) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    for i in 0..n {
        app.run("file.new", json!({ "width": 64, "height": 48, "name": format!("W{}", i + 1) })).unwrap();
    }
    app.sync_views();
    let ctx = app.ctx().clone();
    (app, ctx)
}

/// Whether `ui.menu.list` reports Match Rotation enabled.
fn match_rotation_enabled(app: &mut PhotocraftApp, ctx: &egui::Context) -> bool {
    let (req, _rx) = crate::control::ControlRequest::new("ui.menu.list", json!({}));
    let crate::control::Reply::Done(listed) = crate::control::handle(app, ctx, &req) else {
        panic!("ui.menu.list: expected an immediate reply");
    };
    let rows = listed["result"].as_array().expect("ui.menu.list returns an array");
    let row = rows.iter().find(|row| row["id"] == MATCH_ROTATION).expect("the menu has a Match Rotation row");
    row["enabled"].as_bool().unwrap_or(false)
}

#[test]
fn no_document_greys_match_rotation() {
    let (mut app, ctx) = documents(0);
    assert!(!match_rotation_enabled(&mut app, &ctx), "no document open");
}

#[test]
fn one_tabbed_document_enables_match_rotation_and_choosing_it_changes_nothing() {
    let (mut app, ctx) = documents(1);
    crate::menus::invoke(&mut app, &ctx, "view.rotateView", json!({"angle": 45.0})).unwrap();
    app.sync_views();
    assert!(match_rotation_enabled(&mut app, &ctx), "one tabbed document");

    let before = app.ui.views[0].clone();
    assert_ne!(before.rotation, 0.0, "the view is turned before Match Rotation");
    let steps = app.session.active().unwrap().history.past_len();
    crate::menus::invoke(&mut app, &ctx, MATCH_ROTATION, json!({})).unwrap();
    let after = &app.ui.views[0];
    assert_eq!(after.rotation, before.rotation, "the angle stays");
    assert_eq!(after.zoom, before.zoom, "the zoom stays");
    assert_eq!(after.center, before.center, "the centre stays");
    assert_eq!(app.session.active().unwrap().history.past_len(), steps, "no history step");
}

#[test]
fn two_and_three_documents_enable_match_rotation_as_before() {
    for n in [2, 3] {
        let (mut app, ctx) = documents(n);
        assert!(match_rotation_enabled(&mut app, &ctx), "{n} tabbed documents");
    }
}
