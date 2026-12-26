//! #27825: a right click on an inactive tab of a panel opened from its icon opens that tab's menu, and the pop-out keeps
//! the panel it shows; its Close closes the clicked panel only. The dock's own cases are tested in craft-libs.

use egui::accesskit::Role;
use egui::{Event, Modifiers, PointerButton, Pos2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::input::shortcut_dispatch::tests::app_harness;
use crate::{PhotocraftApp, Services};

/// The panels of the group Layers is in.
fn layers_group(app: &PhotocraftApp) -> Vec<String> {
    let layout = app.ui.docking.layout();
    let place = layout.place(&"layers".to_owned()).expect("Layers stays docked");
    layout.group(&place).expect("its group").panels.clone()
}

fn click(h: &mut Harness<'_, Box<PhotocraftApp>>, at: Pos2, button: PointerButton) {
    h.event(Event::PointerMoved(at));
    h.run_steps(4);
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos: at, button, pressed, modifiers: Modifiers::NONE });
        h.run_steps(1);
    }
    // A popup opens a few passes after the request.
    h.run_steps(12);
}

#[test]
fn a_right_click_on_a_pop_outs_inactive_tab_opens_its_menu_and_keeps_the_shown_panel() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 40, "height": 30})).unwrap();
    app.run("window.panel.iconic", json!({"panel": "layers"})).unwrap();
    app.ui.flyout = Some("layers".to_owned());
    let mut h = app_harness(app);
    h.run_steps(4);
    let before = layers_group(h.state());
    assert!(before.contains(&"channels".to_owned()), "Channels is behind Layers: {before:?}");

    let tab = h.get_by_role_and_label(Role::Tab, "Channels").rect().center();
    click(&mut h, tab, PointerButton::Secondary);
    assert_eq!(h.state().ui.flyout.as_deref(), Some("layers"), "the pop-out keeps the panel it shows");
    let menu = h
        .query_all_by_role(Role::Menu)
        .find(|menu| menu.children_recursive().any(|row| row.accesskit_node().label().as_deref() == Some("Interface Options…")))
        .expect("the tab's menu is open");
    let labels: Vec<String> = menu.children_recursive().filter_map(|row| row.accesskit_node().label()).collect();
    for other in ["Minimize", "Collapse to Icons", "Expand Panels"] {
        assert!(!labels.iter().any(|label| label == other), "{other} is not in a pop-out tab's menu: {labels:?}");
    }
    let close = menu.get_by_label("Close").rect().center();

    click(&mut h, close, PointerButton::Primary);
    let rest: Vec<String> = before.into_iter().filter(|panel| panel != "channels").collect();
    assert_eq!(layers_group(h.state()), rest, "Close closes Channels only");
    assert_eq!(h.state().ui.flyout.as_deref(), Some("layers"), "and the pop-out stays open on Layers");
}
