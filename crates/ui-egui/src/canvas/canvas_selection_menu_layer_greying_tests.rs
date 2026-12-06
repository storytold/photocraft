//! #19571: the marquee and lasso selection menus grey Select and Mask, Layer Via Copy and Cut,
//! Free Transform, the fills and Last Filter by the target layer's state, as measured.

use photocraft_doc::LayerId;
use serde_json::json;

use super::count_tests::right_click;
use super::{MenuKind, Tool, entry_enabled};
use crate::PhotocraftApp;

/// The rows this rule decides. Every other row keeps its menu-bar rule.
const ROWS: [&str; 9] = [
    "select.selectAndMask",
    "layer.new.layerViaCopy",
    "layer.new.layerViaCut",
    "edit.freeTransform",
    "edit.fill",
    "edit.stroke",
    "edit.contentAwareFill",
    "edit.deleteAndFillSelection",
    "filter.lastFilter",
];
const FILLS: [&str; 5] = ["layer.new.layerViaCut", "edit.fill", "edit.stroke", "edit.contentAwareFill", "edit.deleteAndFillSelection"];

/// The measured document: a white Background and a "Pixels" layer with a red rectangle, a filter
/// already run (so Last Filter has one), and a rectangular selection overlapping the rectangle.
fn document() -> (Box<PhotocraftApp>, LayerId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 80, "height": 60, "background": "white"})).unwrap();
    app.run("layer.new.layer", json!({"name": "Pixels"})).unwrap();
    let pixels = app.session.active().unwrap().active_layer.unwrap();
    app.run("select.rect", json!({"x": 10, "y": 10, "width": 20, "height": 15})).unwrap();
    app.run("edit.fill", json!({"contents": "black"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app.run("filter.other.offset", json!({"horizontal": 1})).unwrap();
    (app, pixels)
}

fn open_menu(app: &mut PhotocraftApp, tool: Tool) {
    app.run("select.rect", json!({"x": 15, "y": 15, "width": 30, "height": 25})).unwrap();
    app.ui.tool = tool;
    app.sync_views();
    right_click(app, 20.0, 20.0);
    let menu = app.ui.canvas_tool_menu.as_ref().expect("the secondary click opened a tool menu");
    assert_eq!((menu.tool, &menu.kind, menu.has_selection), (tool, &MenuKind::Tool, true));
}

/// Opens the menu after `setup` and checks each decided row: greyed when measured greyed,
/// otherwise as the menu bar has it (Last Filter follows its filter's own rule there).
fn check(name: &str, greyed: &[&str], setup: impl Fn(&mut PhotocraftApp, LayerId)) {
    for tool in [Tool::RectMarquee, Tool::Lasso] {
        let (mut app, pixels) = document();
        setup(&mut app, pixels);
        open_menu(&mut app, tool);
        let menu = app.ui.canvas_tool_menu.as_ref().unwrap();
        for command in ROWS {
            let shown = entry_enabled(&app, menu, command);
            if greyed.contains(&command) {
                assert!(!shown, "{name} {tool:?}: {command} is greyed");
            } else {
                assert_eq!(shown, crate::menus::is_enabled(&app, command), "{name} {tool:?}: {command} keeps its menu-bar rule");
            }
        }
    }
}

fn with(rows: &[&'static str], fills: bool) -> Vec<&'static str> {
    rows.iter().copied().chain(FILLS.iter().copied().filter(|_| fills)).collect()
}

#[test]
fn a_pixel_layer_and_the_background_grey_nothing_this_rule_decides() {
    check("pixels", &[], |_, _| {});
    check("background", &[], |app, _| {
        app.run("layer.select", json!({"layer": "Background"})).unwrap();
    });
    check("lock position", &[], |app, _| {
        app.run("layer.lockLayers", json!({"position": true})).unwrap();
    });
    // The baseline keeps these rows live, so a greyed row in the cases below is this rule's doing.
    let (mut app, _) = document();
    open_menu(&mut app, Tool::RectMarquee);
    let menu = app.ui.canvas_tool_menu.as_ref().unwrap();
    for command in ROWS {
        assert!(entry_enabled(&app, menu, command), "pixels: {command}");
    }
}

#[test]
fn type_smart_object_and_group_layers_grey_what_cannot_edit_them() {
    check("type", &with(&["edit.freeTransform"], true), |app, _| {
        app.run("type.create", json!({"text": "Hello", "size": 14, "x": 1, "y": 22})).unwrap();
    });
    check("smart object", &with(&["edit.freeTransform"], true), |app, _| {
        app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    });
    check("group", &with(&["filter.lastFilter"], true), |app, _| {
        app.run("layer.groupLayers", json!({})).unwrap();
    });
    check("levels", &["layer.new.layerViaCut", "edit.contentAwareFill", "edit.deleteAndFillSelection"], |app, _| {
        app.run("layer.newAdjustmentLayer.levels", json!({})).unwrap();
    });
}

#[test]
fn hidden_locked_and_masked_layers_grey_the_measured_rows() {
    check(
        "hidden",
        &["select.selectAndMask", "edit.freeTransform", "edit.fill", "edit.stroke", "edit.contentAwareFill", "filter.lastFilter"],
        |app, pixels| {
            app.run("layer.hideLayers", json!({"layer": pixels.0})).unwrap();
        },
    );
    for lock in ["all", "pixels"] {
        check(lock, &["edit.freeTransform", "edit.deleteAndFillSelection", "filter.lastFilter"], |app, _| {
            app.run("layer.lockLayers", json!({lock: true})).unwrap();
        });
    }
    check("mask", &["layer.new.layerViaCut", "edit.deleteAndFillSelection"], |app, _| {
        app.run("layer.layerMask.revealAll", json!({})).unwrap();
        app.run("channel.target", json!({"channel": "mask"})).unwrap();
    });
}

#[test]
fn a_targeted_mask_on_type_or_a_smart_object_keeps_fill_which_fills_the_mask() {
    // Not measured: Fill keeps its menu-bar rule, as it fills the mask there; the rows the engine
    // refuses on these layers (Stroke, Content-Aware Fill, Free Transform) stay greyed.
    let greyed: Vec<_> = with(&["edit.freeTransform"], true).into_iter().filter(|c| *c != "edit.fill").collect();
    for (name, make) in [("type", "type.create"), ("smart object", "layer.smartObjects.convertToSmartObject")] {
        check(name, &greyed, |app, _| {
            let p = if make == "type.create" { json!({"text": "Hello", "size": 14, "x": 1, "y": 22}) } else { json!({}) };
            app.run(make, p).unwrap();
            app.run("layer.layerMask.revealAll", json!({})).unwrap();
            app.run("channel.target", json!({"channel": "mask"})).unwrap();
            assert!(crate::menus::is_enabled(app, "edit.fill"), "{name}: the menu bar's Fill fills the mask");
        });
    }
}

#[test]
fn several_layers_or_none_grey_the_rows_that_need_one_target() {
    check("two layers", &with(&["select.selectAndMask", "filter.lastFilter"], true), |app, pixels| {
        app.run("type.create", json!({"text": "Hello", "size": 14, "x": 1, "y": 22})).unwrap();
        app.run("layer.select", json!({"layer": pixels.0, "mode": "add"})).unwrap();
    });
    check("no layer", &with(&["select.selectAndMask", "layer.new.layerViaCopy", "edit.freeTransform", "filter.lastFilter"], true), |app, _| {
        app.run("select.deselectLayers", json!({})).unwrap();
    });
}

#[test]
fn combined_states_grey_every_row_any_of_their_states_greys() {
    const HIDDEN: [&str; 6] = ["select.selectAndMask", "edit.freeTransform", "edit.fill", "edit.stroke", "edit.contentAwareFill", "filter.lastFilter"];
    check("hidden type", &with(&HIDDEN, true), |app, _| {
        app.run("type.create", json!({"text": "Hello", "size": 14, "x": 1, "y": 22})).unwrap();
        let text = app.session.active().unwrap().active_layer.unwrap();
        app.run("layer.hideLayers", json!({"layer": text.0})).unwrap();
    });
    check("locked smart object", &with(&["edit.freeTransform", "filter.lastFilter"], true), |app, _| {
        app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
        app.run("layer.lockLayers", json!({"all": true})).unwrap();
    });
    check("hidden pixels with the mask targeted", &with(&HIDDEN, true), |app, pixels| {
        app.run("layer.layerMask.revealAll", json!({})).unwrap();
        app.run("channel.target", json!({"channel": "mask"})).unwrap();
        app.run("layer.hideLayers", json!({"layer": pixels.0})).unwrap();
    });
}
