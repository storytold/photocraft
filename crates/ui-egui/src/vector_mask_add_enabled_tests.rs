//! Layer › Vector Mask adds a vector mask only to a layer without one (#30650).

use serde_json::json;

use crate::PhotocraftApp;

const ADD: [&str; 5] =
    ["layer.vectorMask.revealAll", "layer.vectorMask.hideAll", "layer.vectorMask.currentPath", "layer.vectorMask.add", "layer.vectorMask.fromPath"];
const EDIT: [&str; 3] = ["layer.vectorMask.delete", "layer.vectorMask.enabled", "layer.vectorMask.linked"];

/// A pixel layer with a work path selected, so that every add entry can apply.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 40, "height": 30})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("select.rect", json!({"x": 4, "y": 4, "width": 10, "height": 10})).unwrap();
    app.run("select.toWorkPath", json!({})).unwrap();
    app
}

fn enabled(app: &PhotocraftApp, ids: &[&'static str]) -> Vec<&'static str> {
    let rows = crate::menus::menu_rows(app);
    ids.iter().copied().filter(|id| rows.iter().any(|row| row.command.id == *id && row.path == ["Layer", "Vector Mask"] && row.enabled)).collect()
}

fn has_path_mask(app: &PhotocraftApp) -> bool {
    let st = app.session.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().vector_mask.as_ref().is_some_and(|mask| !mask.path.subpaths.is_empty())
}

#[test]
fn a_vector_mask_greys_the_add_entries_only() {
    let mut app = app();
    let before = enabled(&app, &ADD);
    assert!(ADD[..3].iter().all(|id| before.contains(id)), "{before:?}");
    app.run("layer.vectorMask.fromPath", json!({})).unwrap();
    assert!(has_path_mask(&app));
    assert_eq!(enabled(&app, &ADD), [""; 0]);
    assert_eq!(enabled(&app, &EDIT), EDIT);
    app.run("layer.vectorMask.enabled", json!({"enabled": false})).unwrap();
    app.run("layer.vectorMask.linked", json!({"linked": false})).unwrap();
    assert_eq!(enabled(&app, &ADD), [""; 0], "disabled and unlinked");
    app.run("layer.vectorMask.delete", json!({})).unwrap();
    // The mask's own path was the selected one; Current Path needs the Work Path selected again (#30657).
    app.ui.selected_path = Some("work".into());
    assert_eq!(enabled(&app, &ADD), before);
}

#[test]
fn a_layer_mask_leaves_them_and_commands_still_replace() {
    let mut app = app();
    app.run("layer.layerMask.revealAll", json!({})).unwrap();
    assert!(enabled(&app, &ADD).contains(&"layer.vectorMask.revealAll"));
    app.run("layer.vectorMask.fromPath", json!({})).unwrap();
    app.run("layer.vectorMask.revealAll", json!({})).unwrap();
    assert!(!has_path_mask(&app), "a scripted command works as before");
}
