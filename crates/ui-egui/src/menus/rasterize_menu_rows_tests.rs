//! #30594: Layer › Rasterize ends with All Layers and has nothing to offer in a document with only a Background.

use serde_json::{Value, json};

use super::*;

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 48, "background": "white"})).unwrap();
    app
}

/// The ids `ui.menu.list` lists under Layer › Rasterize.
fn listed(app: &mut PhotocraftApp) -> Vec<String> {
    let ctx = app.ctx().clone();
    let (request, _reply) = crate::ControlRequest::new("ui.menu.list", json!({}));
    let crate::control::Reply::Done(answer) = crate::control::handle(app, &ctx, &request) else { panic!("the list replies at once") };
    let rows = answer["result"].as_array().unwrap();
    rows.iter().filter(|r| r["path"] == json!(["Layer", "Rasterize"])).filter_map(|r| r["id"].as_str().map(str::to_owned)).collect()
}

/// The enabled entries of Layer › Rasterize without its separator, which has no id. The menu bar greys a submenu
/// that has none.
fn enabled(app: &PhotocraftApp) -> Vec<String> {
    let rows = menu_rows(app).into_iter().filter(|r| r.path == ["Layer", "Rasterize"] && r.enabled);
    rows.map(|r| r.command.id).filter(|id| !id.is_empty()).collect()
}

#[test]
fn all_layers_is_the_last_row() {
    let mut app = app();
    let menu: Vec<String> = menu_rows(&app).into_iter().filter(|r| r.path == ["Layer", "Rasterize"]).map(|r| r.command.id).collect();
    assert_eq!(menu.last().map(String::as_str), Some("layer.rasterize.allLayers"), "{menu:?}");
    let list = listed(&mut app);
    assert_eq!(list.last().map(String::as_str), Some("layer.rasterize.allLayers"), "{list:?}");
    for id in ["type.rasterize", "shape.rasterize"] {
        assert!(!menu.iter().chain(&list).any(|row| row == id), "{id} has no row");
    }
}

#[test]
fn a_document_with_only_a_background_has_no_enabled_entry() {
    let mut app = app();
    assert_eq!(enabled(&app), Vec::<String>::new());
    app.run("type.create", json!({"x": 10, "y": 30, "text": "Hi", "size": 20})).unwrap();
    assert!(enabled(&app).iter().any(|id| id == "layer.rasterize.type"), "a type layer can be rasterized");
}

/// Whether the Layer › Rasterize submenu itself is enabled in the bar the native menu reads, which takes only each
/// submenu's own state.
fn submenu_enabled(app: &PhotocraftApp) -> bool {
    let bar = fresh_bar(app);
    let layer = bar.menus.iter().find(|menu| menu.title == "Layer").unwrap();
    layer
        .children
        .iter()
        .find_map(|node| match node {
            craft::menu::Node::Submenu { label, english, enabled, .. } if english.as_deref().unwrap_or(label) == "Rasterize" => Some(*enabled),
            _ => None,
        })
        .expect("Layer › Rasterize submenu")
}

#[test]
fn the_submenu_itself_is_greyed_in_a_document_with_only_a_background() {
    let mut app = app();
    assert!(!submenu_enabled(&app), "no entry is available");
    app.run("type.create", json!({"x": 10, "y": 30, "text": "Hi", "size": 20})).unwrap();
    assert!(submenu_enabled(&app), "a type layer can be rasterized");
}

#[test]
fn the_commands_without_a_row_still_run() {
    let mut app = app();
    let shape = json!({"kind": "rect", "rect": [5, 5, 20, 20], "fill": "#ff0000"});
    for (create, params, rasterize) in
        [("type.create", json!({"x": 10, "y": 30, "text": "Hi", "size": 20}), "type.rasterize"), ("shape.create", shape, "shape.rasterize")]
    {
        let layer: Value = app.run(create, params).unwrap()["layer"].clone();
        app.run(rasterize, json!({"layer": layer})).unwrap();
        let st = app.session.active().unwrap();
        let content = &st.doc.layer(st.active_layer.unwrap()).unwrap().content;
        assert!(matches!(content, photocraft_doc::LayerContent::Raster(_)), "{rasterize}");
    }
}
