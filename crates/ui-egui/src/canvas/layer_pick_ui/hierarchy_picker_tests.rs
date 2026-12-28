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

/// The open picker's rows as (name, indent), the indent being how far the label is pushed in; only
/// how the indents compare is asserted, not their width.
fn nesting(app: &PhotocraftApp) -> Vec<(String, usize)> {
    labels(app)
        .into_iter()
        .map(|label| {
            let name = label.trim_start().to_string();
            let indent = label.chars().count() - name.chars().count();
            (name, indent)
        })
        .collect()
}

/// The names of `rows`, in order.
fn names(rows: &[(String, usize)]) -> Vec<&str> {
    rows.iter().map(|(n, _)| n.as_str()).collect()
}

/// The indent of the row named `name`.
fn indent(rows: &[(String, usize)], name: &str) -> usize {
    rows.iter().find(|(n, _)| n == name).unwrap_or_else(|| panic!("a row named {name}")).1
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
    let mut rows = nesting(&app);
    assert_eq!(rows.pop().map(|row| row.0).as_deref(), Some("Isolate Layers"));
    rows.pop(); // the separator
    assert_eq!(names(&rows), ["Board", "Folder", "Red", "Blue"], "the board first, each layer after its parents");
    assert!(indent(&rows, "Folder") > indent(&rows, "Board"), "the group is one level in from the board");
    assert!(indent(&rows, "Red") > indent(&rows, "Folder"), "the layer is one level in from its group");
    assert_eq!(indent(&rows, "Blue"), indent(&rows, "Folder"), "Blue is on the board, level with the group");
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
    let labels = labels(&app);
    assert_eq!(labels.len(), 3, "the board, a separator, Isolate Layers: {labels:?}");
    assert_eq!((labels[0].as_str(), labels[2].as_str()), ("Board", "Isolate Layers"));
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
    let rows = nesting(&app);
    assert_eq!(names(&rows), ["Outer", "Inner", "Red", "Background"]);
    assert!(indent(&rows, "Inner") > indent(&rows, "Outer"), "the inner group is one level in from the outer");
    assert!(indent(&rows, "Red") > indent(&rows, "Inner"), "the layer is one level in from its group");
    assert_eq!(indent(&rows, "Background"), indent(&rows, "Outer"), "a layer outside the groups stays at the outer level");
    app.ui.canvas_tool_menu = None;
    // Where no grouped layer has pixels, no group is listed.
    testing::secondary_click(&mut app, [10.0, 10.0], Modifiers::COMMAND);
    assert_eq!(labels(&app), ["Background"]);
}

/// #33167: the Artboard tool's plain right-click inside a board opens the same list, ended by a separator and Isolate
/// Layers. With Shift held, or outside the boards, it lists nothing.
#[test]
fn artboard_tool_right_click_in_a_board_lists_the_board_and_its_layers() {
    let (mut app, board, _, red, _) = board_app();
    // With no layer selected the new layer goes above the board, not into it.
    app.run("select.deselectLayers", json!({})).unwrap();
    let loose = id(app.run("layer.new.layer", json!({"name": "Loose"})).unwrap());
    fill(&mut app, [400, 50, 100, 100], "#00ff00");
    app.run("layer.select", json!({"layer": board})).unwrap();
    app.ui.tool = Tool::Artboard;
    app.sync_views();
    assert!(layers_at(&mut app, 450.0, 100.0).iter().any(|l| l.0 == loose), "a layer is under the point outside the board");
    for (at, mods) in [([450.0, 100.0], Modifiers::NONE), ([100.0, 100.0], Modifiers::SHIFT)] {
        testing::secondary_click(&mut app, at, mods);
        assert!(app.ui.canvas_tool_menu.is_none(), "{at:?} {mods:?}");
    }
    testing::secondary_click(&mut app, [100.0, 100.0], Modifiers::NONE);
    let rows = nesting(&app);
    assert_eq!(names(&rows[..4]), ["Board", "Folder", "Red", "Blue"]);
    assert!(indent(&rows, "Folder") > indent(&rows, "Board"), "the board's layers are indented");
    let menu = app.ui.canvas_tool_menu.as_ref().expect("the layer picker");
    let entries = canvas_tool_menu::entries(&app, menu);
    assert!(entries.len() == 6 && entries[4].is_separator());
    assert_eq!(entries[5].value().map(String::as_str), Some(ISOLATE));
    let ctx = app.ctx().clone();
    canvas_tool_menu::choose(&mut app, &ctx, &row_id(red));
    assert_eq!(app.session.active().unwrap().active_layer.map(|l| l.0), Some(red), "choosing selects the row's layer");
}
