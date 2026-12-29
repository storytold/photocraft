//! #27724: on a shape layer's own path the Pen's and Path Selection's canvas menus read Delete Vector Mask, Fill Path…
//! and Stroke Path…, and grey Make Symmetry Path. `ui.inspect` lists the same.

use egui::Modifiers;
use egui_kittest::kittest::NodeT;
use serde_json::json;

use super::tests::{harness, menu_row, right_click, screen_of};
use crate::PhotocraftApp;
use crate::state::Tool;

/// A shape layer holding one rectangle, active, and a saved path "Path 1" that is not selected.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 150, "background": "white"})).unwrap();
    app.run("shape.create", json!({"kind": "rect", "rect": [30, 90, 40, 30], "fill": "#2050c0"})).unwrap();
    app.run("path.set", json!({"name": "Path 1", "path": {"subpaths": [{"closed": true, "knots": [[100, 20], [140, 20], [140, 60]]}]}})).unwrap();
    app.ui.selected_path = None;
    app
}

/// Right-clicks document point `at` and checks each row (label, command, enabled) on screen and in `ui.inspect`.
fn assert_menu(app: Box<PhotocraftApp>, at: [f32; 2], case: &str, rows: &[(&str, &str, bool)]) {
    let mut h = harness(app);
    let p = screen_of(h.state(), at);
    right_click(&mut h, p, Modifiers::NONE);
    let inspected = crate::control::inspect(h.state(), &h.ctx);
    let entries = inspected["canvasToolMenu"]["entries"].as_array().cloned().unwrap_or_default();
    for &(label, command, want) in rows {
        let row = menu_row(&h, label).unwrap_or_else(|| panic!("{case}: no row {label}"));
        assert_eq!(!row.accesskit_node().is_disabled(), want, "{case}: {label} enabled");
        let entry = entries.iter().find(|e| e["id"] == command).unwrap_or_else(|| panic!("{case}: no entry {command}"));
        assert_eq!((entry["label"].as_str(), entry["enabled"].as_bool()), (Some(label), Some(want)), "{case}: ui.inspect {command}");
    }
}

const SHAPE_ROWS: [(&str, &str, bool); 4] = [
    ("Delete Vector Mask", "path.delete", false),
    ("Fill Path…", "path.fill", false),
    ("Stroke Path…", "path.stroke", false),
    ("Make Symmetry Path", "paint.symmetryFromPath", false),
];

#[test]
fn the_pen_on_a_shape_layer_reads_delete_vector_mask_and_greys_symmetry() {
    let mut app = app();
    app.ui.tool = Tool::Pen;
    assert_menu(app, [180.0, 130.0], "Pen", &SHAPE_ROWS);
}

#[test]
fn path_selection_with_the_shape_selected_reads_fill_path() {
    let mut app = app();
    app.ui.tool = Tool::PathSelection;
    crate::path_components::press(&mut app, [50.0, 105.0], false);
    assert_menu(app, [50.0, 105.0], "Path Selection", &SHAPE_ROWS);
}

#[test]
fn a_selected_saved_path_keeps_its_rows() {
    let mut app = app();
    app.run("layer.new.layer", json!({"name": "Red"})).unwrap();
    app.ui.selected_path = Some("Path 1".into());
    app.ui.tool = Tool::PathSelection;
    crate::path_components::press(&mut app, [130.0, 35.0], false);
    assert_menu(
        app,
        [130.0, 35.0],
        "saved path",
        &[
            ("Delete Path", "path.delete", true),
            ("Fill Subpath…", "path.fill", true),
            ("Stroke Subpath…", "path.stroke", true),
            ("Make Symmetry Path", "paint.symmetryFromPath", true),
        ],
    );
}
