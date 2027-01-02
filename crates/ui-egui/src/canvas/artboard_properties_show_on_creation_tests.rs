//! #31433: the plus button can bring an open Properties tab forward.
use craft::behavior::dock::Action;
use craft::draw::ui::add_beside::AddSide;
use craft::ui::menu::PanelRow;
use craft::ui::runtime::commands::{CommandRef, CommandState};
use photocraft_engine::prefs::SavedPrefsExt;
use serde_json::json;

use crate::PhotocraftApp;
use crate::artboard_tool::{self, SHOW_PROPERTIES};
use crate::panel_docking::{apply, is_front, show_panel};
use crate::panels::registry;

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width":400,"height":300})).unwrap();
    app.run("layer.new.artboard", json!({"rect":[20,30,100,50]})).unwrap();
    show_panel(&mut app, "adjustments", Some(true)).unwrap();
    assert!(is_front(&app, "adjustments") && !is_front(&app, "properties"));
    app
}

fn plus(app: &mut PhotocraftApp) {
    let boards = artboard_tool::items(app);
    let tool = &mut app.canvas_tools.artboard;
    tool.items(&boards.items).selected(&boards.selected).add_beside(AddSide::Right, false);
    let events = tool.take_events();
    artboard_tool::apply(app, events);
    assert_eq!(artboard_tool::items(app).items.len(), boards.items.len() + 1);
}

fn check_option(app: &PhotocraftApp, on: bool) {
    let panel = registry::entry("properties").unwrap();
    let command = CommandRef::new(SHOW_PROPERTIES);
    assert!(matches!((panel.rows)(app).as_slice(), [PanelRow::Command(row)] if row == &command));
    let states = (panel.states)(app, panel.id);
    let state = states.iter().find(|(row, _)| row == &command).unwrap();
    assert_eq!(state.1, CommandState::new().checked(on).title("Show on Artboard Creation"));
}

#[test]
fn the_checked_option_changes_tabs_and_the_saved_choice_survives_a_restart() {
    let mut first = app();
    check_option(&first, true);
    plus(&mut first);
    assert!(is_front(&first, "properties"));
    let ctx = first.ctx().clone();
    assert!(registry::run_fired(&mut first, &ctx, &CommandRef::new(SHOW_PROPERTIES)));
    check_option(&first, false);
    let saved = serde_json::from_str(&first.session.prefs_to_json()).unwrap();
    let mut next = app();
    next.session.prefs.edit(|prefs| *prefs = saved);
    check_option(&next, false);
    plus(&mut next);
    assert!(is_front(&next, "adjustments"));
}

#[test]
fn plus_neither_opens_nor_expands_properties() {
    let mut closed = app();
    show_panel(&mut closed, "properties", Some(false)).unwrap();
    plus(&mut closed);
    assert!(!crate::panel_docking::is_shown(&closed, "properties"));
    for action in [Action::set_minimized("properties".to_owned(), true), Action::set_iconic("properties".to_owned(), true)] {
        let mut app = app();
        apply(&mut app, vec![action]).unwrap();
        plus(&mut app);
        assert!(!is_front(&app, "properties"));
        assert!(!crate::panel_docking::window_menu_checked(&app, "properties"));
    }
}
