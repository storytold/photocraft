//! #29709: the selected guide is the guide itself, not whichever guide is at its place. Moved onto another guide, with
//! Edit Selected Guides or by dragging, it stays selected, keeps its own colour, and is still the one selected after
//! Undo and Redo of the move.

use egui::Modifiers;
use serde_json::json;

use super::*;
use crate::canvas::{ToolEvent, tool_event};
use crate::state::Tool;

const CYAN: [u8; 3] = [0x4a, 0xff, 0xff];
const LIGHT_RED: [u8; 3] = [0xff, 0x33, 0x33];

/// A 200 × 100 document with the Move tool, a cyan vertical guide at 50 and a light red one at 150.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 100})).unwrap();
    app.sync_views();
    app.ui.tool = Tool::Move;
    app.run("view.newGuide", json!({"orientation": "vertical", "position": 50, "color": "cyan"})).unwrap();
    app.run("view.newGuide", json!({"orientation": "vertical", "position": 150, "color": "lightRed"})).unwrap();
    app
}

fn vertical(app: &PhotocraftApp) -> Vec<f64> {
    app.session.active().unwrap().doc.guides.vertical.clone()
}

/// The colours of the guides at 50 and 150.
fn colours(app: &PhotocraftApp) -> (Option<[u8; 3]>, Option<[u8; 3]>) {
    let g = &app.session.active().unwrap().doc.guides;
    (g.color(true, 50.0), g.color(true, 150.0))
}

#[test]
fn a_guide_edited_onto_another_stays_selected_through_undo_and_redo() {
    let mut app = app();
    select(&mut app, true, 1);
    // Edit Selected Guides' OK, as `new_guide_ui::confirm_edit` runs it: the edit, then the edited guide selected.
    app.run("view.editGuide", json!({"orientation": "vertical", "index": 1, "position": 50})).unwrap();
    select(&mut app, true, 1);
    assert_eq!(vertical(&app), vec![50.0, 50.0]);
    assert_eq!(selected(&app), Some((true, 1)));
    app.session.undo();
    assert_eq!((vertical(&app), colours(&app)), (vec![50.0, 150.0], (Some(CYAN), Some(LIGHT_RED))));
    assert_eq!(selected(&app), Some((true, 1)), "the moved guide, back at 150, not the one that was always at 50");
    app.session.redo();
    assert_eq!(selected(&app), Some((true, 1)));
}

#[test]
fn a_guide_dragged_onto_another_keeps_its_colour_and_stays_selected() {
    let mut app = app();
    tool_event(&mut app, ToolEvent::Down { x: 150.0, y: 70.0, pressure: 1.0 }, Modifiers::NONE);
    tool_event(&mut app, ToolEvent::Move { x: 100.0, y: 70.0, pressure: 1.0 }, Modifiers::NONE);
    tool_event(&mut app, ToolEvent::Move { x: 50.0, y: 70.0, pressure: 1.0 }, Modifiers::NONE);
    tool_event(&mut app, ToolEvent::Up { x: 50.0, y: 70.0 }, Modifiers::NONE);
    assert_eq!(vertical(&app), vec![50.0, 50.0]);
    assert_eq!(selected(&app), Some((true, 1)), "the dragged guide, not the one it landed on");
    // And away again: both keep their colours.
    app.run("view.moveGuide", json!({"orientation": "vertical", "index": 1, "position": 150})).unwrap();
    assert_eq!(colours(&app), (Some(CYAN), Some(LIGHT_RED)));
    app.session.undo();
    app.session.undo();
    assert_eq!((vertical(&app), colours(&app)), (vec![50.0, 150.0], (Some(CYAN), Some(LIGHT_RED))));
    assert_eq!(selected(&app), Some((true, 1)));
}

#[test]
fn a_guide_deleted_before_the_selected_one_does_not_move_the_selection_onto_its_neighbour() {
    let mut app = app();
    app.run("view.newGuide", json!({"orientation": "vertical", "position": 100})).unwrap();
    select(&mut app, true, 1);
    app.run("view.deleteGuide", json!({"orientation": "vertical", "index": 0})).unwrap();
    assert_eq!(selected(&app), Some((true, 0)), "the guide at 150, now first");
    app.session.undo();
    assert_eq!(selected(&app), Some((true, 1)));
}

#[test]
fn a_guide_deleted_before_the_selected_one_at_a_shared_place_leaves_the_same_guide_selected() {
    let mut app = app();
    // Guides at 50, 150 and 150: the first of the two at 150 is selected.
    app.run("view.newGuide", json!({"orientation": "vertical", "position": 150, "color": "green"})).unwrap();
    select(&mut app, true, 1);
    app.run("view.deleteGuide", json!({"orientation": "vertical", "index": 0})).unwrap();
    assert_eq!(selected(&app), Some((true, 0)), "the light red guide, now first, not the green one after it");
}
