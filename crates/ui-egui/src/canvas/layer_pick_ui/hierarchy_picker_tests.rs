//! #9951: the Move tool's right-click layer picker, and the ⌘/Ctrl+right-click one, list each layer
//! under the artboard and groups that hold it, outermost first (Artboard, Group, Layer), each level
//! one further in, so a board or group can be selected from the canvas.
use egui::Modifiers;
use photocraft_doc::LayerId;
use serde_json::json;

use super::*;
use crate::canvas::testing;
use crate::canvas_tool_menu::{self, MenuKind};

/// Fills `[x, y, w, h]` of the active layer with `color`.
fn fill(app: &mut PhotocraftApp, [x, y, w, h]: [i32; 4], color: &str) {
    app.run("select.rect", json!({"x": x, "y": y, "width": w, "height": h, "antiAlias": false})).unwrap();
    app.run("edit.fill", json!({"color": color})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
}

fn id(v: Value) -> u64 {
    v["layer"].as_u64().expect("a layer id")
}

/// The open picker's row labels, as the menu shows them.
fn labels(app: &PhotocraftApp) -> Vec<String> {
    let menu = app.ui.canvas_tool_menu.as_ref().filter(|m| matches!(m.kind, MenuKind::Layers { .. })).expect("the layer picker");
    canvas_tool_menu::entries(app, menu).iter().map(|e| e.label().as_str().to_string()).collect()
}

/// The issue's document: 800 × 400 with a white artboard "Board" (300 × 300 at 0,0) holding Blue
/// and, above it, the group "Folder" holding Red; Red and Blue fill 100 × 100 at 50,50. Returns
/// the app and the (board, folder, red, blue) ids.
fn board_app() -> (Box<PhotocraftApp>, u64, u64, u64, u64) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 400, "background": "transparent"})).unwrap();
    let board = id(app.run("layer.new.artboard", json!({"rect": [0, 0, 300, 300], "name": "Board", "background": "white"})).unwrap());
    app.run("layer.select", json!({"layer": board})).unwrap();
    let blue = id(app.run("layer.new.layer", json!({"name": "Blue"})).unwrap());
    fill(&mut app, [50, 50, 100, 100], "#0000ff");
    let red = id(app.run("layer.new.layer", json!({"name": "Red"})).unwrap());
    fill(&mut app, [50, 50, 100, 100], "#ff0000");
    let folder = id(app.run("layer.new.groupFromLayers", json!({"layer": red, "name": "Folder"})).unwrap());
    let index = app.session.active().unwrap().doc.layers.index();
    assert_eq!(index.parent(LayerId(red)), Some(LayerId(folder)), "Red is in Folder");
    assert_eq!(index.parent(LayerId(folder)), Some(LayerId(board)), "Folder is on the board");
    assert_eq!(index.parent(LayerId(blue)), Some(LayerId(board)), "Blue is on the board");
    app.ui.tool = Tool::Move;
    app.sync_views();
    (app, board, folder, red, blue)
}

#[test]
fn move_picker_lists_artboard_then_group_then_layer() {
    let (mut app, board, folder, red, _) = board_app();
    testing::secondary_click(&mut app, [100.0, 100.0], Modifiers::NONE);
    assert_eq!(labels(&app), ["Board", "    Folder", "        Red", "    Blue"], "the board first, each layer under its parents");
    let ctx = app.ctx().clone();
    // Each parent level can be selected from the canvas.
    for target in [folder, board, red] {
        testing::secondary_click(&mut app, [100.0, 100.0], Modifiers::NONE);
        canvas_tool_menu::choose(&mut app, &ctx, &row_id(target));
        assert!(app.ui.canvas_tool_menu.is_none(), "choosing closes the picker");
        assert_eq!(app.session.active().unwrap().active_layer.map(|l| l.0), Some(target), "choosing selects the row's layer");
    }
}

#[test]
fn an_empty_spot_of_the_board_lists_the_board_alone() {
    let (mut app, _, _, _, _) = board_app();
    testing::secondary_click(&mut app, [250.0, 250.0], Modifiers::NONE);
    assert_eq!(labels(&app), ["Board"]);
}

/// Without artboards, ⌘/Ctrl+right-click with another tool lists nested groups the same way; a
/// layer outside them stays at the left edge after them.
#[test]
fn command_picker_lists_nested_groups_outermost_first() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 200, "background": "white"})).unwrap();
    let red = id(app.run("layer.new.layer", json!({"name": "Red"})).unwrap());
    fill(&mut app, [50, 50, 100, 100], "#ff0000");
    let inner = id(app.run("layer.new.groupFromLayers", json!({"layer": red, "name": "Inner"})).unwrap());
    let outer = id(app.run("layer.new.groupFromLayers", json!({"layer": inner, "name": "Outer"})).unwrap());
    let index = app.session.active().unwrap().doc.layers.index();
    assert_eq!((index.parent(LayerId(red)), index.parent(LayerId(inner))), (Some(LayerId(inner)), Some(LayerId(outer))));
    app.ui.tool = Tool::Brush;
    app.sync_views();
    testing::secondary_click(&mut app, [100.0, 100.0], Modifiers::COMMAND);
    assert_eq!(labels(&app), ["Outer", "    Inner", "        Red", "Background"]);
    app.ui.canvas_tool_menu = None;
    // Where no grouped layer has pixels, no group is listed.
    testing::secondary_click(&mut app, [10.0, 10.0], Modifiers::COMMAND);
    assert_eq!(labels(&app), ["Background"]);
}
