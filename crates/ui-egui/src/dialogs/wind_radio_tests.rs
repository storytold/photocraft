//! Wind's Method and Direction controls (#32461).

use egui::accesskit::{Role, Toggled};
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use super::*;

const WIND: &str = "filter.stylize.wind";
type Harness = egui_kittest::Harness<'static, Box<PhotocraftApp>>;

fn harness() -> Harness {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
    let h = egui_kittest::Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(1200.0, 900.0))
        .build_ui_state(|ui, app| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h
}

fn selected(h: &Harness, name: &str) -> bool {
    h.get_by_role_and_label(Role::RadioButton, name).accesskit_node().toggled() == Some(Toggled::True)
}

#[test]
fn groups_show_in_order_and_remember_only_confirmed_choices() {
    let mut h = harness();
    let id = open(h.state_mut(), WIND).unwrap();
    h.run_steps(3);
    let names = ["Wind", "Blast", "Stagger", "From the Right", "From the Left"];
    let positions: Vec<_> = names.iter().map(|name| h.get_by_role_and_label(Role::RadioButton, name).rect().center()).collect();
    assert!(positions.windows(2).all(|p| p[0].y < p[1].y || (p[0].y == p[1].y && p[0].x < p[1].x)));
    assert!(selected(&h, "Wind") && selected(&h, "From the Right"));
    h.get_by_role_and_label(Role::RadioButton, "Blast").click();
    h.run_steps(3);
    h.get_by_role_and_label(Role::RadioButton, "From the Left").click();
    h.run_steps(3);
    let ctx = h.ctx.clone();
    crate::dialogs::confirm(h.state_mut(), &ctx, id).unwrap();
    h.run_steps(3);
    let id = open(h.state_mut(), WIND).unwrap();
    h.run_steps(3);
    assert!(selected(&h, "Blast") && selected(&h, "From the Left"));
    h.get_by_role_and_label(Role::RadioButton, "Stagger").click();
    h.run_steps(2);
    crate::dialogs::cancel(h.state_mut(), &ctx, id).unwrap();
    h.run_steps(3);
    open(h.state_mut(), WIND).unwrap();
    h.run_steps(3);
    assert!(selected(&h, "Blast") && selected(&h, "From the Left"));
}

#[test]
fn smart_filter_shows_its_own_choices() {
    let mut h = harness();
    let saved = json!({"method":"stagger", "direction":"fromLeft"});
    open_smart_edit(h.state_mut(), WIND, saved.as_object().unwrap(), Value::Null).unwrap();
    h.run_steps(3);
    assert!(selected(&h, "Stagger") && selected(&h, "From the Left"));
}
