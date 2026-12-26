//! Layer › Vector Mask on the Background turns it into "Layer 0" with the mask (#30651).

use serde_json::json;

use crate::PhotocraftApp;

/// A document whose only layer is the Background.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 40, "height": 30})).unwrap();
    app
}

/// The enabled rows of Layer › Vector Mask.
fn enabled(app: &PhotocraftApp) -> Vec<String> {
    let rows = crate::menus::menu_rows(app);
    rows.iter().filter(|row| row.path == ["Layer", "Vector Mask"] && row.enabled).map(|row| row.command.id.clone()).collect()
}

fn on_background(app: &PhotocraftApp) -> bool {
    let st = app.session.active().unwrap();
    st.doc.background().is_some_and(|b| Some(b.id) == st.active_layer)
}

#[test]
fn reveal_all_and_hide_all_convert_the_background() {
    for id in ["layer.vectorMask.revealAll", "layer.vectorMask.hideAll"] {
        let mut app = app();
        assert_eq!(enabled(&app), ["layer.vectorMask.revealAll", "layer.vectorMask.hideAll"]);
        crate::menus::invoke(&mut app, &egui::Context::default(), id, json!({})).unwrap();
        let st = app.session.active().unwrap();
        let layer = st.doc.layer(st.active_layer.unwrap()).unwrap();
        assert!(!on_background(&app) && layer.vector_mask.is_some(), "{id}");
        assert_eq!(layer.name, "Layer 0", "{id}");
        app.run("edit.undo", json!({})).unwrap();
        assert!(on_background(&app), "{id}: one undo brings the Background back");
    }
}

#[test]
fn it_stays_greyed_where_the_background_cannot_become_a_layer() {
    for steps in [
        vec![("image.mode.grayscale", json!({})), ("image.mode.bitmap", json!({}))],
        vec![("image.mode.indexedColor", json!({}))],
        vec![("layer.lockLayers", json!({"all": true}))],
        vec![("select.editInQuickMaskMode", json!({"on": true}))],
    ] {
        let mut app = app();
        for (id, params) in &steps {
            app.run(id, params.clone()).unwrap();
        }
        assert!(on_background(&app), "{steps:?}");
        assert_eq!(enabled(&app), [""; 0], "{steps:?}");
    }
}
