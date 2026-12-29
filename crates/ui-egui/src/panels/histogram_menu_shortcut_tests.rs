//! Window › Histogram and Navigator carry no shortcut, F8 belongs to Info and opens it, and a key the user gives one of
//! the three works for that panel only.

use egui::Modifiers;
use egui_kittest::Harness;
use serde_json::json;

use super::panel_docking::is_front;
use crate::PhotocraftApp;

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

fn run(app: &mut PhotocraftApp, id: &str, params: serde_json::Value) {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, id, params).unwrap();
}

fn shown_panels(app: &PhotocraftApp) -> [bool; 3] {
    ["info", "histogram", "navigator"].map(|panel| is_front(app, panel))
}

#[test]
fn only_info_shows_f8_in_the_window_menu() {
    let h = harness(&[]);
    assert_eq!(shown_key(h.state(), "window.panel.info").as_deref(), Some("F8"));
    assert_eq!(shown_key(h.state(), "window.panel.histogram"), None);
    assert_eq!(shown_key(h.state(), "window.panel.navigator"), None);
}

#[test]
fn f8_opens_info_and_closes_it_again() {
    let mut h = harness(&[]);
    crate::shortcut_dispatch::tests::tap(&mut h, egui::Key::F8, Modifiers::NONE);
    assert_eq!(shown_panels(h.state()), [true, false, false], "F8 opens Info in front, not Navigator");
    crate::shortcut_dispatch::tests::tap(&mut h, egui::Key::F8, Modifiers::NONE);
    assert!(!is_front(h.state(), "info"), "F8 with Info in front closes it");
    assert!(!is_front(h.state(), "navigator"), "and opens nothing else");
}

/// Navigator is still reachable by its Window item and by its shell command, and each opens only Navigator.
#[test]
fn navigator_still_opens_from_its_item_and_its_command() {
    for id in ["window.toggle.navigator", "window.panel.navigator"] {
        let mut h = harness(&[]);
        run(h.state_mut(), id, json!({"show": true}));
        assert_eq!(shown_panels(h.state()), [false, false, true], "{id}");
    }
}

/// The Keyboard Shortcuts dialog lists Navigator as its shell command `window.toggle.navigator` (#1272); Histogram has
/// its own row. A key saved for either shows on that panel's Window item and opens that panel only.
#[test]
fn a_key_given_to_histogram_or_navigator_works_for_that_panel_only() {
    let rows_of = |app: &PhotocraftApp| crate::shortcut_dispatch::command_rows(app).into_iter().map(|row| row.command.id).collect::<Vec<_>>();
    for (saved, item, panel, key, function_key) in [
        ("window.panel.histogram", "window.panel.histogram", "histogram", "Alt+Shift+F9", egui::Key::F9),
        ("window.toggle.navigator", "window.panel.navigator", "navigator", "Alt+Shift+F10", egui::Key::F10),
    ] {
        let mut h = harness(&[(saved, key)]);
        assert!(rows_of(h.state()).iter().any(|id| id == saved), "the shortcuts dialog lists {saved}");
        assert_eq!(shown_key(h.state(), item).as_deref(), Some(key), "{item} shows the user's key");
        for other in ["window.panel.info", "window.panel.histogram", "window.panel.navigator"].into_iter().filter(|other| *other != item) {
            assert_ne!(shown_key(h.state(), other).as_deref(), Some(key), "{other} does not show the key of {item}");
        }
        crate::shortcut_dispatch::tests::tap(&mut h, function_key, Modifiers { alt: true, shift: true, ..Modifiers::NONE });
        let expected = ["info", "histogram", "navigator"].map(|name| name == panel);
        assert_eq!(shown_panels(h.state()), expected, "{key} opens {panel} only");
    }
}

/// Info's own key can be given away too: the user's key shows on Info and F8 is then free.
#[test]
fn a_key_given_to_info_works_for_info_only() {
    let mut h = harness(&[("window.panel.info", "Alt+Shift+F9")]);
    assert_eq!(shown_key(h.state(), "window.panel.info").as_deref(), Some("Alt+Shift+F9"));
    crate::shortcut_dispatch::tests::tap(&mut h, egui::Key::F9, Modifiers { alt: true, shift: true, ..Modifiers::NONE });
    assert_eq!(shown_panels(h.state()), [true, false, false]);
}

/// Info and Histogram open from their own Window items and commands, and each opens only itself.
#[test]
fn info_and_histogram_open_from_their_items() {
    for (id, panel) in [("window.panel.info", "info"), ("window.panel.histogram", "histogram")] {
        let mut h = harness(&[]);
        run(h.state_mut(), id, json!({"show": true}));
        let expected = ["info", "histogram", "navigator"].map(|name| name == panel);
        assert_eq!(shown_panels(h.state()), expected, "{id}");
    }
}
