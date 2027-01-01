//! #30846: with the Move tool, Alt+Shift+click (and Ctrl+Alt+Shift+click) adds a guide to the guide selection, so
//! several guides can be selected, cleared in one step, and one of them dragged. Clicks are real pointer presses.

use egui::{Key, Modifiers};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::canvas::{ToolEvent, testing, tool_event};
use crate::guide_select::{selected, selected_all};
use crate::state::Tool;

const ALT_SHIFT: Modifiers = Modifiers { alt: true, shift: true, ..Modifiers::NONE };
const V500: (bool, usize) = (true, 0);
const V200: (bool, usize) = (true, 1);
const H300: (bool, usize) = (false, 0);

/// A 1000 × 800 document with the Move tool, guides V500, H300 and V200, and V500 selected by a click.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 1000, "height": 800})).unwrap();
    app.sync_views();
    app.ui.tool = Tool::Move;
    app.run("view.newGuide", json!({"orientation": "vertical", "position": 500})).unwrap();
    app.run("view.newGuide", json!({"orientation": "horizontal", "position": 300})).unwrap();
    app.run("view.newGuide", json!({"orientation": "vertical", "position": 200})).unwrap();
    click(&mut app, 500.0, 600.0, Modifiers::NONE);
    assert_eq!(selected_all(&app), vec![V500]);
    app
}

fn click(app: &mut PhotocraftApp, x: f64, y: f64, mods: Modifiers) {
    tool_event(app, ToolEvent::Down { x, y, pressure: 1.0 }, mods);
    tool_event(app, ToolEvent::Up { x, y }, mods);
}

fn guides(app: &PhotocraftApp) -> (Vec<f64>, Vec<f64>) {
    let g = &app.session.active().unwrap().doc.guides;
    (g.vertical.clone(), g.horizontal.clone())
}

