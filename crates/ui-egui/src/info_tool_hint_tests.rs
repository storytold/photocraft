//! The Info panel follows the Gradient tool and its temporary Move mode (#17534).

use craft::ui::runtime::frame::take_output;
use egui::accesskit::Role;
use egui::{Event, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;

use crate::PhotocraftApp;
use crate::input::shortcut_dispatch::tests::app_harness;
use crate::panels::panel_docking;
use crate::state::Tool;

const GRADIENT: &str = "Drag to fill with a gradient.";
const MOVE: &str = "Drag to move the layer or selection.";
#[cfg(not(target_os = "macos"))]
const MOVE_MODIFIERS: &str = "Shift and Alt change the move options.";
#[cfg(target_os = "macos")]
const MOVE_MODIFIERS: &str = "Shift and Option change the move options.";

fn info_harness() -> Harness<'static, Box<PhotocraftApp>> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 240, "height": 160})).unwrap();
    app.ui.tool = Tool::Gradient;
    for panel in ["navigator", "histogram", "info"] {
        panel_docking::show_panel(&mut app, panel, Some(true)).unwrap();
    }
    app.run("window.panel.iconic", json!({"panel": "info", "iconic": false})).unwrap();
    panel_docking::show_panel(&mut app, "info", Some(true)).unwrap();
    app_harness(app)
}

fn count_announcements(h: &mut Harness<'_, Box<PhotocraftApp>>, expected: &str) -> usize {
    let mut count = 0;
    for _ in 0..4 {
        h.run_steps(1);
        // The app drains the previous frame's output before it takes more input.
        count += take_output(&h.ctx).announcements.iter().filter(|text| text.as_str() == expected).count();
    }
    count
}

#[test]
fn info_gradient_hint_tracks_modifiers() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = info_harness();
    // A floating Info panel tall enough for the readouts and both hint lines: a node out of the panel's view reports
    // only the part of it that shows.
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "window.panel.float", json!({"panel": "info", "x": 400, "y": 120, "width": 320, "height": 520})).unwrap();
    h.run_steps(4);
    assert!(h.query_by_role_and_label(Role::Label, GRADIENT).is_some());

    h.event(Event::ModifiersChanged(Modifiers::SHIFT));
    h.run_steps(4);
    assert!(h.query_by_role_and_label(Role::Label, GRADIENT).is_none());
    assert!(h.query_by_role_and_label(Role::Label, MOVE).is_none());

    let command = Modifiers { command: true, mac_cmd: cfg!(target_os = "macos"), ctrl: cfg!(not(target_os = "macos")), ..Modifiers::default() };
    let announcement = format!("{MOVE} {MOVE_MODIFIERS}");
    h.event(Event::ModifiersChanged(command));
    let announced = count_announcements(&mut h, &announcement);
    assert!(h.query_by_role_and_label(Role::Label, GRADIENT).is_none());
    let move_line = h.get_by_role_and_label(Role::Label, MOVE).rect();
    let options_line = h.get_by_role_and_label(Role::Label, MOVE_MODIFIERS).rect();
    assert!(move_line.top() < options_line.top());
    assert_eq!(announced, 1);
    assert_eq!(count_announcements(&mut h, &announcement), 0, "holding the modifier does not repeat the hint");
    h.event(Event::ModifiersChanged(command | Modifiers::ALT));
    h.run_steps(4);
    assert!(h.query_by_role_and_label(Role::Label, MOVE).is_some(), "Ctrl+Alt is not measured and keeps the plain Move hint");

    h.event(Event::ModifiersChanged(Modifiers::NONE));
    h.run_steps(4);
    assert!(h.query_by_role_and_label(Role::Label, GRADIENT).is_some());
    assert!(h.query_by_role_and_label(Role::Label, MOVE).is_none());
}
