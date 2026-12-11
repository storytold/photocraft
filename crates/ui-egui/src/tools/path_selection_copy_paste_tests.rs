//! #7321: with Path Selection, Copy copies the selected path components and Paste adds them to the
//! shape layer's path, in place, instead of making a new shape layer.

use egui::{Key, Modifiers};
use photocraft_doc::{LayerContent, LayerId, Path};
use serde_json::json;

use crate::PhotocraftApp;
use crate::direct_select::PathRef;
use crate::state::Tool;

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 600, "background": "white"})).unwrap();
    app
}

fn layers(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().doc.layers.len()
}

fn shape_path(app: &PhotocraftApp, id: u64) -> Path {
    let st = app.session.active().unwrap();
    let LayerContent::Shape(sh) = &st.doc.layer(LayerId(id)).unwrap().content else { panic!("shape") };
    sh.path.clone()
}

fn invoke(app: &mut PhotocraftApp, id: &str) {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, id, json!({})).unwrap();
}

#[test]
fn copy_and_paste_add_the_component_to_the_shape_layer() {
    let mut app = app();
    let id = app.run("shape.create", json!({"kind": "rect", "rect": [100, 300, 200, 200], "fill": "#ff0000"})).unwrap()["layer"].as_u64().unwrap();
    app.sync_views();
    app.ui.tool = Tool::PathSelection;
    crate::path_components::press(&mut app, [100.0, 400.0], false);
    assert!(matches!(crate::path_components::selected(&app), Some((PathRef::Layer(l), ..)) if l == id), "the rectangle is selected");
    let (n, before) = (layers(&app), shape_path(&app, id));
    crate::canvas::testing::key(&mut app, Key::C, Modifiers::COMMAND);
    crate::canvas::testing::key(&mut app, Key::V, Modifiers::COMMAND);
    assert_eq!(layers(&app), n, "no new layer");
    let after = shape_path(&app, id);
    assert_eq!(after.components().len(), before.components().len() + 1, "one more component");
    assert_eq!(after.subpaths.last().map(|s| &s.knots), before.subpaths.first().map(|s| &s.knots), "pasted in place");
    let (r, _, heads) = crate::path_components::selected(&app).expect("the pasted component is selected");
    assert_eq!((r, heads), (PathRef::Layer(id), vec![before.subpaths.len()]));
    assert!(app.session.undo());
    assert_eq!(shape_path(&app, id), before, "one History step");
}

#[test]
fn pixels_copied_after_the_components_paste_as_pixels() {
    let mut app = app();
    let id = app.run("shape.create", json!({"kind": "rect", "rect": [100, 300, 200, 200], "fill": "#ff0000"})).unwrap()["layer"].as_u64().unwrap();
    app.sync_views();
    app.ui.tool = Tool::PathSelection;
    crate::path_components::press(&mut app, [100.0, 400.0], false);
    invoke(&mut app, "edit.copy");
    let before = shape_path(&app, id);
    app.ui.tool = Tool::Move;
    let background = app.session.active().unwrap().doc.layers[0].id;
    app.session.select_layer(background).unwrap();
    invoke(&mut app, "edit.copy");
    let n = layers(&app);
    invoke(&mut app, "edit.paste");
    assert!(layers(&app) > n, "the pixels paste as a layer");
    assert_eq!(shape_path(&app, id), before, "the shape keeps its components");
}
