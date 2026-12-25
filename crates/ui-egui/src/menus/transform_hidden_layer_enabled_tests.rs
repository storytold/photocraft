//! A hidden active smart object or pixel layer greys Free Transform, the Transform submenu, Puppet
//! Warp and Perspective Warp, and invoking them anyway opens nothing (#25398, #28115). A shown
//! layer keeps them.

use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::control::{ControlRequest, Reply};

const IDS: [&str; 8] = [
    "edit.freeTransform",
    "edit.transform.scale",
    "edit.transform.skew",
    "edit.transform.distort",
    "edit.transform.perspective",
    "edit.transform.rotate180",
    "edit.puppetWarp",
    "edit.perspectiveWarp",
];

fn app_with_pixel_layer() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 100, "height": 100, "background": "white"})).unwrap();
    app.sync_views();
    app.run("layer.new.layer", json!({"name": "A"})).unwrap();
    app.run("select.rect", json!({"x": 10, "y": 10, "width": 30, "height": 30})).unwrap();
    app.run("edit.fill", json!({"contents": "color", "color": "#ff0000"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app
}

fn app_with_smart_object() -> Box<PhotocraftApp> {
    let mut app = app_with_pixel_layer();
    app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    app
}

fn in_menu(app: &PhotocraftApp, id: &str) -> bool {
    let rows = crate::menus::menu_rows(app);
    crate::menus::items::row(&rows, id).unwrap_or_else(|| panic!("{id} is in the menu")).enabled
}

fn control(app: &mut PhotocraftApp, method: &str, params: Value) -> Result<Value, String> {
    let ctx = app.ctx().clone();
    let (request, _reply) = ControlRequest::new(method, params);
    match crate::control::handle(app, &ctx, &request) {
        Reply::Done(reply) if reply["ok"] == true => Ok(reply),
        Reply::Done(reply) => Err(reply["error"].as_str().unwrap_or_default().to_owned()),
        _ => panic!("expected an immediate reply to {method}"),
    }
}

fn listed(app: &mut PhotocraftApp, id: &str) -> bool {
    let list = control(app, "ui.menu.list", json!({})).unwrap();
    let row = list["result"].as_array().unwrap().iter().find(|row| row["id"] == id).cloned();
    row.unwrap_or_else(|| panic!("{id} is listed"))["enabled"].as_bool().unwrap()
}

fn history_len(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.entries().len()
}

#[test]
fn a_hidden_smart_object_greys_the_transforms_and_warps() {
    let mut app = app_with_smart_object();
    for id in IDS {
        assert!(in_menu(&app, id), "{id} is enabled while the smart object is shown");
    }
    app.run("layer.hideLayers", json!({})).unwrap();
    for id in IDS {
        assert!(!in_menu(&app, id), "{id} is greyed in the Edit menu");
        assert!(!listed(&mut app, id), "{id} is disabled in ui.menu.list");
    }
    let steps = history_len(&app);
    for id in IDS {
        assert!(control(&mut app, "ui.menu.invoke", json!({ "id": id })).is_err(), "{id} is refused");
        assert!(app.distort.puppet.is_none() && app.distort.perspective.is_none() && app.ui.transform.is_none(), "{id} opened a session");
    }
    assert_eq!(history_len(&app), steps, "no History step");
}

#[test]
fn a_hidden_smart_object_greys_and_refuses_transform_again() {
    let mut app = app_with_smart_object();
    app.run("edit.transform", json!({"matrix": [1, 0, 0, 1, 10, 0]})).unwrap();
    assert!(in_menu(&app, "edit.transform.again"), "Again is enabled after a transform");
    app.run("layer.hideLayers", json!({})).unwrap();
    assert!(!in_menu(&app, "edit.transform.again"), "Again is greyed");
    let steps = history_len(&app);
    assert!(control(&mut app, "ui.menu.invoke", json!({"id": "edit.transform.again"})).is_err(), "Again is refused");
    assert_eq!(history_len(&app), steps, "no History step");
}

#[test]
fn showing_the_smart_object_again_enables_them() {
    let mut app = app_with_smart_object();
    app.run("layer.hideLayers", json!({})).unwrap();
    app.run("layer.showLayers", json!({})).unwrap();
    for id in IDS {
        assert!(in_menu(&app, id), "{id} is enabled again");
    }
}

/// #28115: a hidden pixel layer greys and refuses them like a smart object, and nothing changes.
#[test]
fn a_hidden_pixel_layer_greys_and_refuses_the_transforms_and_warps() {
    let mut app = app_with_pixel_layer();
    app.run("edit.transform", json!({"matrix": [1, 0, 0, 1, 10, 0]})).unwrap();
    let ids: Vec<&str> = IDS.into_iter().chain(["edit.transform.warp", "edit.transform.again"]).collect();
    for id in &ids {
        assert!(in_menu(&app, id), "{id} is enabled while the layer is shown");
    }
    app.run("layer.hideLayers", json!({})).unwrap();
    let doc = std::sync::Arc::clone(&app.session.active().unwrap().doc);
    let steps = history_len(&app);
    for id in &ids {
        assert!(!in_menu(&app, id), "{id} is greyed in the Edit menu");
        assert!(!listed(&mut app, id), "{id} is disabled in ui.menu.list");
        assert!(control(&mut app, "ui.menu.invoke", json!({ "id": id })).is_err(), "{id} is refused");
        assert!(app.distort.puppet.is_none() && app.distort.perspective.is_none() && app.ui.transform.is_none(), "{id} opened a session");
    }
    assert!(app.run("edit.transform.warp", json!({"style": "arc", "bend": 50})).is_err(), "a warp with parameters is refused");
    assert!(std::sync::Arc::ptr_eq(&app.session.active().unwrap().doc, &doc), "the document is unchanged");
    assert_eq!(history_len(&app), steps, "no History step");
    app.run("layer.showLayers", json!({})).unwrap();
    for id in &ids {
        assert!(in_menu(&app, id), "{id} is enabled again");
    }
}

#[test]
fn free_transform_opens_on_a_hidden_layers_unlinked_mask_only() {
    let mut app = app_with_pixel_layer();
    app.run("layer.layerMask.revealAll", json!({})).unwrap();
    app.run("layer.hideLayers", json!({})).unwrap();
    app.run("channel.target", json!({"channel":"mask"})).unwrap();
    assert!(!in_menu(&app, "edit.freeTransform"), "the linked mask would move the hidden layer");
    app.run("layer.layerMask.linked", json!({"linked":false})).unwrap();
    assert!(in_menu(&app, "edit.freeTransform"));
    assert!(!in_menu(&app, "edit.transform.flipHorizontal"));
    control(&mut app, "ui.menu.invoke", json!({"id":"edit.freeTransform"})).unwrap();
    assert_eq!(app.ui.transform.as_ref().unwrap().target, Some(json!("mask")));
    assert!(!app.session.active().unwrap().doc.layers.last().unwrap().visible);
}

/// #28115: a call that names its layer is judged on that layer, not on the active one.
#[test]
fn a_call_that_names_a_layer_is_judged_on_that_layer() {
    let mut app = app_with_pixel_layer();
    let shown = app.session.active().unwrap().active_layer.unwrap().0;
    app.run("layer.duplicate", json!({})).unwrap();
    let hidden = app.session.active().unwrap().active_layer.unwrap().0;
    assert_ne!(shown, hidden);
    app.run("layer.hideLayers", json!({})).unwrap();
    // The active layer is hidden, the named one is shown.
    let steps = history_len(&app);
    control(&mut app, "ui.menu.invoke", json!({"id": "edit.transform.flipHorizontal", "params": {"layer": shown}})).unwrap();
    control(&mut app, "ui.menu.invoke", json!({"id": "edit.transform.warp", "params": {"layer": shown, "style": "arc", "bend": 50}})).unwrap();
    assert_eq!(history_len(&app), steps + 2, "both changed the shown layer");
    // Free Transform's box always opens on the active layer, so naming another one does not open it.
    assert!(control(&mut app, "ui.menu.invoke", json!({"id": "edit.transform.scale", "params": {"layer": shown}})).is_err());
    assert!(app.ui.transform.is_none(), "no box on the hidden layer");
    // The other way round, the named hidden layer is refused.
    app.run("layer.select", json!({"layer": shown})).unwrap();
    for (id, params) in [
        ("edit.transform.flipHorizontal", json!({"layer": hidden})),
        ("edit.transform.warp", json!({"layer": hidden, "style": "arc", "bend": 50})),
        ("edit.puppetWarp", json!({"layer": hidden})),
    ] {
        let err = control(&mut app, "ui.menu.invoke", json!({"id": id, "params": params})).expect_err(id);
        assert!(err.contains("hidden"), "{id}: {err}");
    }
    assert_eq!(history_len(&app), steps + 2, "nothing else changed");
}

/// #28115: a flip that names its target is judged on that target, not on the Channels panel's.
#[test]
fn a_flip_that_names_an_alpha_channel_runs_over_a_hidden_layer() {
    let mut app = app_with_pixel_layer();
    app.run("channel.new", json!({"name": "Alpha 1", "fill": "white"})).unwrap();
    app.run("channel.target", json!({"channel": "composite"})).unwrap();
    app.run("layer.hideLayers", json!({})).unwrap();
    let steps = history_len(&app);
    let flip = |target: Value| json!({"id": "edit.transform.flipHorizontal", "params": {"target": target}});
    control(&mut app, "ui.menu.invoke", flip(json!({"channel": 0}))).unwrap();
    assert_eq!(history_len(&app), steps + 1, "the alpha channel turned");
    // A colour channel picked in the Channels panel is the hidden layer's own.
    app.run("channel.target", json!({"channel": {"color": 0}})).unwrap();
    assert!(!in_menu(&app, "edit.transform.flipHorizontal"), "greyed with a colour channel targeted");
    app.run("channel.target", json!({"channel": "composite"})).unwrap();
    let err = control(&mut app, "ui.menu.invoke", flip(json!("pixels"))).expect_err("the hidden layer's pixels");
    assert!(err.contains("hidden"), "{err}");
    assert_eq!(history_len(&app), steps + 1, "the hidden layer did not");
    let warp = |target: Value| json!({"id":"edit.transform.warp","params":{"target":target,"style":"arc","bend":30}});
    control(&mut app, "ui.menu.invoke", warp(json!({"channel":0}))).unwrap();
    let err = control(&mut app, "ui.menu.invoke", warp(json!({"color":0}))).unwrap_err();
    assert!(err.contains("hidden"), "{err}");
    assert_eq!(history_len(&app), steps + 2, "only the saved channel warped");
}

#[test]
fn a_path_or_the_quick_mask_over_a_hidden_smart_object_keeps_transforming_them() {
    let mut app = app_with_smart_object();
    app.run("edit.transform", json!({"matrix": [1, 0, 0, 1, 10, 0]})).unwrap();
    app.run("layer.hideLayers", json!({})).unwrap();
    assert!(!in_menu(&app, "edit.freeTransform"), "the hidden layer is the target");
    let square = json!({"subpaths": [{"closed": true, "knots": [[40.0, 40.0], [120.0, 40.0], [120.0, 120.0], [40.0, 120.0]]}]});
    app.run("path.set", json!({"name": "Path 1", "path": square})).unwrap();
    app.ui.selected_path = Some("Path 1".into());
    app.ui.tool = crate::state::Tool::PathSelection;
    assert!(in_menu(&app, "edit.freeTransform"), "Free Transform Path is not blocked");
    assert!(in_menu(&app, "edit.transform.scale"), "the Transform items that open a box are not blocked");
    for id in ["edit.puppetWarp", "edit.perspectiveWarp", "edit.transform.again", "edit.transform.rotate180"] {
        assert!(!in_menu(&app, id), "{id} still acts on the hidden layer");
    }
    app.ui.tool = crate::state::Tool::Move;
    app.ui.selected_path = None;
    app.run("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    assert!(in_menu(&app, "edit.freeTransform"), "Quick Mask is transformed instead of the layer");
    assert!(in_menu(&app, "edit.transform.again"), "Again repeats on the Quick Mask");
    for id in ["edit.puppetWarp", "edit.perspectiveWarp"] {
        assert!(!in_menu(&app, id), "{id} still acts on the hidden layer");
    }
}
