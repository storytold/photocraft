use crate::PhotocraftApp;
use serde_json::json;

const FLAME: &str = "filter.render.flame";

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 120, "height": 100, "background": "white"})).unwrap();
    app
}

fn enabled(app: &PhotocraftApp) -> bool {
    crate::menus::row(&crate::menus::menu_rows(app), FLAME).unwrap().enabled
}

#[test]
fn flame_menu_follows_the_smart_object_target() {
    let mut app = app();
    app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    assert!(!enabled(&app));
    let ctx = app.ctx().clone();
    let err = crate::menus::invoke(&mut app, &ctx, FLAME, json!({})).unwrap_err();
    assert!(err.to_lowercase().contains("smart object"), "{err}");
    assert!(app.framework.dialogs.open_dialogs().is_empty());
    app.run("layer.layerMask.revealAll", json!({})).unwrap();
    app.run("channel.target", json!({"channel": "mask"})).unwrap();
    assert!(enabled(&app));
    assert!(!app.session.is_enabled_with(FLAME, &json!({"target": "pixels"})));
    app.run("channel.target", json!({"channel": "composite"})).unwrap();
    assert!(!enabled(&app));
}

#[test]
fn flame_requires_an_explicit_new_layer_above_a_smart_object() {
    let mut app = app();
    app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    let st = app.session.active().unwrap();
    let smart = st.active_layer.unwrap();
    let count = st.doc.layer_count();
    let steps = st.history.past_len();
    let err = app.session.execute(FLAME, json!({})).unwrap_err().to_string();
    assert!(err.to_lowercase().contains("smart object") && err.contains("Flame"), "{err}");
    let st = app.session.active().unwrap();
    assert_eq!(st.doc.layer_count(), count);
    assert_eq!(st.history.past_len(), steps);
    let params = json!({"newLayer": true});
    assert!(app.session.is_enabled_with(FLAME, &params));
    let result = app.session.execute(FLAME, params).unwrap();
    assert!(result["bounds"].is_array());
    let st = app.session.active().unwrap();
    assert_eq!(st.doc.layer_count(), count + 1);
    assert_eq!(st.doc.layers[count - 1].id, smart);
    assert_eq!(st.doc.layers[count].id, st.active_layer.unwrap());
    assert!(enabled(&app));
    assert!(app.session.execute(FLAME, json!({"layer": smart.0})).unwrap_err().to_string().to_lowercase().contains("smart object"));
}

#[test]
fn indexed_color_refuses_flame_even_on_a_new_layer() {
    let mut app = app();
    app.run("image.mode.indexedColor", json!({"palette": "exact", "forced": "none", "dither": "none"})).unwrap();
    assert!(!enabled(&app));
    let err = app.session.execute(FLAME, json!({"newLayer": true})).unwrap_err().to_string();
    assert!(err.contains("Indexed Color"), "{err}");
}