fn steps(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

fn unchanged() -> (Vec<f64>, Vec<f64>) {
    (vec![500.0, 200.0], vec![300.0])
}

#[test]
fn alt_shift_click_adds_a_guide_and_changes_none() {
    for mods in [ALT_SHIFT, ALT_SHIFT | Modifiers::COMMAND] {
        let mut app = app();
        let before = steps(&app);
        click(&mut app, 200.0, 600.0, mods);
        assert_eq!(selected_all(&app), vec![V500, V200], "{mods:?} adds V200");
        assert_eq!(guides(&app), unchanged(), "{mods:?} turns no guide");
        assert_eq!(steps(&app), before, "{mods:?} adds no history step");
        // Again on a guide that is already selected: it stays selected, and so does the other.
        click(&mut app, 200.0, 600.0, mods);
        assert_eq!(selected_all(&app), vec![V500, V200], "{mods:?} on a selected guide keeps it");
        click(&mut app, 500.0, 600.0, mods);
        assert_eq!(selected_all(&app), vec![V500, V200], "{mods:?} on the first-selected guide keeps both");
        assert_eq!((guides(&app), steps(&app)), (unchanged(), before));
    }
}

#[test]
fn vertical_and_horizontal_guides_are_selected_together() {
    let mut app = app();
    click(&mut app, 800.0, 300.0, ALT_SHIFT);
    click(&mut app, 200.0, 600.0, ALT_SHIFT);
    assert_eq!(selected_all(&app), vec![V500, H300, V200]);
    assert_eq!(selected(&app), Some(V500), "the one-guide readers see the first-selected guide");
}

#[test]
fn a_plain_shift_or_ctrl_click_selects_only_that_guide() {
    for mods in [Modifiers::NONE, Modifiers::SHIFT, Modifiers::COMMAND, Modifiers::COMMAND | Modifiers::SHIFT] {
        let mut app = app();
        click(&mut app, 800.0, 300.0, ALT_SHIFT);
        click(&mut app, 200.0, 600.0, mods);
        assert_eq!(selected_all(&app), vec![V200], "{mods:?}");
        assert_eq!(guides(&app), unchanged(), "{mods:?}");
    }
}

#[test]
fn a_plain_click_on_one_of_several_selects_only_it() {
    let mut app = app();
    click(&mut app, 200.0, 600.0, ALT_SHIFT);
    click(&mut app, 500.0, 600.0, Modifiers::NONE);
    assert_eq!(selected_all(&app), vec![V500]);
}

#[test]
fn alt_click_still_turns_the_guide() {
    let mut app = app();
    click(&mut app, 800.0, 300.0, ALT_SHIFT);
    click(&mut app, 200.0, 600.0, Modifiers::ALT);
    assert_eq!(guides(&app), (vec![500.0], vec![300.0, 200.0]), "V200 turns into H200");
    assert_eq!(selected_all(&app), vec![(false, 1)], "only the turned guide is selected");
}

#[test]
fn clear_selected_guides_removes_all_in_one_step() {
    let mut app = app();
    click(&mut app, 800.0, 300.0, ALT_SHIFT);
    click(&mut app, 200.0, 600.0, ALT_SHIFT);
    let before = steps(&app);
    let ctx = app.ctx().clone();
    assert!(crate::menus::is_enabled(&app, "view.clearSelectedGuides"));
    assert_eq!(crate::menus::invoke(&mut app, &ctx, "view.clearSelectedGuides", json!({})), Ok(Value::Null));
    assert_eq!(guides(&app), (vec![], vec![]));
    let history = &app.session.active().unwrap().history;
    assert_eq!((history.past_len(), history.undo_label()), (before + 1, Some("Clear Selected Guides")));
    assert_eq!(selected_all(&app), vec![]);
    app.session.undo();
    assert_eq!(guides(&app), unchanged(), "one undo brings all three back");
}

#[test]
fn clear_selected_guides_keeps_the_guides_not_selected() {
    let mut app = app();
    click(&mut app, 200.0, 600.0, ALT_SHIFT);
    // The guide menu's call, which the automation policy sees, names both.
    let kind = crate::canvas_tool_menu::MenuKind::Guide;
    assert!(crate::canvas_tool_menu::open(&mut app, Tool::Move, kind, egui::pos2(10.0, 10.0), [200.0, 600.0], None));
    let menu = app.ui.canvas_tool_menu.clone().unwrap();
    let (command, params) = crate::canvas_tool_menu::engine_call(&app, &menu, crate::canvas_tool_menu::GUIDE_CLEAR);
    let both = json!({"guides": [{"orientation": "vertical", "index": 0}, {"orientation": "vertical", "index": 1}], "selected": true});
    assert_eq!((command.as_str(), &params), ("view.deleteGuide", &both));
    let ctx = app.ctx().clone();
    crate::canvas_tool_menu::choose(&mut app, &ctx, crate::canvas_tool_menu::GUIDE_CLEAR);
    assert_eq!(guides(&app), (vec![], vec![300.0]));
}

#[test]
fn dragging_one_of_several_moves_only_it_and_selects_none() {
    let mut app = app();
    click(&mut app, 200.0, 600.0, ALT_SHIFT);
    tool_event(&mut app, ToolEvent::Down { x: 200.0, y: 600.0, pressure: 1.0 }, Modifiers::NONE);
    assert_eq!(selected_all(&app), vec![V500, V200], "the press keeps both selected");
    for x in [220.0, 240.0, 250.0] {
        tool_event(&mut app, ToolEvent::Move { x, y: 600.0, pressure: 1.0 }, Modifiers::NONE);
    }
    tool_event(&mut app, ToolEvent::Up { x: 250.0, y: 600.0 }, Modifiers::NONE);
    assert_eq!(guides(&app), (vec![500.0, 250.0], vec![300.0]), "only V200 moves");
    assert_eq!(selected_all(&app), vec![], "no guide is selected afterwards");
}

#[test]
fn dragging_the_only_selected_guide_keeps_it_selected() {
    let mut app = app();
    tool_event(&mut app, ToolEvent::Down { x: 500.0, y: 600.0, pressure: 1.0 }, Modifiers::NONE);
    for x in [520.0, 540.0, 550.0] {
        tool_event(&mut app, ToolEvent::Move { x, y: 600.0, pressure: 1.0 }, Modifiers::NONE);
    }
    tool_event(&mut app, ToolEvent::Up { x: 550.0, y: 600.0 }, Modifiers::NONE);
    assert_eq!(guides(&app), (vec![550.0, 200.0], vec![300.0]));
    assert_eq!(selected_all(&app), vec![V500], "as before #30846");
}

#[test]
fn an_alt_shift_drag_from_the_canvas_selects_none() {
    let mut app = app();
    tool_event(&mut app, ToolEvent::Down { x: 100.0, y: 700.0, pressure: 1.0 }, ALT_SHIFT);
    for x in [200.0, 400.0, 600.0] {
        tool_event(&mut app, ToolEvent::Move { x, y: 700.0, pressure: 1.0 }, ALT_SHIFT);
    }
    tool_event(&mut app, ToolEvent::Up { x: 600.0, y: 700.0 }, ALT_SHIFT);
    assert_eq!(selected_all(&app), vec![]);
}

#[test]
fn edit_selected_guides_takes_one_guide_only() {
    let mut app = app();
    assert!(crate::menus::is_enabled(&app, "view.editSelectedGuides"));
    click(&mut app, 200.0, 600.0, ALT_SHIFT);
    assert!(!crate::menus::is_enabled(&app, "view.editSelectedGuides"), "greyed with several until #29712");
    assert!(crate::menus::is_enabled(&app, "view.clearSelectedGuides"));
    assert!(crate::new_guide_ui::open_edit(&mut app).is_err(), "refused with several selected");
    assert_eq!(guides(&app), unchanged());
    let kind = crate::canvas_tool_menu::MenuKind::Guide;
    assert!(crate::canvas_tool_menu::open(&mut app, Tool::Move, kind, egui::pos2(10.0, 10.0), [200.0, 600.0], None));
    let menu = app.ui.canvas_tool_menu.clone().unwrap();
    assert!(!crate::canvas_tool_menu::entry_enabled(&app, &menu, crate::canvas_tool_menu::GUIDE_EDIT));
    assert!(crate::canvas_tool_menu::entry_enabled(&app, &menu, crate::canvas_tool_menu::GUIDE_CLEAR));
}

/// Not measured: the Delete key keeps today's behaviour and removes the first-selected guide only.
#[test]
fn the_delete_key_with_several_removes_the_first_selected_guide() {
    let mut app = app();
    click(&mut app, 200.0, 600.0, ALT_SHIFT);
    testing::key(&mut app, Key::Delete, Modifiers::NONE);
    assert_eq!(guides(&app), (vec![200.0], vec![300.0]));
    assert_eq!(selected_all(&app), vec![]);
}

#[test]
fn delete_guide_with_a_bad_guides_list_is_an_error_and_changes_nothing() {
    let mut app = app();
    let before = steps(&app);
    let bad = [
        json!({"guides": []}),
        json!({"guides": "vertical"}),
        json!({"guides": [{"orientation": "vertical", "index": 0}, {"orientation": "vertical", "index": 0}]}),
        json!({"guides": [{"orientation": "vertical", "index": 0}, {"orientation": "vertical", "index": 2}]}),
        json!({"guides": [{"orientation": "vertical", "index": -1}]}),
        json!({"guides": [{"orientation": "diagonal", "index": 0}]}),
        json!({"guides": [{"index": 0}]}),
        json!({"guides": [{"orientation": "vertical", "index": 0}], "orientation": "vertical", "index": 1}),
    ];
    for params in bad {
        assert!(app.run("view.deleteGuide", params.clone()).is_err(), "{params}");
        assert_eq!((guides(&app), steps(&app)), (unchanged(), before), "{params}");
    }
    let mixed = json!({"guides": [{"orientation": "vertical", "index": 0}, {"orientation": "horizontal", "index": 0}]});
    app.run("view.deleteGuide", mixed).unwrap();
    assert_eq!(guides(&app), (vec![200.0], vec![]));
    assert_eq!(app.session.active().unwrap().history.undo_label(), Some("Delete Guide"));
}

/// Alt+Shift adds only with the Move tool (the measured tool). A selection tool takes guides with Ctrl held, and
/// Ctrl+Alt+Shift+click there still turns the guide, as on main.
#[test]
fn a_selection_tool_still_turns_a_guide_with_ctrl_alt_shift() {
    let mut app = app();
    app.ui.tool = Tool::RectMarquee;
    click(&mut app, 200.0, 600.0, ALT_SHIFT | Modifiers::COMMAND);
    assert_eq!(guides(&app), (vec![500.0], vec![300.0, 200.0]), "V200 turns into H200");
}
