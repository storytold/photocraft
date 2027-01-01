//! #30205: the selection right-click menu's Last Filter row names the filter it repeats, as Filter > Last Filter does.

use serde_json::{Value, json};

use super::count_tests::{call, right_click};
use super::*;

/// The label of the open menu's Last Filter row, from `ui.inspect`.
fn last_filter_row(app: &mut PhotocraftApp, ctx: &egui::Context) -> String {
    let r = call(app, ctx, "ui.inspect", json!({}));
    let entries = r.pointer("/result/canvasToolMenu/entries").and_then(Value::as_array).cloned().unwrap_or_default();
    let row = entries.iter().find(|e| e["id"] == "filter.lastFilter").expect("the menu has a Last Filter row");
    row["label"].as_str().unwrap_or_default().to_string()
}

fn app_with_selection() -> (Box<PhotocraftApp>, egui::Context) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
    app.run("layer.new.layer", json!({"name": "Ink"})).unwrap();
    app.run("edit.fill", json!({"color": "#dc1e1e"})).unwrap();
    app.run("select.rect", json!({"x": 8, "y": 8, "width": 20, "height": 16})).unwrap();
    app.sync_views();
    app.ui.tool = Tool::RectMarquee;
    app.ui.panels.context_task_bar = false;
    let ctx = app.ctx().clone();
    (app, ctx)
}

#[test]
fn the_selection_menu_row_reads_last_filter_before_a_filter_and_the_filter_name_after() {
    let (mut app, ctx) = app_with_selection();
    right_click(&mut app, 16.0, 16.0);
    assert!(app.ui.canvas_tool_menu.is_some(), "the selection menu opens");
    assert_eq!(last_filter_row(&mut app, &ctx), "Last Filter");
    app.ui.canvas_tool_menu = None;
    app.run("filter.blur.gaussianBlur", json!({"radius": 2})).unwrap();
    right_click(&mut app, 16.0, 16.0);
    assert!(app.ui.canvas_tool_menu.is_some(), "the selection menu opens again");
    assert_eq!(last_filter_row(&mut app, &ctx), "Gaussian Blur");
}

/// #32280: the selection menu's Last Filter row repeating Tree on a Smart Object follows the saved `newLayer`, as the
/// Filter menu's row does: enabled when the saved run drew on a new layer, greyed when it drew on the layer itself.
#[test]
fn the_selection_menu_row_repeating_tree_on_a_smart_object_follows_the_saved_new_layer() {
    for new_layer in [true, false] {
        let (mut app, _ctx) = app_with_selection();
        app.run("filter.render.tree", json!({"newLayer": new_layer})).unwrap();
        app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
        app.sync_views();
        right_click(&mut app, 16.0, 16.0);
        let menu = app.ui.canvas_tool_menu.clone().expect("the selection menu opens");
        let in_menu_bar = crate::menus::is_enabled(&app, "filter.lastFilter");
        assert_eq!(in_menu_bar, new_layer, "newLayer {new_layer}: Filter > Last Filter");
        assert_eq!(entry_enabled(&app, &menu, "filter.lastFilter"), new_layer, "newLayer {new_layer}: the selection menu's row");
    }
}
