//! #30843: the History names of View › Guides › Clear Guides and Clear Selected Guides. The Delete key keeps its own.

use egui::{Key, Modifiers};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::canvas::{ToolEvent, testing, tool_event};

/// A document with a vertical guide at 50, selected by a click, and a horizontal one at 30.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 100})).unwrap();
    app.sync_views();
    app.ui.tool = crate::state::Tool::Move;
    app.run("view.newGuide", json!({"orientation": "vertical", "position": 50})).unwrap();
    app.run("view.newGuide", json!({"orientation": "horizontal", "position": 30})).unwrap();
    // A real click: the Delete key goes to the guide only then.
    tool_event(&mut app, ToolEvent::Down { x: 50.0, y: 70.0, pressure: 1.0 }, Modifiers::NONE);
    tool_event(&mut app, ToolEvent::Up { x: 50.0, y: 70.0 }, Modifiers::NONE);
    assert_eq!(super::selected(&app), Some((true, 0)));
    app
}

fn guide_count(app: &PhotocraftApp) -> usize {
    let guides = &app.session.active().unwrap().doc.guides;
    guides.vertical.len() + guides.horizontal.len()
}

/// Runs `delete`, which adds one step and leaves `left` guides, and returns the step's name. One undo takes it back.
fn step(delete: impl FnOnce(&mut PhotocraftApp), left: usize) -> String {
    let mut app = app();
    let (guides, steps) = (guide_count(&app), app.session.active().unwrap().history.past_len());
    delete(&mut app);
    assert_eq!(guide_count(&app), left);
    let history = &app.session.active().unwrap().history;
    assert_eq!(history.past_len(), steps + 1, "one step");
    let name = history.undo_label().unwrap().to_owned();
    app.session.undo();
    assert_eq!(guide_count(&app), guides, "one undo brings the guides back");
    name
}

fn choose(command: &'static str) -> impl FnOnce(&mut PhotocraftApp) {
    move |app| {
        let ctx = app.ctx().clone();
        assert_eq!(crate::menus::invoke(app, &ctx, command, json!({})), Ok(Value::Null), "{command}");
    }
}

#[test]
fn the_menu_commands_name_their_steps() {
    assert_eq!(step(choose("view.clearGuides"), 0), "Clear All Guides");
    assert_eq!(step(choose("view.clearSelectedGuides"), 1), "Clear Selected Guides");
}

/// Opens the guide's right-click menu.
fn open_guide_menu(app: &mut PhotocraftApp) {
    let kind = crate::canvas_tool_menu::MenuKind::Guide;
    assert!(crate::canvas_tool_menu::open(app, crate::state::Tool::Move, kind, egui::pos2(10.0, 10.0), [50.0, 70.0], None));
}

#[test]
fn the_guide_menu_names_its_clear_selected_guides_step() {
    let mut app = app();
    open_guide_menu(&mut app);
    let menu = app.ui.canvas_tool_menu.clone().unwrap();
    let (command, params) = crate::canvas_tool_menu::engine_call(&app, &menu, crate::canvas_tool_menu::GUIDE_CLEAR);
    assert_eq!(command, "view.deleteGuide");
    assert_eq!(params, json!({"orientation": "vertical", "index": 0, "selected": true}));
    let name = step(
        |app| {
            open_guide_menu(app);
            let ctx = app.ctx().clone();
            crate::canvas_tool_menu::choose(app, &ctx, crate::canvas_tool_menu::GUIDE_CLEAR);
        },
        1,
    );
    assert_eq!(name, "Clear Selected Guides");
}

#[test]
fn the_delete_key_keeps_its_step_name() {
    assert_eq!(step(|app| testing::key(app, Key::Delete, Modifiers::NONE), 1), "Delete Guide");
}
