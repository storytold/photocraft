//! The Paragraph panel's own panel menu (#31470), opened and used in the running panel.

use egui::accesskit::{Role, Toggled};
use egui::{Event, Key, Modifiers, PointerButton};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use craft::ui::menu::PanelRow;

use crate::input::shortcut_dispatch::tests::app_harness;
use crate::panels::{panel_docking, registry};
use crate::{PhotocraftApp, Services};

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

fn open_menu(h: &mut AppHarness) {
    let at = h.get_by_role_and_label(Role::TabPanel, "Paragraph").get_by_role_and_label(Role::Button, "Panel Menu").rect().center();
    h.event(Event::PointerMoved(at));
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.run_steps(1);
    }
    h.run_steps(4);
}

/// The open menu's rows after the dock's Tab Group: greyed rows in parentheses, checked ones with `✓`, submenus with `▸`.
fn shown(h: &AppHarness) -> Vec<String> {
    let popup = h
        .query_all_by_role(Role::Menu)
        .find(|menu| menu.children_recursive().any(|n| n.accesskit_node().label().as_deref() == Some("Reset Paragraph")))
        .expect("the Paragraph panel menu is open");
    let rows = popup.children_recursive().filter(|n| matches!(n.accesskit_node().role(), Role::MenuItem | Role::MenuItemCheckBox | Role::MenuItemRadio));
    rows.map(|node| {
        let n = node.accesskit_node();
        let check = if n.toggled() == Some(Toggled::True) { "✓" } else { "" };
        let arrow = if n.has_popup().is_some() { "▸" } else { "" };
        let text = format!("{check}{}{arrow}", n.label().unwrap_or_default());
        if n.is_disabled() { format!("({text})") } else { text }
    })
    .skip(1)
    .collect()
}

/// The menu lists the measured entries, groups and marks and ends with the two closing rows; East Asian Features,
/// chosen with the keyboard, takes the check from Default Features. `ui.inspect` lists the menu, its ids run over the
/// control channel, and the listing follows at once, without a frame in between.
#[test]
fn the_menu_lists_the_reference_entries_and_the_keyboard_chooses_a_feature_set() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
    panel_docking::show_panel(&mut app, "paragraph", Some(true)).unwrap();
    app.run("window.panel.iconic", json!({"panel": "paragraph", "iconic": false})).unwrap();
    panel_docking::show_panel(&mut app, "paragraph", Some(true)).unwrap();
    let rows = (registry::entry("paragraph").unwrap().rows)(&app);
    let groups: Vec<usize> = rows.split(|row| matches!(row, PanelRow::Separator)).map(<[PanelRow]>::len).collect();
    assert_eq!(groups, [2, 1, 2, 2, 2, 3, 2, 1], "the separators");

    let mut h = app_harness(app);
    open_menu(&mut h);
    let mut want = [
        "(Burasagari▸)",
        "(Kinsoku Shori Type▸)",
        "(Roman Hanging Punctuation)",
        "(Top-to-Top Leading)",
        "(✓Bottom-to-Bottom Leading)",
        "(Justification...)",
        "(Hyphenation...)",
        "(Latin and East Asian Layout)",
        "(✓World-Ready Layout)",
        "✓Default Features",
        "East Asian Features",
        "Middle Eastern Features",
        "(✓Single-line Composer)",
        "(Every-line Composer)",
        "(Reset Paragraph)",
        "Close",
        "Close Tab Group",
    ];
    assert_eq!(shown(&h), want);

    let focused = |h: &AppHarness| h.query_all_by(|n| n.is_focused()).find_map(|n| n.accesskit_node().label());
    for _ in 0..want.len() + 2 {
        if focused(&h).as_deref() == Some("East Asian Features") {
            break;
        }
        h.key_press(Key::ArrowDown);
        h.run_steps(2);
    }
    assert_eq!(focused(&h).as_deref(), Some("East Asian Features"), "the arrow keys reach the row");
    h.key_press(Key::Enter);
    h.run_steps(4);
    open_menu(&mut h);
    (want[9], want[10]) = ("Default Features", "✓East Asian Features");
    assert_eq!(shown(&h), want);

    let ctx = h.ctx.clone();
    let row = |h: &AppHarness, label: &str| {
        let seen = crate::control::inspect(h.state(), &ctx)["panelMenus"]["paragraph"].clone();
        seen.as_array().unwrap().iter().find(|row| row["label"] == label).cloned().unwrap_or_default()
    };
    assert_eq!(row(&h, "East Asian Features")["checked"], true);
    let sets = ["Default Features", "East Asian Features", "Middle Eastern Features"];
    for label in [sets[0], sets[2]] {
        let id = row(&h, label)["id"].as_str().expect("the row has its command id").to_owned();
        crate::menus::invoke(h.state_mut(), &ctx, &id, json!({})).unwrap();
        assert_eq!(sets.map(|set| row(&h, set)["checked"] == true), sets.map(|set| set == label), "only {label} is on");
    }
    let greyed = row(&h, "Reset Paragraph");
    assert_eq!(greyed["enabled"], false, "ui.inspect lists the greyed rows too");
    assert!(crate::menus::invoke(h.state_mut(), &ctx, greyed["id"].as_str().unwrap(), json!({})).is_err(), "a greyed row does not report success");
}

/// A framework command row of another panel with a state of its own (Layers › Clip Thumbnails to Layer Bounds) is listed as the dock
/// shows it: enabled while no dialog is open, greyed under an open one, though its fresh state says enabled.
#[test]
fn a_framework_row_with_a_fresh_state_is_greyed_under_an_open_dialog() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
    panel_docking::show_panel(&mut app, "layers", Some(true)).unwrap();
    let mut h = app_harness(app);
    let ctx = h.ctx.clone();
    let enabled = |h: &AppHarness| {
        let seen = crate::control::inspect(h.state(), &ctx)["panelMenus"]["layers"].clone();
        seen.as_array().unwrap().iter().find(|row| row["label"] == "Clip Thumbnails to Layer Bounds").map(|row| row["enabled"].clone())
    };
    assert_eq!(enabled(&h), Some(json!(true)), "no dialog is open");
    crate::menus::invoke(h.state_mut(), &ctx, "image.imageSize", json!({})).unwrap();
    h.run_steps(4);
    assert!(h.state().dialog_open(), "Image Size is open");
    assert_eq!(enabled(&h), Some(json!(false)), "the open dialog refuses the row");
}
