//! #30581: Layer › Merge Visible is greyed while the one selected layer is hidden.

use std::sync::Arc;

use photocraft_doc::LayerId;
use serde_json::json;

use crate::PhotocraftApp;

const MERGE_VISIBLE: &str = "layer.mergeVisible";

/// A document with its Background, a visible layer and a hidden layer, which is the selected one.
fn app() -> (Box<PhotocraftApp>, LayerId, LayerId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 32, "height": 24, "background": "white"})).unwrap();
    let mut add = || {
        app.run("layer.new.layer", json!({})).unwrap();
        app.session.active().unwrap().active_layer.unwrap()
    };
    let (visible, hidden) = (add(), add());
    app.run("layer.hideLayers", json!({"layer": hidden.0})).unwrap();
    (app, visible, hidden)
}

/// Runs the entry's shortcut and says whether it changed the document.
fn shortcut_changes(app: &mut PhotocraftApp) -> bool {
    let (doc, steps) = (app.session.active().unwrap().doc.clone(), app.session.active().unwrap().history.past_len());
    let ctx = app.ctx().clone();
    crate::shortcut_dispatch::dispatch(app, &ctx, MERGE_VISIBLE);
    let st = app.session.active().unwrap();
    !Arc::ptr_eq(&st.doc, &doc) || st.history.past_len() != steps
}

#[test]
fn a_hidden_selected_layer_greys_it_and_the_shortcut_does_nothing() {
    let (mut app, visible, _) = app();
    assert!(!crate::menus::is_enabled(&app, MERGE_VISIBLE));
    assert!(!shortcut_changes(&mut app));
    app.run("layer.select", json!({"layer": visible.0, "mode": "replace"})).unwrap();
    assert!(crate::menus::is_enabled(&app, MERGE_VISIBLE), "a visible layer");
    assert!(shortcut_changes(&mut app));
}

#[test]
fn no_layer_and_a_mixed_selection_keep_it() {
    let (mut app, visible, hidden) = app();
    app.run("select.deselectLayers", json!({})).unwrap();
    assert!(crate::menus::is_enabled(&app, MERGE_VISIBLE), "no layer selected");
    for (first, active) in [(visible, hidden), (hidden, visible)] {
        app.run("layer.select", json!({"layer": first.0, "mode": "replace"})).unwrap();
        app.run("layer.select", json!({"layer": active.0, "mode": "add"})).unwrap();
        assert_eq!(app.session.active().unwrap().selected_layers().len(), 2);
        assert!(crate::menus::is_enabled(&app, MERGE_VISIBLE), "a visible and a hidden layer");
    }
}
