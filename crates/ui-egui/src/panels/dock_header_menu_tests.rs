//! #27817: a right click on the header strip of a panel column opens the reference application's four entries, with
//! Expand Panels first on a column of icons. The Tools panel's header gains none of them.

use egui::accesskit::{Role, Toggled};
use egui::{Event, Modifiers, PointerButton, Pos2, Rect};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::input::shortcut_dispatch::tests::app_harness;
use crate::panels::panel_docking;
use crate::{PhotocraftApp, Services};

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

const AUTO_COLLAPSE: &str = "Auto-Collapse Iconic Panels";
const AUTO_SHOW: &str = "Auto-Show Hidden Panels";
const INTERFACE_OPTIONS: &str = "Interface Options…";

fn press(h: &mut AppHarness, at: Pos2, button: PointerButton) {
    h.event(Event::PointerMoved(at));
    h.run_steps(4);
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos: at, button, pressed, modifiers: Modifiers::NONE });
        h.run_steps(1);
    }
    // The menu shows a few passes after the request.
    h.run_steps(12);
}

/// The columns' header strips, from left to right.
fn headers(h: &AppHarness) -> Vec<Rect> {
    let mut strips: Vec<Rect> = h.query_all_by_label("Move panel column").map(|node| node.rect()).collect();
    strips.sort_by(|a, b| a.left().total_cmp(&b.left()));
    strips
}

/// The middle of the header strip over the node with `role` and `label`: the last one that starts left of the node.
fn header_over(h: &AppHarness, role: Role, label: &str) -> Pos2 {
    let x = h.get_by_role_and_label(role, label).rect().center().x;
    headers(h).into_iter().rfind(|strip| strip.left() <= x).expect("a header over the node").center()
}

/// The rows of the open menu, top to bottom: each one's label, whether it is checked and its centre.
fn rows(h: &AppHarness) -> Vec<(String, bool, Pos2)> {
    let menu = h.query_all_by_role(Role::Menu).find(|menu| menu.children_recursive().any(|n| n.accesskit_node().label().as_deref() == Some(AUTO_COLLAPSE)));
    menu.expect("the header's menu is open")
        .children_recursive()
        .filter(|n| matches!(n.accesskit_node().role(), Role::MenuItem | Role::MenuItemCheckBox | Role::MenuItemRadio))
        .map(|n| {
            let node = n.accesskit_node();
            (node.label().unwrap_or_default().to_string(), node.toggled() == Some(Toggled::True), n.rect().center())
        })
        .collect()
}

fn labels(h: &AppHarness) -> Vec<String> {
    rows(h).into_iter().map(|(label, ..)| label).collect()
}

#[test]
fn a_panel_column_s_header_menu_holds_the_four_entries_and_the_toolbar_s_does_not() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    // Layers is docked in the expanded column, Navigator in the column of icons.
    panel_docking::show_panel(&mut app, "layers", Some(true)).unwrap();
    let mut h = app_harness(app);
    let auto_show = |h: &AppHarness| h.state().session.prefs().workspace.auto_show_hidden_panels;

    let expanded = header_over(&h, Role::Tab, "Layers");
    press(&mut h, expanded, PointerButton::Secondary);
    assert_eq!(labels(&h), ["Collapse to Icons", AUTO_COLLAPSE, AUTO_SHOW, INTERFACE_OPTIONS]);
    let (_, checked, at) = rows(&h).swap_remove(2);
    assert!(checked && auto_show(&h), "checked while the preference is on");
    press(&mut h, at, PointerButton::Primary);
    assert!(!auto_show(&h), "the row turned the preference off");

    // The other column's menu follows the preference.
    let icons = header_over(&h, Role::Button, "Navigator");
    press(&mut h, icons, PointerButton::Secondary);
    assert_eq!(labels(&h), ["Expand Panels", AUTO_COLLAPSE, AUTO_SHOW, INTERFACE_OPTIONS]);
    assert!(!rows(&h)[2].1, "unchecked while the preference is off");
    h.key_press(egui::Key::Escape);
    h.run_steps(4);

    let toolbar = headers(&h)[0].center();
    assert!(toolbar.x < icons.x.min(expanded.x), "the toolbar has a header of its own");
    press(&mut h, toolbar, PointerButton::Secondary);
    assert_eq!(labels(&h), [AUTO_COLLAPSE], "the toolbar's header menu gained no entry");
}
