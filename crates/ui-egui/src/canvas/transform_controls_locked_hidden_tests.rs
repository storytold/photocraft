//! #25466: Move › Show Transform Controls draws no box on a lone hidden layer, nor on one with
//! Lock Position or Lock All, as measured in the reference application. Lock Image Pixels and
//! Lock Transparent Pixels keep the box, and a press on it still starts Free Transform.

use super::*;
use serde_json::json;

/// The measured document: 1000x700 px RGB/8 with a white Background and a red layer A at
/// 200,200-400,350, selected alone, with the Move tool's transform controls on.
fn app_with_red_layer() -> (Box<PhotocraftApp>, photocraft_doc::LayerId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", json!({"width": 1000, "height": 700})).unwrap();
    app.session.execute("layer.new.layer", json!({})).unwrap();
    app.session.execute("select.rect", json!({"x": 200, "y": 200, "width": 200, "height": 150})).unwrap();
    app.session.execute("edit.fill", json!({"color": "#ff0000"})).unwrap();
    app.session.execute("select.deselect", json!({})).unwrap();
    let a = app.session.active().unwrap().active_layer.unwrap();
    app.sync_views();
    app.ui.tool = Tool::Move;
    app.ui.tool_options.move_show_transform = true;
    (app, a)
}

fn framed_corners(app: &PhotocraftApp) -> Option<[i32; 4]> {
    frame(app).map(|r| [r.x0, r.y0, r.x1, r.y1].map(|v| v.round() as i32))
}

const A: [i32; 4] = [200, 200, 400, 350];

#[test]
fn a_visible_unlocked_layer_keeps_its_box() {
    let (app, _) = app_with_red_layer();
    assert_eq!(framed_corners(&app), Some(A));
}

#[test]
fn a_hidden_layer_shows_no_box_until_it_is_shown_again() {
    let (mut app, a) = app_with_red_layer();
    app.session.execute("layer.hideLayers", json!({"layer": a.0})).unwrap();
    assert!(frame_layers(&app).is_empty(), "no layer framed while hidden");
    assert_eq!(framed_corners(&app), None, "no box on the hidden layer");
    let ctx = app.ctx().clone();
    assert_eq!(begin_controls(&mut app, &ctx), ControlsPress::Missed, "no handle to press");
    assert!(app.ui.transform.is_none());
    app.session.execute("layer.showLayers", json!({"layer": a.0})).unwrap();
    assert_eq!(framed_corners(&app), Some(A), "showing it brings the box back");
}

#[test]
fn lock_position_and_lock_all_show_no_box_until_unlocked() {
    for lock in ["position", "all"] {
        let (mut app, _) = app_with_red_layer();
        app.session.execute("layer.lockLayers", json!({lock: true})).unwrap();
        assert_eq!(framed_corners(&app), None, "no box with Lock {lock}");
        let ctx = app.ctx().clone();
        assert_eq!(begin_controls(&mut app, &ctx), ControlsPress::Missed, "Lock {lock}: no handle to press");
        assert!(app.framework.dialogs.open_dialogs().is_empty(), "Lock {lock}: no locked-layer alert");
        app.session.execute("layer.lockLayers", json!({lock: false})).unwrap();
        assert_eq!(framed_corners(&app), Some(A), "unlocking {lock} brings the box back");
    }
}

#[test]
fn pixel_and_transparency_locks_keep_the_box_and_its_handles() {
    for lock in ["pixels", "transparency"] {
        let (mut app, a) = app_with_red_layer();
        app.session.execute("layer.lockLayers", json!({lock: true})).unwrap();
        assert_eq!(framed_corners(&app), Some(A), "the box stays with Lock {lock}");
        let ctx = app.ctx().clone();
        assert_eq!(begin_controls(&mut app, &ctx), ControlsPress::Started, "Lock {lock}: {}", app.ui.status);
        let t = app.ui.transform.as_ref().expect("a handle press starts Free Transform");
        assert_eq!((t.layer, t.layers.is_empty()), (a.0, true), "it moves layer A alone");
    }
}

#[test]
fn the_background_alone_still_shows_no_box() {
    let (mut app, _) = app_with_red_layer();
    let bg = app.session.active().unwrap().doc.layers[0].id;
    app.session.execute("layer.select", json!({"layer": bg.0})).unwrap();
    assert_eq!(framed_corners(&app), None);
}
