//! #32299: Filter › Render › Tree… is greyed on a smart object and refused without `newLayer: true`,
//! while Clouds, Difference Clouds, Fibers and Lens Flare stay enabled, `newLayer: true` still draws
//! on a new layer above the smart object, and a locked pixel layer still answers with its lock alert.

use photocraft_doc::LayerId;
use serde_json::json;

use crate::PhotocraftApp;

const TREE: &str = "filter.render.tree";
const SMART_OBJECT_ENABLED_RENDERS: [&str; 4] = ["filter.render.clouds", "filter.render.differenceClouds", "filter.render.fibers", "filter.render.lensFlare"];

fn row_enabled(app: &PhotocraftApp, id: &str) -> bool {
    crate::menus::row(&crate::menus::menu_rows(app), id).unwrap_or_else(|| panic!("{id} in menu")).enabled
}

#[test]
fn tree_is_greyed_and_refused_on_a_smart_object() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 120, "height": 100, "background": "white"})).unwrap();
    let pixel = LayerId(app.run("layer.new.layer", json!({"name": "Paint"})).unwrap()["layer"].as_u64().unwrap());
    app.run("select.rect", json!({"x": 10, "y": 10, "width": 40, "height": 40})).unwrap();
    app.run("edit.fill", json!({"contents": "color", "color": "#ff0000"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    assert!(row_enabled(&app, TREE), "live on a pixel layer");

    app.run("layer.new.layer", json!({"name": "Card"})).unwrap();
    app.run("select.rect", json!({"x": 20, "y": 20, "width": 40, "height": 40})).unwrap();
    app.run("edit.fill", json!({"contents": "color", "color": "#0000ff"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();

    // Smart object active: Tree is greyed; other measured Render filters stay enabled.
    assert!(!row_enabled(&app, TREE), "Tree is greyed on a smart object");
    for id in SMART_OBJECT_ENABLED_RENDERS {
        assert!(row_enabled(&app, id), "{id} stays enabled on a smart object");
    }

    // Invoking Tree without newLayer is refused with a Smart Object reason (not locked), with no dialog,
    // no new layer, and no history step.
    let layers_before = app.session.active().unwrap().doc.layer_count();
    let history_before = app.session.active().unwrap().history.past_len();
    let ctx = app.ctx().clone();
    let err = crate::menus::invoke(&mut app, &ctx, TREE, json!({})).unwrap_err();
    assert!(!err.contains("locked"), "must not report lock reason: {err}");
    assert!(err.to_ascii_lowercase().contains("smart object"), "unexpected refusal: {err}");
    assert!(app.framework.dialogs.open_dialogs().is_empty(), "no dialog opened");
    assert_eq!(app.session.active().unwrap().doc.layer_count(), layers_before);
    assert_eq!(app.session.active().unwrap().history.past_len(), history_before);

    // Direct command without newLayer is refused too.
    let err = app.session.execute(TREE, json!({"baseTreeType": 1})).unwrap_err().to_string();
    assert!(err.to_ascii_lowercase().contains("smart object"), "unexpected engine error: {err}");
    assert_eq!(app.session.active().unwrap().doc.layer_count(), layers_before);
    assert_eq!(app.session.active().unwrap().history.past_len(), history_before);

    // Targeted mask on a smart object (not measured) keeps today's enabled state.
    app.run("layer.layerMask.revealAll", json!({})).unwrap();
    app.run("channel.target", json!({"channel": "mask"})).unwrap();
    assert!(row_enabled(&app, TREE), "targeted mask keeps today's state");
    app.run("channel.target", json!({"channel": "composite"})).unwrap();
    assert!(!row_enabled(&app, TREE), "back to smart object pixels: greyed again");

    // A targeted alpha channel is refused by the engine, so the row is greyed and the menu call refused.
    app.run("channel.new", json!({"name": "Alpha 1"})).unwrap();
    app.run("channel.target", json!({"channel": "Alpha 1"})).unwrap();
    assert!(!row_enabled(&app, TREE), "Tree is greyed with an alpha channel targeted on a smart object");
    let err = crate::menus::invoke(&mut app, &ctx, TREE, json!({})).unwrap_err();
    assert!(err.to_ascii_lowercase().contains("smart object"), "unexpected refusal: {err}");
    assert!(app.framework.dialogs.open_dialogs().is_empty(), "no dialog opened");
    app.run("channel.target", json!({"channel": "composite"})).unwrap();

    // Explicit newLayer: true still draws on a new layer above the smart object.
    let drawn = app.session.execute(TREE, json!({"newLayer": true, "baseTreeType": 1})).unwrap();
    assert_eq!(drawn["newLayer"], json!(true));
    assert_eq!(app.session.active().unwrap().doc.layer_count(), layers_before + 1);
    assert!(drawn["bounds"].is_array(), "drew visible bounds");

    // Switching back to the pixel layer makes Tree live again, and locking it keeps it live with its lock alert.
    app.run("layer.select", json!({"layer": pixel.0})).unwrap();
    assert!(row_enabled(&app, TREE), "live again on a pixel layer");
    app.run("layer.lockLayers", json!({"pixels": true})).unwrap();
    assert!(row_enabled(&app, TREE), "locked pixel layer stays live instead of greyed");
    let lock_err = crate::menus::invoke(&mut app, &ctx, TREE, json!({})).unwrap_err();
    assert_eq!(lock_err, crate::shortcut_dispatch::LAYER_LOCKED);
}
