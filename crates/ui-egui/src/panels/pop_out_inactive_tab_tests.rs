//! #27825: a right click on an inactive tab of a panel opened from its icon opens that tab's menu, and the pop-out keeps
//! the panel it shows; its Close closes the clicked panel only. The dock's own cases are tested in craft-libs.

use egui::accesskit::{Role, Toggled};
use egui::{Event, Modifiers, PointerButton, Pos2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::input::shortcut_dispatch::tests::app_harness;
use crate::{PhotocraftApp, Services};

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

/// The panels of the group Layers is in, none once Layers is closed.
fn layers_group(h: &AppHarness) -> Vec<String> {
    let layout = h.state().ui.docking.layout();
    layout.place(&"layers".to_owned()).and_then(|place| layout.group(&place)).map(|group| group.panels.clone()).unwrap_or_default()
}

fn click(h: &mut AppHarness, at: Pos2, button: PointerButton) {
    h.event(Event::PointerMoved(at));
    h.run_steps(4);
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos: at, button, pressed, modifiers: Modifiers::NONE });
        h.run_steps(1);
    }
    // A popup opens a few passes after the request.
    h.run_steps(12);
}

/// Whether the pop-out shows with Layers in front.
fn shows_layers(h: &AppHarness) -> bool {
    h.state().ui.flyout.as_deref() == Some("layers")
        && h.query_all_by_role(Role::Tab).any(|tab| {
            let tab = tab.accesskit_node();
            tab.label().as_deref() == Some("Layers") && tab.is_selected() == Some(true)
        })
}

/// The app with the pop-out of Layers open from its icon, and the tab menu of Channels, behind it, open.
fn channels_menu_open(auto_collapse: bool) -> AppHarness {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("prefs.set", json!({"path": "workspace.autoCollapseIconPanels", "value": auto_collapse})).unwrap();
    app.run("file.new", json!({"width": 40, "height": 30})).unwrap();
    app.run("window.panel.iconic", json!({"panel": "layers"})).unwrap();
    let mut h = app_harness(app);
    h.run_steps(4);
    let icon = h.query_all_by_role(Role::Button).find(|icon| icon.accesskit_node().label().as_deref() == Some("Layers"));
    let icon = icon.expect("the icon of Layers").rect().center();
    click(&mut h, icon, PointerButton::Primary);
    assert!(shows_layers(&h), "the icon opens Layers");
    assert!(layers_group(&h).contains(&"channels".to_owned()), "Channels is behind Layers");
    let tab = h.get_by_role_and_label(Role::Tab, "Channels").rect().center();
    click(&mut h, tab, PointerButton::Secondary);
    assert!(shows_layers(&h), "the pop-out keeps the panel it shows, auto-collapse: {auto_collapse}");
    h
}

/// The rows of the open tab menu, top to bottom: the name, whether it is checked and the middle.
fn menu_rows(h: &AppHarness) -> Vec<(String, bool, Pos2)> {
    let is_row = |role| matches!(role, Role::MenuItem | Role::MenuItemCheckBox | Role::MenuItemRadio);
    let menu = h.query_all_by_role(Role::Menu).find(|menu| menu.query_by_label("Interface Options…").is_some()).expect("the tab's menu is open");
    let rows = menu.children_recursive().filter(|row| is_row(row.accesskit_node().role()));
    let mut rows: Vec<_> = rows
        .map(|row| {
            let node = row.accesskit_node();
            (node.label().unwrap_or_default().to_string(), node.toggled() == Some(Toggled::True), row.rect().center())
        })
        .collect();
    rows.sort_by(|a, b| a.2.y.total_cmp(&b.2.y));
    rows
}

fn pick(h: &mut AppHarness, name: &str) {
    let at = menu_rows(h).into_iter().find(|(label, ..)| label == name).expect("the menu shows the row").2;
    click(h, at, PointerButton::Primary);
}

/// Also with Auto-Collapse Iconic Panels, where a press beside the pop-out closes it.
#[test]
fn a_right_click_on_a_pop_outs_inactive_tab_opens_its_menu_and_keeps_the_shown_panel() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    for auto_collapse in [false, true] {
        let mut h = channels_menu_open(auto_collapse);
        let rows: Vec<(String, bool)> = menu_rows(&h).into_iter().map(|(label, checked, _)| (label, checked)).collect();
        let measured = [
            ("Close", false),
            ("Close Tab Group", false),
            ("Auto-Collapse Iconic Panels", auto_collapse),
            ("Auto-Show Hidden Panels", true),
            ("Interface Options…", false),
        ];
        assert_eq!(rows, measured.map(|(label, checked)| (label.to_owned(), checked)));

        let rest: Vec<String> = layers_group(&h).into_iter().filter(|panel| panel != "channels").collect();
        pick(&mut h, "Close");
        assert_eq!(layers_group(&h), rest, "Close closes Channels only, auto-collapse: {auto_collapse}");
        assert!(shows_layers(&h), "and the pop-out stays open on Layers, auto-collapse: {auto_collapse}");
        assert!(h.state().ui.docking.layout().place(&"channels".to_owned()).is_none(), "Channels is closed, not moved");

        let paths = h.get_by_role_and_label(Role::Tab, "Paths").rect().center();
        click(&mut h, paths, PointerButton::Primary);
        assert_eq!(h.state().ui.flyout.as_deref(), Some("paths"), "a left click still switches the pop-out");
    }
}

#[test]
fn close_tab_group_on_a_pop_outs_inactive_tab_closes_the_whole_group() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    for auto_collapse in [false, true] {
        let mut h = channels_menu_open(auto_collapse);
        let panels = |h: &AppHarness| h.state().ui.docking.layout().panels().into_iter().cloned().collect::<Vec<String>>();
        let group = layers_group(&h);
        let others: Vec<String> = panels(&h).into_iter().filter(|panel| !group.contains(panel)).collect();
        pick(&mut h, "Close Tab Group");
        assert_eq!(panels(&h), others, "the group's panels are closed and no others, auto-collapse: {auto_collapse}");
        assert_eq!(h.state().ui.flyout, None, "and so is the pop-out");
    }
}
