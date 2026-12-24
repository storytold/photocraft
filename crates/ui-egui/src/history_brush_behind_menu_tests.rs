//! #12849: the History Brush's Mode lists (options bar and Shift+right-click) have Behind right
//! after Dissolve and no Clear; greyed on the Background, enabled on a pixel layer. Picking it
//! sends `"mode":"Behind"` with the stroke; another mode leaves it.

use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::BlendMode;
use serde_json::json;

use super::{Item, choose, current, enabled, engine_call, items};
use crate::PhotocraftApp;
use crate::state::Tool;

fn app(layer: bool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 64, "background": "white"})).unwrap();
    if layer {
        app.run("layer.new.layer", json!({})).unwrap();
    }
    app.ui.tool = Tool::HistoryBrush;
    crate::paint_mouse::sync_tool_brush(&mut app);
    app
}

#[test]
fn the_shift_right_click_list_has_behind_after_dissolve_and_no_clear() {
    let list = items(Tool::HistoryBrush);
    let dissolve = list.iter().position(|i| *i == Item::Blend(BlendMode::Dissolve)).unwrap();
    assert_eq!(list.get(dissolve + 1), Some(&Item::Behind));
    assert!(!list.contains(&Item::Clear));
    assert!(!enabled(&app(false), Item::Behind), "greyed on the Background");
    assert!(enabled(&app(true), Item::Behind), "enabled on a pixel layer");
}

#[test]
fn choosing_behind_sets_the_tools_brush_and_the_stroke_mode() {
    let mut app = app(true);
    assert_eq!(engine_call(&app, Tool::HistoryBrush, Item::Behind), Some(("tools.setBrush", json!({"brush": {"mode": "Normal", "behind": true}}))));
    choose(&mut app, Item::Behind);
    assert!(app.session.tools.brush.behind);
    assert_eq!(current(&app, Tool::HistoryBrush), Some(Item::Behind));
    assert_eq!(crate::retouch_ui::history_brush_params(&app)["mode"], "Behind");
    choose(&mut app, Item::Blend(BlendMode::Darken));
    assert!(!app.session.tools.brush.behind, "another mode leaves Behind");
    assert_eq!(current(&app, Tool::HistoryBrush), Some(Item::Blend(BlendMode::Darken)));
    assert_eq!(crate::retouch_ui::history_brush_params(&app)["mode"], "Darken");
    // The Eraser's Erase to History never sends Behind.
    choose(&mut app, Item::Behind);
    app.ui.tool = Tool::Eraser;
    crate::paint_mouse::sync_tool_brush(&mut app);
    assert_ne!(crate::retouch_ui::history_brush_params(&app)["mode"], "Behind");
}

/// A first History Brush starts in Normal even after a Behind Brush (CodeRabbit on #22020): Behind is
/// each tool's own, and a History Brush Behind survives a trip to another tool.
#[test]
fn a_first_history_brush_does_not_inherit_the_brushs_behind() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 64, "background": "white"})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.ui.tool = Tool::Brush;
    crate::paint_mouse::sync_tool_brush(&mut app);
    choose(&mut app, Item::Behind);
    assert!(app.session.tools.brush.behind, "the Brush is in Behind");
    app.ui.tool = Tool::HistoryBrush;
    crate::paint_mouse::sync_tool_brush(&mut app);
    assert!(!app.session.tools.brush.behind, "a first History Brush starts in Normal");
    assert_eq!(current(&app, Tool::HistoryBrush), Some(Item::Blend(BlendMode::Normal)));
    assert_eq!(crate::retouch_ui::history_brush_params(&app)["mode"], "Normal");
    // The History Brush's own Behind is kept across tool changes.
    choose(&mut app, Item::Behind);
    app.ui.tool = Tool::Brush;
    crate::paint_mouse::sync_tool_brush(&mut app);
    app.ui.tool = Tool::HistoryBrush;
    crate::paint_mouse::sync_tool_brush(&mut app);
    assert!(app.session.tools.brush.behind, "kept with the History Brush");
    assert_eq!(crate::retouch_ui::history_brush_params(&app)["mode"], "Behind");
}

#[test]
fn the_options_bar_mode_dropdown_greys_behind_on_the_background_only() {
    let mut h = crate::options_bar_mode_wheel_tests::harness(Tool::HistoryBrush);
    h.get_by_role_and_label(Role::ComboBox, "Mode").click();
    h.run_steps(2);
    assert!(h.get_by_label("Behind").accesskit_node().is_disabled(), "greyed on the Background");
    assert!(h.query_by_label("Clear").is_none());
    h.key_press(egui::Key::Escape);
    h.run_steps(2);

    h.state_mut().run("layer.new.layer", json!({})).unwrap();
    h.run_steps(3);
    h.get_by_role_and_label(Role::ComboBox, "Mode").click();
    h.run_steps(2);
    assert!(!h.get_by_label("Behind").accesskit_node().is_disabled(), "enabled on a pixel layer");
    h.get_by_label("Behind").click();
    h.run_steps(3);
    assert!(h.state().session.tools.brush.behind);
    assert_eq!(h.get_by_role_and_label(Role::ComboBox, "Mode").accesskit_node().value().as_deref(), Some("Behind"));
}
