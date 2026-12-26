//! Layer › Vector Mask with Lock All and with several layers selected (#30653).

use serde_json::json;

use crate::PhotocraftApp;

/// The submenu's entries that can be picked; a separator is a row without an id.
fn enabled(app: &PhotocraftApp) -> Vec<String> {
    let rows: Vec<_> = crate::menus::menu_rows(app).into_iter().filter(|row| row.path == ["Layer", "Vector Mask"]).collect();
    assert!(!rows.is_empty());
    rows.into_iter().filter(|row| row.enabled && !row.command.id.is_empty()).map(|row| row.command.id).collect()
}

/// A pixel layer above the Background.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 40, "height": 30})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app
}

#[test]
fn lock_all_leaves_only_the_toggles_of_a_mask() {
    let mut app = app();
    let unlocked = enabled(&app);
    assert!(unlocked.iter().any(|id| id == "layer.vectorMask.revealAll"));
    app.run("layer.lockLayers", json!({"transparency": true, "pixels": true, "position": true})).unwrap();
    assert_eq!(enabled(&app), unlocked, "the other locks");
    app.run("layer.lockLayers", json!({"all": true})).unwrap();
    assert_eq!(enabled(&app), [""; 0], "without a mask");

    app.run("layer.lockLayers", json!({"all": false})).unwrap();
    app.run("layer.vectorMask.revealAll", json!({})).unwrap();
    app.run("layer.lockLayers", json!({"all": true})).unwrap();
    assert_eq!(enabled(&app), ["layer.vectorMask.enabled", "layer.vectorMask.linked"]);
    app.run("layer.vectorMask.enabled", json!({})).unwrap();
    app.run("layer.vectorMask.linked", json!({})).unwrap();
    let refused = |app: &mut PhotocraftApp, id: &str| app.run(id, json!({})).unwrap_err().to_string();
    assert_eq!(refused(&mut app, "layer.vectorMask.delete"), refused(&mut app, "layer.vectorMask.revealAll"));
    let st = app.session.active().unwrap();
    let mask = st.doc.layer(st.active_layer.unwrap()).unwrap().vector_mask.as_ref().expect("the mask stays");
    assert!(!mask.enabled && !mask.linked, "the toggles work under the lock");
}

#[test]
fn several_selected_layers_grey_every_entry() {
    let mut app = app();
    app.run("layer.vectorMask.revealAll", json!({})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    let ids: Vec<u64> = app.session.active().unwrap().doc.layers.iter().skip(1).map(|l| l.id.0).collect();
    app.run("layer.select", json!({"layer": ids[1]})).unwrap();
    assert_ne!(enabled(&app), [""; 0], "one layer");
    app.run("layer.select", json!({"layer": ids[0], "mode": "add"})).unwrap();
    assert_eq!(app.session.active().unwrap().selected_layers().len(), 2);
    assert_eq!(enabled(&app), [""; 0]);
}
