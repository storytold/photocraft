//! #31175: after a click on a check box or a pick from a list in Preferences, Enter is OK: the window closes and the
//! setting is stored. The window opens with the focus in the search field, which must not keep Enter then.

use egui::accesskit::Role;
use egui::{Key, Modifiers, vec2};
use egui_kittest::kittest::{NodeT as _, Queryable};
use egui_kittest::{Harness, Node};
use serde_json::{Value, json};

use super::shortcut_capture_tests::tap;
use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

fn window(page: &'static str) -> H {
    let mut h = Harness::builder().with_size(vec2(1280.0, 900.0)).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.background_jobs = false;
        super::open_preferences(&mut app, page);
        app
    });
    h.run_steps(4);
    h
}

fn click(h: &mut H, role: Role, label: &str) {
    h.get_by_role_and_label(role, label).click();
    h.run_steps(4);
}

fn saved(h: &mut H, path: &str) -> Value {
    h.state_mut().run("prefs.get", json!({"path": path})).expect("the setting")
}

#[test]
fn enter_after_a_check_box_stores_it_and_closes() {
    let mut h = window("general");
    let before = saved(&mut h, "general.skipTransformWhenPlacing");
    click(&mut h, Role::CheckBox, "Skip Transform when Placing");
    tap(&mut h, Key::Enter, Modifiers::NONE);
    h.run_steps(2);
    assert!(!super::window_open(h.state()), "Enter is OK");
    assert_ne!(saved(&mut h, "general.skipTransformWhenPlacing"), before, "the tick is stored");
}

#[test]
fn enter_after_a_pick_from_a_list_stores_it_and_closes() {
    let mut h = window("general");
    let before = saved(&mut h, "general.imageInterpolation");
    click(&mut h, Role::ComboBox, "Image Interpolation");
    let nearest = |node: &Node<'_>| node.accesskit_node().label().is_some_and(|label| label.starts_with("Nearest"));
    h.query_all_by_role(Role::ListBoxOption).find(nearest).expect("the open list's entry").click();
    h.run_steps(4);
    assert!(super::window_open(h.state()), "a pick leaves the window open");
    assert_eq!(saved(&mut h, "general.imageInterpolation"), before, "nothing is stored before OK");
    tap(&mut h, Key::Enter, Modifiers::NONE);
    h.run_steps(2);
    assert!(!super::window_open(h.state()), "Enter on the closed list is OK");
    assert_ne!(saved(&mut h, "general.imageInterpolation"), before, "the pick is stored");
}

/// The Cursors page is drawn by the app, not by the shared window's rows.
#[test]
fn enter_after_a_radio_button_on_a_page_the_app_draws_stores_it_and_closes() {
    let mut h = window("cursors");
    let before = saved(&mut h, "cursors.painting");
    click(&mut h, Role::RadioButton, "Full Size Brush Tip");
    tap(&mut h, Key::Enter, Modifiers::NONE);
    h.run_steps(2);
    assert!(!super::window_open(h.state()), "Enter is OK");
    assert_ne!(saved(&mut h, "cursors.painting"), before, "the pick is stored");
}
