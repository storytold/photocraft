//! Layer › Vector Mask on the Background turns it into "Layer 0" with the mask (#30651).

use serde_json::json;

use crate::PhotocraftApp;

/// A document whose only layer is the Background.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 40, "height": 30})).unwrap();
    app
}

/// The enabled entries of Layer › Vector Mask (separators have an empty id).
fn enabled(app: &PhotocraftApp) -> Vec<String> {
    let rows = crate::menus::menu_rows(app);
    let entries = rows.iter().filter(|row| row.path == ["Layer", "Vector Mask"] && !row.command.id.is_empty());
    entries.filter(|row| row.enabled).map(|row| row.command.id.clone()).collect()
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
        assert!(!on_background(&app), "{id}");
        assert_eq!(layer.name, "Layer 0", "{id}");
        assert_eq!(layer.vector_mask.as_ref().map(|mask| mask.path.inverted), Some(id.ends_with("hideAll")), "{id}");
        app.run("edit.undo", json!({})).unwrap();
        assert!(on_background(&app), "{id}: one undo brings the Background back");
    }
}

#[test]
fn it_stays_greyed_in_other_modes_locked_and_with_several_layers() {
    for steps in [
        vec![("image.mode.grayscale", json!({})), ("image.mode.bitmap", json!({}))],
        vec![("image.mode.indexedColor", json!({}))],
        vec![("image.mode.multichannel", json!({}))],
        vec![("layer.setProps", json!({"locks": {"all": true}}))],
        vec![("select.editInQuickMaskMode", json!({"on": true}))],
    ] {
        let mut app = app();
        for (id, params) in &steps {
            app.run(id, params.clone()).unwrap();
        }
        assert!(on_background(&app), "{steps:?}");
        assert_eq!(enabled(&app), [""; 0], "{steps:?}");
    }
    let mut app = app();
    let background = app.session.active().unwrap().doc.background().unwrap().id;
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("layer.select", json!({"layer": background.0, "mode": "add"})).unwrap();
    assert!(on_background(&app) && app.session.active().unwrap().selected_layers().len() == 2);
    assert_eq!(enabled(&app), [""; 0], "with another layer selected");
}
