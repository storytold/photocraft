//! F6 belongs to Window › Color alone: Swatches shows no shortcut, and a key the user gives one of the two works for
//! that panel only.

use egui::Modifiers;
use egui_kittest::Harness;
use serde_json::json;

use super::panel_docking::{is_front, is_shown};
use crate::PhotocraftApp;

const ALT_SHIFT: Modifiers = Modifiers { alt: true, shift: true, ..Modifiers::NONE };

fn harness(user_keys: &[(&str, &str)]) -> Harness<'static, Box<PhotocraftApp>> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 40, "height": 30})).unwrap();
    app.session.edit_prefs(|prefs| {
        for (id, key) in user_keys {
            prefs.shortcuts.insert((*id).into(), (*key).into());
        }
    });
    crate::shortcut_dispatch::tests::app_harness(app)
}

fn shown_key(app: &PhotocraftApp, id: &str) -> Option<String> {
    let rows = crate::menus::menu_rows(app);
    let row = crate::menus::row(&rows, id).unwrap_or_else(|| panic!("{id} is in the Window menu"));
    row.shortcut.as_ref().map(|shortcut| shortcut.portable())
}

fn show(app: &mut PhotocraftApp, id: &str) {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, id, json!({"show": true})).unwrap();
}

#[test]
fn only_color_shows_f6_and_f6_toggles_color() {
    let mut h = harness(&[]);
    assert_eq!(shown_key(h.state(), "window.panel.color").as_deref(), Some("F6"));
    assert_eq!(shown_key(h.state(), "window.panel.swatches"), None);
    show(h.state_mut(), "window.panel.color");
    crate::shortcut_dispatch::tests::tap(&mut h, egui::Key::F6, Modifiers::NONE);
    assert!(!is_shown(h.state(), "color"), "F6 with Color in front closes it");
    crate::shortcut_dispatch::tests::tap(&mut h, egui::Key::F6, Modifiers::NONE);
    assert!(is_front(h.state(), "color"), "F6 opens Color again");
}

#[test]
fn each_window_item_opens_its_own_panel() {
    let mut h = harness(&[]);
    for (id, panel, other) in [("window.panel.swatches", "swatches", "color"), ("window.panel.color", "color", "swatches")] {
        show(h.state_mut(), id);
        assert!(is_front(h.state(), panel) && !is_front(h.state(), other), "{id} opens {panel}");
    }
}

#[test]
fn a_key_given_to_swatches_works_for_swatches_only() {
    let mut h = harness(&[("window.panel.swatches", "Alt+Shift+F9")]);
    assert_eq!(shown_key(h.state(), "window.panel.swatches").as_deref(), Some("Alt+Shift+F9"));
    assert_eq!(shown_key(h.state(), "window.panel.color").as_deref(), Some("F6"), "Color keeps its key");
    show(h.state_mut(), "window.panel.color");
    crate::shortcut_dispatch::tests::tap(&mut h, egui::Key::F9, ALT_SHIFT);
    assert!(is_front(h.state(), "swatches"), "the user's key opens Swatches");
    assert!(is_shown(h.state(), "color"), "and leaves Color open");
    crate::shortcut_dispatch::tests::tap(&mut h, egui::Key::F6, Modifiers::NONE);
    assert!(is_front(h.state(), "color"), "F6 still brings Color forward");
}

/// The Keyboard Shortcuts dialog lists Color as its shell command, `window.toggle.color` (#1272).
#[test]
fn a_key_given_to_color_does_not_show_on_swatches() {
    let mut h = harness(&[("window.toggle.color", "Alt+Shift+F9")]);
    let rows = crate::shortcut_dispatch::command_rows(h.state());
    assert!(rows.iter().any(|row| row.command.id == "window.toggle.color"), "the shortcuts dialog lists it");
    assert_eq!(shown_key(h.state(), "window.panel.color").as_deref(), Some("Alt+Shift+F9"));
    assert_eq!(shown_key(h.state(), "window.panel.swatches"), None);
    show(h.state_mut(), "window.panel.swatches");
    crate::shortcut_dispatch::tests::tap(&mut h, egui::Key::F9, ALT_SHIFT);
    assert!(is_front(h.state(), "color"), "the user's key opens Color");
    crate::shortcut_dispatch::tests::tap(&mut h, egui::Key::F6, Modifiers::NONE);
    assert!(is_front(h.state(), "color"), "F6 is free now");
}

#[test]
fn swatches_can_be_picked_without_a_document() {
    let mut h = harness(&[]);
    assert!(crate::menus::is_enabled(h.state(), "window.panel.swatches"));
    h.state_mut().run("file.close", json!({})).unwrap();
    assert!(h.state().session.active().is_none());
    assert!(crate::menus::is_enabled(h.state(), "window.panel.swatches"));
}
