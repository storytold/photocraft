//! #29718: with the Move tool, Ctrl+Alt+click (Cmd+Option+click) on a guide turns it and leaves no
//! guide selected. Alt+click alone keeps the turned guide selected.

use egui::Modifiers;
use serde_json::json;

use crate::canvas::{ToolEvent, tool_event};
use crate::guide_select;
use crate::state::Tool;
use crate::{PhotocraftApp, Services};

/// Vertical guides at 50 and 120 with the Move tool, the one at 120 selected.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 200, "height": 100})).unwrap();
    app.sync_views();
    app.ui.tool = Tool::Move;
    for position in [50, 120] {
        app.run("view.newGuide", json!({"orientation": "vertical", "position": position})).unwrap();
    }
    click(&mut app, 120.0, Modifiers::NONE);
    assert_eq!(guide_select::selected(&app), Some((true, 1)));
    app
}

fn click(app: &mut PhotocraftApp, x: f64, mods: Modifiers) {
    tool_event(app, ToolEvent::Down { x, y: 70.0, pressure: 1.0 }, mods);
    tool_event(app, ToolEvent::Up { x, y: 70.0 }, mods);
}

fn guides(app: &PhotocraftApp) -> (Vec<f64>, Vec<f64>) {
    let g = &app.session.active().unwrap().doc.guides;
    (g.vertical.clone(), g.horizontal.clone())
}

#[test]
fn ctrl_alt_click_turns_a_guide_and_deselects() {
    // The other guide, and the selected one itself.
    for (x, left) in [(50.0, 120.0), (120.0, 50.0)] {
        let mut app = app();
        let steps = app.session.active().unwrap().history.past_len();
        click(&mut app, x, Modifiers::COMMAND | Modifiers::ALT);
        assert_eq!(guides(&app), (vec![left], vec![x]), "the guide at {x} turns at its own number");
        let history = &app.session.active().unwrap().history;
        assert_eq!((history.past_len(), history.undo_label()), (steps + 1, Some("Drag Guide")));
        assert_eq!(app.ui.selected_guide, None, "no guide is selected");
    }
}

#[test]
fn alt_click_without_ctrl_or_with_shift_selects_the_turned_guide() {
    for mods in [Modifiers::ALT, Modifiers::COMMAND | Modifiers::ALT | Modifiers::SHIFT] {
        let mut app = app();
        click(&mut app, 50.0, mods);
        assert_eq!(guides(&app), (vec![120.0], vec![50.0]), "{mods:?}");
        assert_eq!(guide_select::selected(&app), Some((false, 0)), "{mods:?}");
    }
}
