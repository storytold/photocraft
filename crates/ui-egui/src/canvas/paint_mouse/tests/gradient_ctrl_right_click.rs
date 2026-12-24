//! #17509: with the Gradient tool, Ctrl(+Shift)+right-click over pixels lists the layers under
//! the pointer, a separator and Isolate Layers (as the Frame tool's picker); Ctrl+Alt+right-click
//! opens nothing. Other tools' Ctrl+right-click stays without Isolate Layers.

use craft::keymap::Mods;
use egui::Modifiers;
use serde_json::json;

use super::*;
use crate::canvas::testing;
use crate::canvas_tool_menu::{self, MenuKind};
use crate::layer_pick_ui::is_gesture;

/// A 200 × 200 white document with a red square layer. Returns the app.
fn app(tool: Tool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 200, "background": "white"})).unwrap();
    app.run("layer.new.layer", json!({"name": "Red"})).unwrap();
    app.run("select.rect", json!({"x": 50, "y": 50, "width": 100, "height": 100})).unwrap();
    app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app.ui.tool = tool;
    app.sync_views();
    app
}

/// The open picker's labels (a separator as "-") and row ids.
fn rows(app: &PhotocraftApp) -> (Vec<String>, Vec<String>) {
    let menu = app.ui.canvas_tool_menu.as_ref().filter(|m| matches!(m.kind, MenuKind::Layers { .. })).expect("the layer picker");
    let entries = canvas_tool_menu::entries(app, menu);
    let labels = entries.iter().map(|e| if e.is_separator() { "-".to_string() } else { e.label().as_str().to_string() }).collect();
    (labels, entries.iter().filter_map(|e| e.value().cloned()).collect())
}

#[test]
#[cfg(not(target_os = "macos"))]
fn ctrl_right_click_lists_layers_then_isolate_layers() {
    let mut app = app(Tool::Gradient);
    testing::secondary_click(&mut app, [100.0, 100.0], Modifiers::COMMAND);
    let (labels, ids) = rows(&app);
    assert_eq!(labels, ["Red", "Background", "-", "Isolate Layers"]);
    assert!(app.session.active().unwrap().isolated_layers.is_empty());
    let ctx = app.ctx().clone();
    canvas_tool_menu::choose(&mut app, &ctx, ids.last().unwrap());
    assert!(app.ui.canvas_tool_menu.is_none(), "choosing closes the picker");
    let st = app.session.active().unwrap();
    assert_eq!(st.isolated_layers, st.selected_layers(), "select.isolateLayers ran on the selected layers");
    assert!(!st.isolated_layers.is_empty());
}

#[test]
#[cfg(not(target_os = "macos"))]
fn ctrl_shift_right_click_lists_isolate_layers_too() {
    let mut app = app(Tool::Gradient);
    testing::secondary_click(&mut app, [100.0, 100.0], Modifiers::COMMAND | Modifiers::SHIFT);
    assert_eq!(rows(&app).0, ["Red", "Background", "-", "Isolate Layers"]);
}

#[test]
#[cfg(not(target_os = "macos"))]
fn ctrl_alt_right_click_opens_nothing() {
    let mut app = app(Tool::Gradient);
    testing::secondary_click(&mut app, [100.0, 100.0], Modifiers::COMMAND | Modifiers::ALT);
    assert!(app.ui.canvas_tool_menu.is_none());
    assert!(crate::brush_picker::opened_at(&app).is_none());
    assert!(!is_gesture(Tool::Gradient, Mods { alt: true, ..Mods::CMD }));
    assert!(is_gesture(Tool::Gradient, Mods::CMD));
}

#[test]
fn other_tools_ctrl_right_click_keeps_todays_list() {
    for tool in [Tool::Brush, Tool::Move] {
        let mut app = app(tool);
        let mods = if tool == Tool::Move { Modifiers::NONE } else { Modifiers::COMMAND };
        testing::secondary_click(&mut app, [100.0, 100.0], mods);
        // The Move tool's plain right-click ends with Isolate Layers (#27740).
        let expected: &[&str] = if tool == Tool::Move { &["Red", "Background", "-", "Isolate Layers"] } else { &["Red", "Background"] };
        assert_eq!(rows(&app).0, expected, "{tool:?}");
    }
    // Brush with Cmd still opens the layer list; Gradient with Cmd+Alt does not.
    assert!(is_gesture(Tool::Brush, Mods { alt: true, ..Mods::CMD }));
    assert!(!is_gesture(Tool::Brush, Mods::NONE));
}

/// Off the image, where the Pasteboard menu would otherwise open, Ctrl+Alt+right-click still opens nothing.
#[test]
#[cfg(not(target_os = "macos"))]
fn ctrl_alt_right_click_off_the_image_opens_nothing() {
    let mut app = app(Tool::Gradient);
    testing::secondary_click(&mut app, [-30.0, -30.0], Modifiers::COMMAND | Modifiers::ALT);
    assert!(app.ui.canvas_tool_menu.is_none(), "no Pasteboard menu");
    assert!(crate::brush_picker::opened_at(&app).is_none());
}

/// macOS is unmeasured: Cmd+right-click with Gradient keeps the plain layer list, with no Isolate Layers row.
#[test]
#[cfg(target_os = "macos")]
fn macos_cmd_right_click_keeps_the_plain_layer_list() {
    let mut app = app(Tool::Gradient);
    testing::secondary_click(&mut app, [100.0, 100.0], Modifiers::COMMAND);
    assert_eq!(rows(&app).0, ["Red", "Background"]);
}
