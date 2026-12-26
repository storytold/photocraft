//! #16807: the arrow keys in an options-bar number field add to the value as it is. Up and Down add one step and
//! Shift+Up and Shift+Down ten, without first going to a multiple of ten (53 goes to 63); Alt+Up and Alt+Down step
//! like the plain arrows, so a whole-number field never gets a fraction from a key; Ctrl+Up, Ctrl+Down, Page Up and
//! Page Down change nothing. The range still clamps. The fields opt in with `NumberField::bar_steps` (and the paint
//! bar's percent fields with `PaintBar::bar_steps`).

use egui::accesskit::Role;
use egui::{Key, Modifiers, Pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::state::Tool;

type Bar = Harness<'static, Box<PhotocraftApp>>;

/// The options bar of a new document with `tool`.
fn bar(tool: Tool) -> Bar {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 80, "height": 80})).unwrap();
    app.ui.tool = tool;
    crate::paint_mouse::sync_tool_brush(&mut app);
    crate::theme::install_fonts(app.ctx());
    crate::theme::apply(app.ctx(), &crate::theme::AppTheme::pro());
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(2400.0, 300.0)).with_step_dt(1.0 / 60.0).build_ui_state(
        move |ui, app: &mut Box<PhotocraftApp>| {
            crate::panels::options_bar(app, ui);
            crate::dialogs::run(app, ui);
        },
        app,
    );
    h.run_steps(4);
    h
}

/// The field named `label`, with or without its caption's colon.
fn field<'a>(h: &'a Bar, label: &str) -> egui_kittest::Node<'a> {
    h.query_all_by_role(Role::SpinButton)
        .find(|n| n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':') == label))
        .unwrap_or_else(|| panic!("the {label} field"))
}

/// The value the field named `label` shows, to a millionth.
fn shown(h: &Bar, label: &str) -> f64 {
    let value = field(h, label).accesskit_node().numeric_value().unwrap_or_else(|| panic!("the {label} field's value"));
    (value * 1e6).round() / 1e6
}

fn click_at(h: &mut Bar, at: Pos2) {
    h.hover_at(at);
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.run_steps(1);
    }
}

/// Clicks into the field named `label`.
fn focus(h: &mut Bar, label: &str) {
    let at = field(h, label).rect().center();
    click_at(h, at);
    h.run_steps(2);
}

/// Types `text` over the field named `label`, presses Enter (which leaves an options-bar field, #16808) and clicks
/// into it again, so the next arrow key steps it.
fn set(h: &mut Bar, label: &str, text: &str) {
    focus(h, label);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.event(egui::Event::Text(text.into()));
    h.run_steps(1);
    h.key_press(Key::Enter);
    h.run_steps(3);
    focus(h, label);
}

fn press(h: &mut Bar, mods: Modifiers, key: Key) {
    h.key_press_modifiers(mods, key);
    h.run_steps(3);
}

/// Ctrl as a Windows or Linux keyboard sends it.
fn ctrl() -> Modifiers {
    Modifiers::CTRL | Modifiers::COMMAND
}

/// The whole-percent options-bar fields: the paint bar's (Brush), the stamps' and the shared option cell's
/// (Selection Brush).
const PERCENT_FIELDS: [(Tool, &str); 3] = [(Tool::Brush, "Opacity"), (Tool::CloneStamp, "Opacity"), (Tool::SelectionBrush, "Opacity")];

#[test]
fn shift_arrows_add_ten_to_the_value_as_it_is_and_the_range_clamps() {
    for (tool, label) in PERCENT_FIELDS {
        let mut h = bar(tool);
        set(&mut h, label, "53");
        assert_eq!(shown(&h, label), 53.0, "{tool:?} {label} typed 53");
        press(&mut h, Modifiers::SHIFT, Key::ArrowUp);
        assert_eq!(shown(&h, label), 63.0, "{tool:?} {label}: 53, Shift+Up");
        set(&mut h, label, "57");
        press(&mut h, Modifiers::SHIFT, Key::ArrowDown);
        assert_eq!(shown(&h, label), 47.0, "{tool:?} {label}: 57, Shift+Down");
        set(&mut h, label, "98");
        press(&mut h, Modifiers::SHIFT, Key::ArrowUp);
        assert_eq!(shown(&h, label), 100.0, "{tool:?} {label}: 98, Shift+Up clamps");
        set(&mut h, label, "3");
        press(&mut h, Modifiers::SHIFT, Key::ArrowDown);
        assert_eq!(shown(&h, label), 1.0, "{tool:?} {label}: 3, Shift+Down clamps");
    }
    // The step reaches the tool, not only the field.
    let mut h = bar(Tool::Brush);
    set(&mut h, "Opacity", "53");
    press(&mut h, Modifiers::SHIFT, Key::ArrowUp);
    assert_eq!((h.state().session.tools.brush.opacity * 100.0).round(), 63.0, "the brush holds 63 %");
}

