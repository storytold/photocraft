//! #27745: a right-click inside the active shape layer with the Horizontal Type tool opens the
//! type layer menu, with only the two text searches enabled.

use super::{ContextPopup, context_popup};
use craft::keymap::Mods;
use craft::ui::canvas::ContextSource;
use egui::pos2;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas_tool_menu::{MenuKind, TYPE_LAYER_MENU, available, close_stale, entry_enabled, open_at, rows};
use crate::state::Tool;

/// A 200 px document whose active layer is a black rectangle shape over (100,20)-(180,60).
fn app_with_shape() -> (Box<PhotocraftApp>, u64) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 200})).unwrap();
    let id = app.run("shape.create", json!({"kind": "rect", "rect": [100, 20, 80, 40], "fill": "#000000"})).unwrap()["layer"].as_u64().unwrap();
    app.ui.tool = Tool::Type;
    (app, id)
}

fn popup(app: &mut PhotocraftApp, tool: Tool, doc: [f64; 2]) -> Option<ContextPopup> {
    context_popup(app, tool, Mods::NONE, doc, ContextSource::Pointer)
}

fn is_type_menu(popup: Option<ContextPopup>) -> bool {
    matches!(popup, Some(ContextPopup::Menu(MenuKind::TypeLayer { .. })))
}

#[test]
fn right_click_inside_the_active_shape_opens_the_type_menu_with_only_the_searches_live() {
    let (mut app, id) = app_with_shape();
    let history = app.session.active().unwrap().history.entries().len();
    assert!(is_type_menu(popup(&mut app, Tool::Type, [140.0, 40.0])));
    assert!(open_at(&mut app, Tool::Type, Mods::NONE, pos2(10.0, 10.0), [140.0, 40.0], None));
    let menu = app.ui.canvas_tool_menu.clone().unwrap();
    assert_eq!(rows(&menu), TYPE_LAYER_MENU);
    let live: Vec<&str> = rows(&menu).iter().flatten().map(|(_, c)| *c).filter(|c| entry_enabled(&app, &menu, c)).collect();
    assert_eq!(live, ["edit.checkSpelling", "edit.findAndReplaceText"]);
    // The menu stays open on the shape and its searches can be chosen.
    close_stale(&mut app);
    assert!(app.ui.canvas_tool_menu.is_some());
    assert!(available(&app, &menu, "edit.findAndReplaceText"));
    assert!(app.ui.text_edit.is_none());
    let st = app.session.active().unwrap();
    assert_eq!(st.active_layer.map(|l| l.0), Some(id));
    assert_eq!(st.history.entries().len(), history);
}

#[test]
fn other_places_and_tools_keep_their_menu() {
    let (mut app, id) = app_with_shape();
    assert!(!is_type_menu(popup(&mut app, Tool::Type, [20.0, 150.0])), "outside the shape");
    assert!(!is_type_menu(popup(&mut app, Tool::VerticalType, [140.0, 40.0])), "Vertical Type");
    app.run("type.create", json!({"text": "Hi", "size": 14, "x": 10, "y": 150})).unwrap();
    app.run("layer.select", json!({"layer": id})).unwrap();
    assert!(!is_type_menu(popup(&mut app, Tool::Type, [140.0, 40.0])), "the document has text");
}
