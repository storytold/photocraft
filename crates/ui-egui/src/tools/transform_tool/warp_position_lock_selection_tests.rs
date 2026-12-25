//! #28136: Edit > Transform > Warp opens on a position-locked pixel layer with a selection, and commits.

use serde_json::json;

use super::warp::set_warp;
use super::*;

#[test]
fn warp_of_a_selection_on_a_position_locked_layer_opens_and_commits() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 100, "height": 100, "background": "white"})).unwrap();
    app.sync_views();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("select.rect", json!({"x": 10, "y": 10, "width": 30, "height": 30})).unwrap();
    app.run("edit.fill", json!({"contents": "color", "color": "#ff0000"})).unwrap();
    app.run("layer.lockLayers", json!({"position": true})).unwrap();
    let before = app.session.active().unwrap().doc.clone();
    let steps = app.session.active().unwrap().history.past_len();
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, "edit.transform.warp", json!({})).unwrap();
    let bounds = app.ui.transform.as_ref().and_then(|t| t.session.warp()).expect("Warp mode").warp.bounds;
    set_warp(&mut app, Warp::preset(WarpStyle::Arc, 50.0, bounds));
    commit(&mut app);
    assert!(app.ui.transform.is_none(), "the box closed: {}", app.ui.status);
    let st = app.session.active().unwrap();
    assert_eq!(st.history.past_len(), steps + 1, "one History step");
    let layer = |doc: &Document| doc.layer(st.active_layer.unwrap()).unwrap().clone();
    assert!(layer(&st.doc) != layer(&before), "the pixels are warped");
    assert!(layer(&st.doc).locks.position, "the lock stays on");
}
