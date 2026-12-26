//! #27794: a right click on a document tab opens the tab menu at the pointer, in the main tab bar and in a pane's
//! (real app).

use egui::accesskit::Role;
use egui::{Event, Modifiers, PointerButton, Pos2, Rect, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::theme::AppTheme;

type H = Harness<'static, Box<PhotocraftApp>>;

/// The app with three documents, the last one active.
fn harness() -> H {
    let mut h = Harness::builder().with_size(vec2(1600.0, 900.0)).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, AppTheme::pro());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        for n in 1..=3 {
            app.run("file.new", json!({"width": 400, "height": 300, "name": format!("doc{n}.png")})).unwrap();
        }
        app
    });
    h.run_steps(4);
    h
}

fn tab_rect(h: &H, name: &str) -> Rect {
    h.query_all_by_role(Role::Tab).find(|n| n.accesskit_node().label().is_some_and(|label| label.contains(name))).expect("the document's tab").rect()
}

/// Right clicks at `at`, and returns where the tab menu opened before dismissing it.
fn menu_origin(h: &mut H, at: Pos2) -> Pos2 {
    h.event(Event::PointerMoved(at));
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos: at, button: PointerButton::Secondary, pressed, modifiers: Modifiers::NONE });
    }
    h.run_steps(4);
    let origin = h
        .query_all_by_role(Role::Menu)
        .find(|n| n.accesskit_node().label().is_some_and(|label| label.contains("Document Tab")))
        .expect("the tab menu")
        .rect()
        .min;
    h.key_press(egui::Key::Escape);
    h.run_steps(4);
    origin
}

/// Two right clicks on the tab of an inactive document open the menu as far apart as the clicks.
fn assert_menu_follows_pointer(h: &mut H) {
    let active = h.state().session.active_index();
    let tab = tab_rect(h, "doc1.png");
    let first = tab.min + tab.size() * vec2(0.3, 0.3);
    let second = tab.min + tab.size() * vec2(0.7, 0.7);
    let moved = menu_origin(h, second) - menu_origin(h, first);
    assert!((moved - (second - first)).length() < 2.0, "the menu moved by {moved:?}, the pointer by {:?}", second - first);
    assert_eq!(h.state().session.active_index(), active, "a right click does not activate the tab");
}

#[test]
fn the_tab_menu_opens_at_the_pointer() {
    assert_menu_follows_pointer(&mut harness());
}

#[test]
fn a_panes_tab_menu_opens_at_the_pointer() {
    let mut h = harness();
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "window.arrange.threeUpVertical", json!({})).unwrap();
    h.run_steps(4);
    assert_menu_follows_pointer(&mut h);
}
