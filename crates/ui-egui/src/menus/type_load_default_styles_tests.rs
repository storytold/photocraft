//! #27923: Load Default Type Styles from the Type menu adds the saved named styles; the text being edited and the
//! selected type layers keep their look, and the status bar says what was loaded.

use serde_json::json;

use crate::PhotocraftApp;

const LOAD: &str = "type.loadDefaultTypeStyles";

fn load(app: &mut PhotocraftApp) -> serde_json::Value {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, LOAD, json!({})).unwrap()
}

fn text_document(app: &mut PhotocraftApp) {
    app.run("file.new", json!({"width": 320, "height": 240, "background": "white"})).unwrap();
    app.sync_views();
    app.run("type.create", json!({"x": 8, "y": 32, "text": "Sample", "size": 12})).unwrap();
}

#[test]
fn loading_during_a_text_edit_adds_styles_and_keeps_the_text_and_the_edit() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    let app = &mut *app;
    text_document(app);
    load(app);
    let nothing = app.ui.status.clone();
    assert!(!nothing.is_empty() && !app.ui.status_error, "an empty load is told, not an error");

    app.run("type.characterStyle.new", json!({"name": "Big", "attrs": {"size": 48}, "fromSelection": false})).unwrap();
    app.run("type.saveDefaultTypeStyles", json!({})).unwrap();
    text_document(app);
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, "type.editText", json!({})).unwrap();
    let ed = app.ui.text_edit.as_ref().unwrap();
    let (layer, key) = (ed.layer, ed.session.clone());
    let untyped = app.session.active().unwrap().doc.layers.clone();
    app.run("type.edit", json!({"layer": layer, "text": "Changed", "coalesce": key})).unwrap();
    let before = app.session.active().unwrap().doc.clone();
    let steps = app.session.active().unwrap().history.entries().len();
    assert_eq!(load(app)["loaded"], true);
    assert!(app.ui.text_edit.is_some(), "the edit stays open");
    let st = app.session.active().unwrap();
    assert_eq!(st.doc.layers, before.layers);
    assert_eq!(st.history.entries().len(), steps);
    assert_eq!(st.doc.text_styles.character[0].name, "Big");
    assert_ne!(app.ui.status, nothing);

    // Cancelling the edit takes the typing back, not the load.
    crate::type_tool::cancel(app);
    let doc = &app.session.active().unwrap().doc;
    assert_eq!(doc.layers, untyped);
    assert_eq!(doc.text_styles.character.iter().map(|d| d.name.as_str()).collect::<Vec<_>>(), ["Big"]);
}
