//! The Info panel follows the Gradient tool and its temporary Move mode (#17534).

use craft::ui::runtime::frame::take_output;
use egui::accesskit::Role;
use egui::{Event, Modifiers, PointerButton, vec2};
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

/// The announcements of the next `steps` passes: the app's frame hook takes the runtime's output before each pass,
/// so they are read after every single pass.
fn announcements_over(h: &mut Harness<'static, Box<PhotocraftApp>>, steps: usize) -> Vec<String> {
    let mut announced = Vec::new();
    for _ in 0..steps {
        h.run_steps(1);
        announced.extend(take_output(&h.ctx).announcements);
    }
    announced
}

#[test]
fn info_gradient_hint_tracks_modifiers_and_leaves_other_tools_alone() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = info_harness();
    assert!(h.query_by_role_and_label(Role::Label, GRADIENT).is_some());

    for mods in [Modifiers::SHIFT, Modifiers::ALT] {
        h.event(Event::ModifiersChanged(mods));
        h.run_steps(4);
        assert!(h.query_by_role_and_label(Role::Label, GRADIENT).is_none());
        assert!(h.query_by_role_and_label(Role::Label, MOVE).is_none());
    }

    let command = Modifiers { command: true, mac_cmd: cfg!(target_os = "macos"), ctrl: cfg!(not(target_os = "macos")), ..Modifiers::default() };
    h.event(Event::ModifiersChanged(command));
    let announced = announcements_over(&mut h, 4);
    assert!(h.query_by_role_and_label(Role::Label, GRADIENT).is_none());
    let move_line = h.get_by_role_and_label(Role::Label, MOVE).rect();
    let options_line = h.get_by_role_and_label(Role::Label, MOVE_MODIFIERS).rect();
    assert!(move_line.top() < options_line.top());
    let announcement = format!("{MOVE} {MOVE_MODIFIERS}");
    assert_eq!(announced.iter().filter(|text| **text == announcement).count(), 1);
    assert!(!announcements_over(&mut h, 4).contains(&announcement), "holding the modifier does not repeat the hint");

    h.event(Event::ModifiersChanged(Modifiers::NONE));
    h.run_steps(4);
    assert!(h.query_by_role_and_label(Role::Label, GRADIENT).is_some());
    assert!(h.query_by_role_and_label(Role::Label, MOVE).is_none());

    h.state_mut().ui.tool = Tool::Brush;
    h.run_steps(4);
    assert!(h.query_by_role_and_label(Role::Label, GRADIENT).is_none());
    assert!(h.query_by_role_and_label(Role::Label, MOVE).is_none());
}

#[test]
fn info_gradient_hint_survives_modes_a_live_drag_and_indexed_color() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = info_harness();
    let start = h.state().last_canvas_rect.center();
    let end = start + vec2(24.0, 0.0);
    let button = |pos, pressed| Event::PointerButton { pos, pressed, button: PointerButton::Primary, modifiers: Modifiers::NONE };
    h.input_mut().events.extend([Event::PointerMoved(start), button(start, true)]);
    h.run_steps(1);
    h.input_mut().events.push(Event::PointerMoved(end));
    h.run_steps(2);
    assert!(h.state().canvas_tools.gradient.from.is_some(), "a live Gradient gesture reached the canvas");
    assert!(h.query_by_role_and_label(Role::Label, GRADIENT).is_some());
    h.input_mut().events.push(button(end, false));
    h.run_steps(4);
    assert!(h.query_by_role_and_label(Role::Label, GRADIENT).is_some(), "the live handles leave the hint visible");

    h.state_mut().ui.tool_options.gradient_classic = true;
    h.run_steps(4);
    assert!(h.query_by_role_and_label(Role::Label, GRADIENT).is_some());

    h.state_mut().run("file.new", json!({"width": 240, "height": 160, "background": "white"})).unwrap();
    h.state_mut().run("image.mode.indexedColor", json!({"palette": "exact", "forced": "none", "dither": "none", "transparency": false})).unwrap();
    h.input_mut().events.push(Event::PointerMoved(egui::pos2(5.0, 5.0)));
    h.run_steps(4);
    assert!(h.query_by_role_and_label(Role::Label, GRADIENT).is_some());
}
