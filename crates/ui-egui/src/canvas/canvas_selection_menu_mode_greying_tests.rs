//! #19572: the marquee and lasso menus keep their selection rows but grey the measured
//! commands in Indexed and Bitmap documents.

use photocraft_doc::ColorMode;
use serde_json::{Value, json};

use super::count_tests::{call, right_click};
use super::{MEASURED_SELECTION_MENU, MenuKind, Tool, rows};
use crate::PhotocraftApp;

const GREY_IN_BOTH: [&str; 7] = [
    "select.selectAndMask",
    "layer.new.layerViaCopy",
    "layer.new.layerViaCut",
    "layer.new.layer",
    "edit.contentAwareFill",
    "edit.generativeFill",
    "filter.lastFilter",
];

fn open_menu(mode: ColorMode, tool: Tool, selected: bool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 40, "height": 30})).unwrap();
    app.run("select.rect", json!({"x": 4, "y": 4, "width": 14, "height": 12})).unwrap();
    app.run("edit.fill", json!({"contents": "black"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app.run("filter.other.offset", json!({"horizontal": 3})).unwrap();
    if mode == ColorMode::Indexed {
        app.run("image.mode.indexedColor", json!({"palette": "exact", "forced": "none", "dither": "none", "transparency": false})).unwrap();
    }
    if matches!(mode, ColorMode::Grayscale | ColorMode::Bitmap) {
        app.run("image.mode.grayscale", json!({})).unwrap();
    }
    if mode == ColorMode::Bitmap {
        app.run("image.mode.bitmap", json!({"method": "threshold"})).unwrap();
    }
    assert_eq!(app.session.active().unwrap().doc.mode, mode);
    if selected {
        app.run("select.rect", json!({"x": 4, "y": 4, "width": 14, "height": 12})).unwrap();
    }
    app.ui.tool = tool;
    app.sync_views();
    right_click(&mut app, 8.0, 8.0);
    let menu = app.ui.canvas_tool_menu.as_ref().expect("the secondary click opened a tool menu");
    assert_eq!(menu.tool, tool);
    assert_eq!(menu.kind, MenuKind::Tool);
    assert_eq!(menu.has_selection, selected);
    app
}

fn inspected_entries(app: &mut PhotocraftApp, ctx: &egui::Context) -> Vec<Value> {
    call(app, ctx, "ui.inspect", json!({}))
        .pointer("/result/canvasToolMenu/entries")
        .and_then(Value::as_array)
        .expect("inspect lists the open context menu")
        .clone()
}

fn enabled(entries: &[Value], command: &str) -> bool {
    entries.iter().find(|entry| entry["id"] == command).unwrap_or_else(|| panic!("missing {command}"))["enabled"].as_bool().unwrap()
}

#[test]
fn marquee_and_lasso_grey_the_measured_rows_in_indexed_and_bitmap() {
    for mode in [ColorMode::Indexed, ColorMode::Bitmap] {
        for tool in [Tool::RectMarquee, Tool::Lasso] {
            let mut app = open_menu(mode, tool, true);
            let ctx = app.ctx().clone();
            let entries = inspected_entries(&mut app, &ctx);
            assert_eq!(
                entries.iter().map(|entry| entry["id"].as_str()).collect::<Vec<_>>(),
                MEASURED_SELECTION_MENU.iter().map(|row| row.map(|(_, id)| id)).collect::<Vec<_>>()
            );
            assert_eq!(
                crate::menus::is_enabled(&app, "filter.lastFilter"),
                mode == ColorMode::Indexed,
                "the saved filter is available outside this popup in Indexed; Bitmap already has an engine gate"
            );
            for command in GREY_IN_BOTH {
                assert!(!enabled(&entries, command), "{mode:?} {tool:?}: {command}");
            }
            assert_eq!(enabled(&entries, "edit.freeTransform"), mode == ColorMode::Indexed);
            for command in ["edit.fill", "edit.stroke", "edit.deleteAndFillSelection"] {
                assert!(enabled(&entries, command), "{mode:?} {tool:?}: {command} stays available");
            }
            for command in ["select.deselect", "select.transformSelection"] {
                assert_eq!(enabled(&entries, command), crate::menus::is_enabled(&app, command), "{mode:?} {tool:?}: {command}");
            }
            assert_eq!(call(&mut app, &ctx, "ui.context.choose", json!({"id": "filter.lastFilter"}))["ok"], false);
        }
    }
}

/// AI Fill… has no command yet (#41), so its row is greyed in every mode: the mode rule is checked
/// on its own, so that it holds once the command exists.
#[test]
fn the_mode_rule_greys_ai_fill_in_indexed_and_bitmap_only() {
    for (mode, greyed) in [(ColorMode::Indexed, true), (ColorMode::Bitmap, true), (ColorMode::Rgb, false), (ColorMode::Grayscale, false)] {
        assert_eq!(super::selection_menu_mode_blocks(mode, "edit.generativeFill"), greyed, "{mode:?}");
    }
}

#[test]
fn other_modes_tools_and_the_menu_without_a_selection_keep_their_existing_rules() {
    for (mode, tool, selected) in [
        (ColorMode::Rgb, Tool::RectMarquee, true),
        (ColorMode::Grayscale, Tool::Lasso, true),
        (ColorMode::Indexed, Tool::QuickSelection, true),
        (ColorMode::Bitmap, Tool::RectMarquee, false),
    ] {
        let app = open_menu(mode, tool, selected);
        let menu = app.ui.canvas_tool_menu.as_ref().unwrap();
        for (_, command) in rows(menu).iter().flatten() {
            assert_eq!(super::entry_enabled(&app, menu, command), crate::menus::is_enabled(&app, command), "{mode:?} {tool:?} selection={selected}: {command}");
        }
    }
}
