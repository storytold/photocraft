//! #28115: Warp is refused on a hidden layer, but a Warp box opened while the layer was shown still
//! commits once the layer is hidden.

use craft::behavior::kurbo::Vec2;
use serde_json::json;

use super::super::warp::{nudge_warp, set_warp};
use super::super::*;

#[test]
fn a_warp_box_opened_before_the_layer_was_hidden_still_commits() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
    app.sync_views();
    app.run("layer.new.layer", json!({})).unwrap();
    app.session
        .edit("paint", |doc, a| {
            doc.layer_mut(a.unwrap()).unwrap().surface_mut().unwrap().fill_rect(photocraft_geom::Rect::new(8, 8, 32, 32), &[1.0, 0.0, 0.0, 1.0]);
            Ok(())
        })
        .unwrap();
    let ctx = egui::Context::default();
    begin_warp(&mut app, &ctx).unwrap();
    let bounds = app.ui.transform.as_ref().and_then(|t| t.session.warp()).expect("Warp mode").warp.bounds;
    set_warp(&mut app, Warp::preset(WarpStyle::Arc, 50.0, bounds));
    app.run("layer.hideLayers", json!({})).unwrap();
    let steps = app.session.active().unwrap().history.past_len();
    commit(&mut app);
    assert!(app.ui.transform.is_none(), "the box closed: {}", app.ui.status);
    assert_eq!(app.session.active().unwrap().history.past_len(), steps + 1, "one History step");
}

/// The arrow keys' move of a type layer goes with the open box too, which a direct `move` on a hidden layer does not.
#[test]
fn a_moved_type_warp_still_commits_after_its_layer_was_hidden() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 100})).unwrap();
    app.sync_views();
    app.run("type.create", json!({"x": 10, "y": 60, "text": "Hi"})).unwrap();
    let placed = |app: &PhotocraftApp| {
        let st = app.session.active().unwrap();
        let photocraft_doc::LayerContent::Text(t) = &st.doc.layer(st.active_layer.unwrap()).unwrap().content else { panic!("type") };
        (t.transform.m[4], t.transform.m[5])
    };
    let before = placed(&app);
    let ctx = app.ctx().clone();
    begin_warp(&mut app, &ctx).unwrap();
    nudge_warp(&mut app, Vec2::new(3.0, 0.0), 0.0);
    app.run("layer.hideLayers", json!({})).unwrap();
    let steps = app.session.active().unwrap().history.past_len();
    commit(&mut app);
    assert!(app.ui.transform.is_none(), "the box closed: {}", app.ui.status);
    assert_eq!(app.session.active().unwrap().history.past_len(), steps + 1, "one History step");
    assert_eq!(placed(&app), (before.0 + 3.0, before.1));
}
