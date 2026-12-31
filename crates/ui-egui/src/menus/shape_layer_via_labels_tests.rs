//! Layer › New's Via Copy and Via Cut read Shape Layer Via Copy and Shape Layer Via Cut for exactly
//! one selected shape layer, and keep their catalogue labels otherwise (#30558).

use serde_json::json;

use super::*;
use crate::control::{ControlRequest, Reply};

const COPY: &str = "layer.new.layerViaCopy";
const CUT: &str = "layer.new.layerViaCut";

fn app_with_shape() -> (Box<PhotocraftApp>, serde_json::Value) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 64, "background": "white"})).unwrap();
    let shape = app.run("shape.create", json!({"kind": "rect", "rect": [10, 10, 30, 30], "fill": "#ff0000"})).unwrap();
    (app, shape["layer"].clone())
}

fn row(app: &PhotocraftApp, id: &str) -> Row {
    menu_rows(app).into_iter().find(|r| r.command.id == id).unwrap_or_else(|| panic!("missing {id}"))
}

fn listed(app: &mut PhotocraftApp, id: &str) -> (String, bool, Option<serde_json::Value>) {
    let ctx = app.ctx().clone();
    let (req, _rx) = ControlRequest::new("ui.menu.list", json!({}));
    let Reply::Done(listed) = crate::control::handle(app, &ctx, &req) else { panic!("ui.menu.list: expected an immediate reply") };
    let entry = listed["result"].as_array().unwrap().iter().find(|it| it["id"] == id).unwrap_or_else(|| panic!("missing {id} in ui.menu.list"));
    (entry["label"].as_str().unwrap().into(), entry["enabled"].as_bool().unwrap(), entry.get("shortcut").cloned())
}

#[test]
fn one_shape_layer_renames_both_entries_in_menu_rows_and_menu_list() {
    // Run the app so the menu reads the active keymap, as in the Edit menu tests.
    let mut h = crate::shortcut_dispatch::tests::app_harness(PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default()));
    h.state_mut().run("file.new", json!({"width": 64, "height": 64, "background": "white"})).unwrap();
    h.state_mut().run("shape.create", json!({"kind": "rect", "rect": [10, 10, 30, 30], "fill": "#ff0000"})).unwrap();
    let app = h.state_mut();
    assert_eq!(row(app, COPY).label, "Shape Layer Via Copy");
    assert_eq!(row(app, CUT).label, "Shape Layer Via Cut");
    assert!(!row(app, CUT).enabled, "shape Cut stays greyed");
    let (label, enabled, shortcut) = listed(app, COPY);
    assert_eq!((label, enabled), ("Shape Layer Via Copy".into(), true));
    assert_eq!(shortcut, Some(json!("Cmd+J")));
    let (label, enabled, shortcut) = listed(app, CUT);
    assert_eq!((label, enabled), ("Shape Layer Via Cut".into(), false));
    assert_eq!(shortcut, Some(json!("Cmd+Shift+J")));
}

#[test]
fn other_and_multiple_selections_keep_the_catalogue_labels_and_shortcuts() {
    let (mut app, shape) = app_with_shape();
    let copy_shortcut = row(&app, COPY).shortcut;
    let cut_shortcut = row(&app, CUT).shortcut;
    let pixel = app.run("layer.new.layer", json!({})).unwrap();
    app.run("layer.select", json!({"layer": pixel["layer"]})).unwrap();
    assert_eq!(row(&app, COPY).label, "Layer Via Copy");
    assert_eq!(row(&app, CUT).label, "Layer Via Cut");
    assert_eq!(row(&app, COPY).shortcut, copy_shortcut);
    assert_eq!(row(&app, CUT).shortcut, cut_shortcut);
    app.run("layer.select", json!({"layers": [shape, pixel["layer"]]} )).unwrap();
    assert_eq!(row(&app, COPY).label, "Layer Via Copy");
    assert_eq!(row(&app, CUT).label, "Layer Via Cut");
    assert_eq!(row(&app, COPY).shortcut, copy_shortcut);
    assert_eq!(row(&app, CUT).shortcut, cut_shortcut);
}

#[test]
fn copying_a_shape_without_a_selection_records_shape_layer_via_copy() {
    let (mut app, _shape) = app_with_shape();
    assert!(app.session.active().unwrap().doc.selection.is_none());
    app.run(COPY, json!({})).unwrap();
    assert_eq!(app.session.active().unwrap().history.undo_label(), Some("Shape Layer Via Copy"));
    let st = app.session.active().unwrap();
    assert!(matches!(st.doc.layer(st.active_layer.unwrap()).unwrap().content, photocraft_doc::LayerContent::Shape(_)));
}

#[test]
fn copying_a_shape_with_a_selection_still_records_shape_layer_via_copy() {
    let (mut app, _shape) = app_with_shape();
    app.run("select.rect", json!({"x": 15, "y": 15, "width": 10, "height": 10})).unwrap();
    app.run(COPY, json!({})).unwrap();
    assert_eq!(app.session.active().unwrap().history.undo_label(), Some("Shape Layer Via Copy"));
}
