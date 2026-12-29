//! #27813: a right click on a docked tab that is behind opens that tab's menu, without Minimize, and leaves the front
//! panel in front; its Close closes the clicked panel only. The dock's own cases are tested in craft-libs.

use egui::accesskit::Role;
use egui::{Event, Modifiers, PointerButton};
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::input::shortcut_dispatch::tests::app_harness;
use crate::panels::panel_docking;
use crate::{PhotocraftApp, Services};

/// The panels of the group Layers is in, and the one in front.
fn layers_group(app: &PhotocraftApp) -> (Vec<String>, String) {
    let layout = app.ui.docking.layout();
    let place = layout.place(&"layers".to_owned()).expect("Layers stays docked");
    let group = layout.group(&place).expect("its group");
    (group.panels.clone(), group.panels[group.active].clone())
}

#[test]
fn a_right_click_on_a_tab_behind_keeps_the_front_panel_and_closes_only_that_tab() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 40, "height": 30})).unwrap();
    panel_docking::show_panel(&mut app, "layers", Some(true)).unwrap();
    let mut h = app_harness(app);
    let (before, front) = layers_group(h.state());
    assert!(front == "layers" && before.contains(&"channels".to_owned()), "Channels is behind Layers: {before:?}");

    let at = h.get_by_role_and_label(Role::Tab, "Channels").rect().center();
    h.event(Event::PointerMoved(at));
    h.run_steps(4);
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos: at, button: PointerButton::Secondary, pressed, modifiers: Modifiers::NONE });
        h.run_steps(1);
    }
    // The popup opens a few passes after the request.
    h.run_steps(12);
    assert_eq!(layers_group(h.state()), (before.clone(), front.clone()), "the right click changes nothing in the group");
    let menu = h
        .query_all_by_role(Role::Menu)
        .find(|menu| menu.children_recursive().any(|row| row.accesskit_node().label().as_deref() == Some("Interface Options…")))
        .expect("the tab's menu is open");
    let labels: Vec<String> = menu.children_recursive().filter_map(|row| row.accesskit_node().label()).collect();
    assert!(!labels.iter().any(|label| label == "Minimize"), "only the front tab offers Minimize: {labels:?}");
    let close = menu.get_by_label("Close").rect().center();

    h.event(Event::PointerMoved(close));
    h.run_steps(4);
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos: close, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.run_steps(1);
    }
    h.run_steps(4);
    let rest: Vec<String> = before.into_iter().filter(|panel| panel != "channels").collect();
    assert_eq!(layers_group(h.state()), (rest, front), "Close closes Channels and Layers stays in front");
}
