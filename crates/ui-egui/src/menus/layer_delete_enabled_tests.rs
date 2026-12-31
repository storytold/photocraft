//! #30492: Layer › Delete › Layer and Hidden Layers are greyed when no layer would remain.

use serde_json::json;

use crate::PhotocraftApp;

const LAYER: &str = "layer.delete";
const HIDDEN: &str = "layer.delete.hiddenLayers";

const REASON: &str = "a document must keep at least one layer";

/// Whether the menu greys `id`. A greyed command says why, still refuses when a script runs it, and leaves the document
/// alone.
fn greyed(app: &mut PhotocraftApp, id: &str) -> bool {
    let greyed = !crate::menus::is_enabled(app, id);
    if greyed {
        let before = app.session.active().unwrap().doc.clone();
        assert_eq!(crate::shortcut_dispatch::disabled_reason(app, id), REASON);
        assert!(app.session.execute(id, json!({})).expect_err(id).to_string().contains(REASON));
        assert_eq!(app.session.active().unwrap().doc, before, "{id} changed nothing");
    }
    greyed
}

fn select(app: &mut PhotocraftApp, layers: &[u64]) {
    for (i, layer) in layers.iter().enumerate() {
        let params = if i == 0 { json!({"layer": layer}) } else { json!({"layer": layer, "mode": "add"}) };
        app.session.execute("layer.select", params).unwrap();
    }
}

#[test]
fn delete_is_greyed_when_no_layer_would_remain() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.session.execute("file.new", json!({"width": 8, "height": 8, "background": "white"})).unwrap();
    assert!(greyed(&mut app, LAYER), "only the Background");
    app.session.execute("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    assert!(!greyed(&mut app, LAYER), "Quick Mask was not measured and keeps its state");
    app.session.execute("select.editInQuickMaskMode", json!({"on": false})).unwrap();

    let background = app.session.active().unwrap().doc.layers[0].id.0;
    let child = app.session.execute("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap();
    app.session.execute("layer.groupLayers", json!({})).unwrap();
    let group = app.session.active().unwrap().doc.layers[1].id.0;
    select(&mut app, &[group]);
    assert!(!greyed(&mut app, LAYER), "the Background remains");
    select(&mut app, &[background, group]);
    assert!(greyed(&mut app, LAYER), "everything selected, a layer through its group");

    app.session.execute("layer.hideLayers", json!({"layer": group})).unwrap();
    assert!(!greyed(&mut app, HIDDEN), "the Background is visible");
    app.session.execute("layer.hideLayers", json!({"layer": background})).unwrap();
    assert!(greyed(&mut app, HIDDEN), "a visible layer in a hidden group goes with it");

    app.session.execute("layer.delete", json!({"layer": background})).unwrap();
    select(&mut app, &[group]);
    assert!(greyed(&mut app, LAYER), "one group holds everything");
    select(&mut app, &[child]);
    assert!(!greyed(&mut app, LAYER), "the group remains");
}

#[test]
fn hidden_layers_counts_a_visible_layer_clipped_to_a_hidden_base() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.session.execute("file.new", json!({"width": 8, "height": 8, "background": "white"})).unwrap();
    let background = app.session.active().unwrap().doc.layers[0].id.0;
    let base = app.session.execute("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap();
    let clipped = app.session.execute("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap();
    app.session.execute("layer.setProps", json!({"layer": clipped, "clipped": true})).unwrap();
    app.session.execute("layer.setProps", json!({"layer": base, "visible": false})).unwrap();
    assert!(!greyed(&mut app, HIDDEN), "the Background remains");

    app.session.execute("layer.delete", json!({"layer": background})).unwrap();
    assert!(greyed(&mut app, HIDDEN), "the visible layer goes with its hidden base, so no layer would remain");

    // Lock All keeps the clipped layer, so a layer remains.
    app.session.execute("layer.setProps", json!({"layer": clipped, "locks": {"all": true}})).unwrap();
    assert!(!greyed(&mut app, HIDDEN), "the locked layer stays");
}
