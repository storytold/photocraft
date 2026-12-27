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

/// An app with a document and the Paragraph panel open.
fn app_with_the_panel() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
    panel_docking::show_panel(&mut app, "paragraph", Some(true)).unwrap();
    app.run("window.panel.iconic", json!({"panel": "paragraph", "iconic": false})).unwrap();
    panel_docking::show_panel(&mut app, "paragraph", Some(true)).unwrap();
    app
}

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
    let app = app_with_the_panel();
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

/// #31541: the composer rows set every paragraph of the selected type layer in one history state, and the check follows
/// the layers; without a type layer, for a locked one and during a text edit both are greyed.
#[test]
fn the_composer_rows_set_the_selected_type_layer_and_show_its_composer() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = app_harness(app_with_the_panel());
    let ctx = h.ctx.clone();
    h.run_steps(2);
    // The ids `ui.inspect` lists are the ones `ui.menu.invoke` runs.
    let listed = crate::control::inspect(h.state(), &ctx)["panelMenus"]["paragraph"].clone();
    let [single_line, every_line] = ["Single-line Composer", "Every-line Composer"].map(|label| {
        let row = listed.as_array().unwrap().iter().find(|row| row["label"] == label).unwrap();
        row["id"].as_str().unwrap().to_owned()
    });
    let rows = |h: &AppHarness| {
        let seen = crate::control::inspect(h.state(), &h.ctx)["panelMenus"]["paragraph"].clone();
        ["Single-line Composer", "Every-line Composer"].map(|label| {
            let row = seen.as_array().unwrap().iter().find(|row| row["label"] == label).unwrap();
            (row["enabled"] == true, row["checked"] == true)
        })
    };
    assert_eq!(rows(&h), [(false, true), (false, false)], "no type layer: greyed, single-line as for new type");

    h.state_mut().run("type.create", json!({"box": [2, 2, 60, 40], "text": "One two\nThree", "size": 8})).unwrap();
    h.run_steps(2);
    let states = |h: &AppHarness| h.state().session.active().unwrap().history.entries().to_vec();
    let before = states(&h).len();
    crate::menus::invoke(h.state_mut(), &ctx, &every_line, json!({})).unwrap();
    h.run_steps(2);
    assert_eq!(states(&h).len(), before + 1);
    assert_eq!(states(&h).last().unwrap(), "Set Paragraph Style");
    assert_eq!(rows(&h), [(true, false), (true, true)]);
    let target = super::super::target_text(h.state()).unwrap();
    assert!(target.paragraph_runs().iter().all(|p| p.style.every_line_composer), "both paragraphs changed");
    crate::menus::invoke(h.state_mut(), &ctx, &single_line, json!({})).unwrap();
    h.run_steps(2);
    assert_eq!(rows(&h), [(true, true), (true, false)]);

    let after = states(&h).len();
    h.state_mut().ui.status = "an earlier error".into();
    h.state_mut().ui.status_error = true;
    crate::menus::invoke(h.state_mut(), &ctx, &single_line, json!({})).unwrap();
    assert!(!h.state().ui.status_error, "the checked row again succeeds, so an earlier error goes");
    crate::menus::invoke(h.state_mut(), &ctx, &every_line, json!({"range": [0, 1]})).unwrap_err();
    assert_eq!(states(&h).len(), after, "neither the checked row again nor a row with parameters changes anything");

    // The same from the open menu.
    for (label, want) in [("Every-line Composer", [(true, false), (true, true)]), ("Single-line Composer", [(true, true), (true, false)])] {
        open_menu(&mut h);
        h.get_by_label(label).click();
        h.run_steps(4);
        assert_eq!(rows(&h), want, "{label} clicked");
    }

    let first = h.state().session.active().unwrap().active_layer.unwrap().0;
    let changes = [
        ("type.setStyle", json!({"layer": first, "range": [0, 1], "everyLineComposer": true}), [(true, false), (true, false)], "paragraphs that differ"),
        ("type.create", json!({"x": 2, "y": 20, "text": "New", "size": 8}), [(true, true), (true, false)], "another layer"),
        ("layer.lockLayers", json!({"all": true}), [(false, true), (false, false)], "a locked layer"),
        ("layer.lockLayers", json!({"all": false}), [(true, true), (true, false)], "unlocked again"),
    ];
    for (command, params, want, case) in changes {
        h.state_mut().run(command, params).unwrap();
        h.run_steps(2);
        assert_eq!(rows(&h), want, "{case}");
    }

    // Both layers: one choice, one state; one locked layer greys the rows for both.
    let second = h.state().session.active().unwrap().active_layer.unwrap().0;
    h.state_mut().run("layer.select", json!({"layer": first, "mode": "add"})).unwrap();
    h.run_steps(2);
    assert_eq!(rows(&h), [(true, false), (true, false)], "layers that differ");
    let before = states(&h).len();
    crate::menus::invoke(h.state_mut(), &ctx, &every_line, json!({})).unwrap();
    h.run_steps(2);
    assert_eq!((rows(&h), states(&h).len()), ([(true, false), (true, true)], before + 1), "both layers changed");
    h.state_mut().run("layer.select", json!({"layer": first})).unwrap();
    h.state_mut().run("layer.lockLayers", json!({"all": true})).unwrap();
    h.state_mut().run("layer.select", json!({"layer": second, "mode": "add"})).unwrap();
    h.run_steps(2);
    assert_eq!(rows(&h), [(false, false), (false, true)], "one of them locked");
    h.state_mut().run("layer.select", json!({"layer": second})).unwrap();
    crate::type_tool::edit_active(h.state_mut(), &ctx).unwrap();
    h.run_steps(2);
    assert_eq!(rows(&h), [(false, false), (false, true)], "a text edit");
    let greyed = crate::menus::invoke(h.state_mut(), &ctx, &single_line, json!({}));
    assert!(greyed.is_err(), "a greyed row does not report success");
    // A click that arrives once the row is greyed says why nothing happened.
    let clicked = craft::ui::runtime::commands::CommandRef::new(single_line.as_str());
    assert!(super::run_fired(h.state_mut(), &ctx, &clicked));
    assert_eq!(h.state().ui.status, greyed.unwrap_err());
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
