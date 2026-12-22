//! #19748: once the Type tool's font style select in the options bar has been clicked, the wheel over it leaves the
//! style alone. Hovered without a click it still steps the style, as before.

use egui::accesskit::Role;
use egui::{Modifiers, PointerButton, Pos2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;

use crate::PhotocraftApp;
use crate::options_bar_mode_wheel_tests::{harness, wheel};
use crate::state::Tool;

/// The centre of the options bar's font style select.
fn style_select(h: &Harness<'_, Box<PhotocraftApp>>) -> Pos2 {
    h.get_by_role_and_label(Role::ComboBox, "Set font style").rect().center()
}

/// A primary click at `at`: the pointer moves there, presses and releases.
fn click_at(h: &mut Harness<'_, Box<PhotocraftApp>>, at: Pos2) {
    h.event(egui::Event::PointerMoved(at));
    h.run_steps(2);
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.run_steps(1);
    }
    h.run_steps(4);
}

fn style(h: &Harness<'_, Box<PhotocraftApp>>) -> String {
    h.state().ui.tool_options.type_style.clone()
}

/// The Type tool's bar, its family offering more than one style, with the tool's style one of them.
fn type_bar() -> Harness<'static, Box<PhotocraftApp>> {
    let h = harness(Tool::Type);
    let styles: Vec<String> = photocraft_text::fonts::catalog().styles(&h.state().ui.tool_options.type_font).into_iter().map(|face| face.style).collect();
    assert!(styles.len() > 1 && styles.contains(&style(&h)), "the family has several styles: {styles:?}");
    h
}

#[test]
fn the_wheel_over_the_clicked_font_style_select_leaves_the_style_alone() {
    let _catalog = crate::served_fonts::steady_catalog();
    let mut h = type_bar();
    let before = style(&h);
    let at = style_select(&h);
    click_at(&mut h, at);
    assert_eq!(style(&h), before, "the click alone picks nothing");
    for lines in [-1.0, 1.0, 1.0, -1.0] {
        wheel(&mut h, at, lines);
        assert_eq!(style(&h), before, "a wheel notch of {lines} after the click");
    }
}

#[test]
fn the_wheel_over_the_hovered_font_style_select_still_steps_the_style() {
    let _catalog = crate::served_fonts::steady_catalog();
    let mut h = type_bar();
    let before = style(&h);
    let at = style_select(&h);
    // Whichever end of the list the style sits at, one of the two directions moves it.
    wheel(&mut h, at, -1.0);
    if style(&h) == before {
        wheel(&mut h, at, 1.0);
    }
    assert_ne!(style(&h), before, "the wheel steps the hovered select");
}
