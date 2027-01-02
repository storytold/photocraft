//! #30930: Protect skin tones is an icon toggle after the Protect list, not a checkbox with a text label.

use egui::accesskit::{Role, Toggled};
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use super::*;

type H = Harness<'static, Box<PhotocraftApp>>;

fn bar() -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let ctx = app.ctx().clone();
    app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.fill", json!({"color": "#c03020"})).unwrap();
    app.sync_views();
    begin(&mut app, &ctx).unwrap();
    crate::theme::install_fonts(app.ctx());
    crate::theme::apply(app.ctx(), &crate::theme::AppTheme::pro());
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(900.0, 300.0)).with_step_dt(1.0 / 60.0).build_ui_state(
        |ui, app: &mut Box<PhotocraftApp>| {
            ui.horizontal(|ui| {
                if let Some(t) = app.ui.transform.clone() {
                    fields(app, ui, &t);
                }
            });
        },
        app,
    );
    h.run_steps(4);
    h
}

fn skin(h: &H) -> bool {
    h.state().ui.transform.as_ref().and_then(|t| t.content_aware.as_ref()).map(|o| o.protect_skin_tones).expect("Content-Aware Scale options")
}

fn toggle(h: &H) -> egui_kittest::Node<'_> {
    h.get_by_label("Protect skin tones")
}

#[test]
fn skin_tones_is_an_icon_toggle_with_the_same_name_and_no_checkbox() {
    let h = bar();
    assert_eq!(h.query_all_by_role(Role::CheckBox).count(), 0, "no checkbox on the bar");
    assert_eq!(h.query_all_by_label("Protect skin tones").count(), 1, "one control with the name");
    let node = toggle(&h);
    assert_ne!(node.accesskit_node().role(), Role::CheckBox);
    assert_eq!(node.accesskit_node().toggled(), Some(Toggled::False), "off by default and says so to assistive tech");
    assert!(!skin(&h));
}

#[test]
fn a_click_switches_it_on_and_off_and_the_state_is_exposed_not_only_drawn() {
    let mut h = bar();
    toggle(&h).click();
    h.run_steps(3);
    assert!(skin(&h));
    assert_eq!(toggle(&h).accesskit_node().toggled(), Some(Toggled::True));
    toggle(&h).click();
    h.run_steps(3);
    assert!(!skin(&h));
}

#[test]
fn space_and_enter_work_it_by_keyboard() {
    for key in [egui::Key::Space, egui::Key::Enter] {
        let mut h = bar();
        toggle(&h).focus();
        h.run_steps(2);
        h.key_press(key);
        h.run_steps(3);
        assert!(skin(&h), "{key:?}");
    }
}

#[test]
fn the_protect_list_stays_enabled_while_it_is_on() {
    let mut h = bar();
    toggle(&h).click();
    h.run_steps(3);
    assert!(skin(&h));
    let list = h.get_by_label("Protect");
    assert!(!list.accesskit_node().is_disabled());
}

#[test]
fn hovering_it_shows_a_tooltip() {
    let mut h = bar();
    toggle(&h).hover();
    for _ in 0..40 {
        h.run_steps(2);
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(h.query_all_by_label("Protect skin tones").count() >= 2, "the tooltip repeats the name");
}