#[test]
fn alt_arrows_step_a_whole_number_field_like_the_plain_arrows() {
    let mut seen = Vec::new();
    for (tool, label) in PERCENT_FIELDS {
        let mut h = bar(tool);
        set(&mut h, label, "50");
        press(&mut h, Modifiers::ALT, Key::ArrowUp);
        seen.push((tool, shown(&h, label)));
    }
    // Alt+Up is also a popup slider's close key: the Brush's and Selection Brush's Opacity have one.
    assert!(seen.iter().all(|(_, up)| *up == 51.0), "50, Alt+Up gives 51: {seen:?}");
    // Alt+Down on a field without a popup slider (it opens the slider where there is one).
    let mut h = bar(Tool::CloneStamp);
    set(&mut h, "Opacity", "50");
    press(&mut h, Modifiers::ALT, Key::ArrowDown);
    assert_eq!(shown(&h, "Opacity"), 49.0, "Clone Stamp 50, Alt+Down");
}

#[test]
fn ctrl_arrows_and_the_page_keys_change_nothing() {
    for (tool, label) in PERCENT_FIELDS {
        let mut h = bar(tool);
        set(&mut h, label, "51");
        press(&mut h, ctrl(), Key::ArrowUp);
        assert_eq!(shown(&h, label), 51.0, "{tool:?} {label}: 51, Ctrl+Up");
        press(&mut h, ctrl(), Key::ArrowDown);
        assert_eq!(shown(&h, label), 51.0, "{tool:?} {label}: 51, Ctrl+Down");
        press(&mut h, Modifiers::NONE, Key::PageUp);
        assert_eq!(shown(&h, label), 51.0, "{tool:?} {label}: 51, Page Up");
        press(&mut h, Modifiers::NONE, Key::PageDown);
        assert_eq!(shown(&h, label), 51.0, "{tool:?} {label}: 51, Page Down");
        // The plain arrow still steps: the field had the keys.
        press(&mut h, Modifiers::NONE, Key::ArrowUp);
        assert_eq!(shown(&h, label), 52.0, "{tool:?} {label}: 51, Up");
    }
}

#[test]
fn feather_steps_a_tenth_and_shift_a_pixel_from_the_value_as_it_is() {
    let mut h = bar(Tool::RectMarquee);
    let feather = |h: &Bar| (f64::from(h.state().ui.tool_options.feather(Tool::RectMarquee)) * 10.0).round() / 10.0;
    // Whole numbers only: a typed decimal mark depends on the region.
    set(&mut h, "Feather", "10");
    assert_eq!(feather(&h), 10.0, "typed 10");
    press(&mut h, Modifiers::NONE, Key::ArrowUp);
    assert_eq!(feather(&h), 10.1, "10, Up");
    press(&mut h, Modifiers::SHIFT, Key::ArrowUp);
    assert_eq!(feather(&h), 11.1, "10.1, Shift+Up adds 1 px, no snap to 11");
    press(&mut h, Modifiers::SHIFT, Key::ArrowDown);
    press(&mut h, Modifiers::SHIFT, Key::ArrowDown);
    assert_eq!(feather(&h), 9.1, "11.1, Shift+Down twice");
    press(&mut h, Modifiers::ALT, Key::ArrowUp);
    assert_eq!(feather(&h), 9.2, "9.1, Alt+Up steps like Up");
    press(&mut h, Modifiers::NONE, Key::PageUp);
    press(&mut h, ctrl(), Key::ArrowUp);
    assert_eq!(feather(&h), 9.2, "Page Up and Ctrl+Up change nothing");
}
