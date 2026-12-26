//! #27837: a right click on the title bar of a floating panel window opens a menu of the whole window: Close ―
//! Collapse to Icons (Expand Panels while it is collapsed) · Auto-Collapse Iconic Panels · Auto-Show Hidden Panels ·
//! Interface Options…, and its Close closes every panel of the window.

use egui::accesskit::Role;
use egui::{Event, Modifiers, PointerButton, Pos2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use super::{PhotocraftApp, is_shown};
use crate::Services;
use crate::input::shortcut_dispatch::tests::app_harness;

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

fn press(h: &mut AppHarness, at: Pos2, button: PointerButton) {
    h.event(Event::PointerMoved(at));
    h.run_steps(4);
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos: at, button, pressed, modifiers: Modifiers::NONE });
        h.run_steps(1);
    }
    h.run_steps(12);
}

/// The rows of the menu a right click on the window's title bar opens, each with its centre.
fn title_menu(h: &mut AppHarness) -> Vec<(String, Pos2)> {
    let rects = |h: &AppHarness, name: &str| h.query_all_by_label(name).map(|node| node.rect()).collect::<Vec<_>>();
    // The title bar holds the window's double arrow, the one nearest to the tab or icon of Layers.
    let layers = rects(h, "Layers").into_iter().next().expect("the tab or icon of Layers").center();
    let arrows = [rects(h, "Collapse column to icons"), rects(h, "Expand column")].concat();
    let arrow = arrows.into_iter().map(|rect| rect.center()).min_by(|a, b| a.distance(layers).total_cmp(&b.distance(layers)));
    press(h, Pos2::new(layers.x, arrow.expect("the window's double arrow").y), PointerButton::Secondary);
    let menu = h.query_all_by_role(Role::Menu).next().expect("the title bar's menu opens");
    menu.children_recursive()
        .filter(|node| matches!(node.accesskit_node().role(), Role::MenuItem | Role::MenuItemCheckBox))
        .map(|node| (node.accesskit_node().label().unwrap_or_default().to_string(), node.rect().center()))
        .collect()
}

#[test]
fn a_floating_window_s_title_bar_menu_acts_on_the_window() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    let mut h = app_harness(app);
    let ctx = h.ctx.clone();
    for (command, params) in
        [("window.panel.float", json!({"panel": "layers"})), ("window.panel.move", json!({"panel": "channels", "anchor": "layers", "zone": "center"}))]
    {
        crate::menus::invoke(h.state_mut(), &ctx, command, params).expect(command);
    }
    h.run_steps(8);
    for toggle in ["Collapse to Icons", "Expand Panels"] {
        let rows = title_menu(&mut h);
        let labels: Vec<&str> = rows.iter().map(|(label, _)| label.as_str()).collect();
        assert_eq!(labels, ["Close", toggle, "Auto-Collapse Iconic Panels", "Auto-Show Hidden Panels", "Interface Options…"]);
        press(&mut h, rows[1].1, PointerButton::Primary);
    }
    let rows = title_menu(&mut h);
    assert_eq!(rows[1].0, "Collapse to Icons", "Expand Panels expanded the window again");
    press(&mut h, rows[0].1, PointerButton::Primary);
    assert!(!is_shown(h.state(), "layers") && !is_shown(h.state(), "channels"), "Close closes both panels of the window");
}
