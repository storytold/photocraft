//! #27740: a plain right-click with the Move tool lists the layers under the pointer, a
//! separator and Isolate Layers.

use craft::keymap::Mods;
use craft::ui::canvas::ContextSource;
use egui::Modifiers;
use serde_json::json;

use super::ISOLATE;
use crate::{PhotocraftApp, canvas::testing, canvas_tool_menu, state::Tool};

const HIT: [f64; 2] = [30.0, 25.0];

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 100, "height": 80, "background": "white"})).unwrap();
    app.run("layer.new.layer", json!({"name": "Red"})).unwrap();
    app.run("select.rect", json!({"x": 10, "y": 10, "width": 50, "height": 40})).unwrap();
    app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app.ui.tool = Tool::Move;
    app.sync_views();
    app
}

fn rows(app: &PhotocraftApp) -> Vec<craft::ui::contract::Entry<String>> {
    let menu = app.ui.canvas_tool_menu.as_ref().expect("the layer picker opens");
    assert!(matches!(menu.kind, canvas_tool_menu::MenuKind::Layers { .. }));
    canvas_tool_menu::entries(app, menu)
}

#[test]
fn move_right_click_ends_with_isolate_layers_and_runs_it() {
    let mut app = app();
    let history = app.session.active().unwrap().history.past_len();
    testing::secondary_click(&mut app, HIT, Modifiers::NONE);
    let items = rows(&app);
    assert_eq!(items.len(), 4);
    assert_eq!(items[0].label().as_str(), "Red");
    assert_eq!(items[1].label().as_str(), "Background");
    assert!(items[2].is_separator());
    assert_eq!(items[3].label().as_str(), "Isolate Layers");
    assert_eq!(app.session.active().unwrap().history.past_len(), history, "opening the menu adds no history step");
    let command = items[3].value().unwrap();
    assert_eq!(command, ISOLATE);
    let ctx = app.ctx().clone();
    canvas_tool_menu::choose(&mut app, &ctx, command);
    assert!(app.ui.canvas_tool_menu.is_none());
    let doc = app.session.active().unwrap();
    assert!(!doc.isolated_layers.is_empty());
    assert_eq!(doc.isolated_layers, doc.selected_layers());
}

#[test]
fn move_right_click_with_ctrl_or_shift_keeps_the_plain_list() {
    for mods in [Modifiers::COMMAND, Modifiers::SHIFT] {
        let mut app = app();
        testing::secondary_click(&mut app, HIT, mods);
        let items = rows(&app);
        assert_eq!(items.len(), 2, "{mods:?}");
        assert!(items.iter().all(|item| item.value().is_none_or(|id| id != ISOLATE)), "{mods:?}");
    }
}

/// A macOS Control-click arrives with only `ctrl` set: the same gesture as a plain right-click.
#[test]
fn move_macos_control_click_ends_with_isolate_layers() {
    let mut app = app();
    let mods = Mods { ctrl: true, ..Mods::NONE };
    let popup = crate::paint_mouse::context_popup(&mut app, Tool::Move, mods, HIT, ContextSource::Pointer);
    assert!(matches!(popup, Some(crate::paint_mouse::ContextPopup::Menu(canvas_tool_menu::MenuKind::Layers { isolate: true, .. }))));
}
