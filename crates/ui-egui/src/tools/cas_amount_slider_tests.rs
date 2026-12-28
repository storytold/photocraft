//! #30927: Content-Aware Scale's Amount has an arrow that opens a 0-100 % popup slider.

use egui::accesskit::Role;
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
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(1600.0, 300.0)).with_step_dt(1.0 / 60.0).build_ui_state(
        |ui, app: &mut Box<PhotocraftApp>| {
            // The real options bar, which wraps the Amount field and decides where Escape goes.
            crate::panels::options_bar(app, ui);
            crate::dialogs::run(app, ui);
        },
        app,
    );
    h.run_steps(4);
    h
}

/// The whole app with a Content-Aware Scale box open: the options bar, the canvas and the window keys, so Escape goes
/// where it goes in the app.
fn app_with_box() -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.fill", json!({"color": "#c03020"})).unwrap();
    app.sync_views();
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(1400.0, 900.0)).with_step_dt(1.0 / 60.0).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        app
    });
    h.run_steps(4);
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, COMMAND, json!({})).unwrap();
    h.run_steps(4);
    assert!(h.state().ui.transform.is_some(), "the Content-Aware Scale box is open");
    h
}

fn amount(h: &H) -> f32 {
    h.state().ui.transform.as_ref().and_then(|t| t.content_aware.as_ref()).map(|o| o.amount).expect("Content-Aware Scale options")
}

fn open_slider(h: &mut H) {
    // The options bar's arrow is the topmost one; the whole app also has the Layers panel's.
    h.query_all_by_role_and_label(Role::Button, "Slider").min_by(|a, b| a.rect().top().total_cmp(&b.rect().top())).expect("the Amount arrow").click();
    h.run_steps(4);
}

fn slider(h: &H) -> egui_kittest::Node<'_> {
    h.query_all_by_role(Role::Slider).next().expect("the open slider")
}

#[test]
fn the_amount_has_an_arrow_that_opens_a_slider() {
    let mut h = bar();
    assert_eq!(h.query_all_by_role(Role::Slider).count(), 0, "closed at first");
    open_slider(&mut h);
    let node = slider(&h);
    assert!(node.accesskit_node().label().is_some_and(|l| !l.trim().is_empty()), "the slider has an accessible name");
    assert_eq!(node.accesskit_node().numeric_value(), Some(100.0), "the knob starts at the right end for 100 %");
    assert_eq!(amount(&h), 100.0, "the session amount stays 100 %");
}

#[test]
fn the_slider_sets_the_amount_by_keyboard() {
    let mut h = bar();
    open_slider(&mut h);
    slider(&h).focus();
    h.run_steps(2);
    h.key_press(egui::Key::Home);
    h.run_steps(3);
    assert_eq!(amount(&h), 0.0, "Home goes to 0 %");
    h.key_press(egui::Key::ArrowRight);
    h.run_steps(3);
    assert_eq!(amount(&h), 1.0, "an arrow key steps one percent");
    h.key_press(egui::Key::End);
    h.run_steps(3);
    assert_eq!(amount(&h), 100.0, "End goes to 100 %");
}

#[test]
fn escape_closes_the_slider_and_keeps_the_session() {
    let mut h = app_with_box();
    // The app has sliders of its own (the panels'); the popup's is the one that opens.
    let before: Vec<_> = h.query_all_by_role(Role::Slider).map(|n| n.accesskit_node().id()).collect();
    open_slider(&mut h);
    h.query_all_by_role(Role::Slider).find(|n| !before.contains(&n.accesskit_node().id())).expect("the open slider").focus();
    h.run_steps(2);
    h.key_press(egui::Key::Escape);
    h.run_steps(4);
    assert_eq!(h.query_all_by_role(Role::Slider).count(), before.len(), "the first Escape closes the slider");
    assert!(h.state().ui.transform.is_some(), "the first Escape keeps the session");
    h.key_press(egui::Key::Escape);
    h.run_steps(4);
    assert!(h.state().ui.transform.is_none(), "the second Escape cancels the session");
}
