//! #19643: hovering the New Layer dialog's Opacity field, or the knob of its popup slider, shows its range,
//! "Minimum: 0%, Maximum: 100%", as in the reference application.

use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use super::COMMAND;
use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

const RANGE: &str = "Minimum: 0%, Maximum: 100%";

/// A document with the New Layer dialog open over it.
fn dialog() -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 16, "height": 16})).unwrap();
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, COMMAND, json!({})).unwrap();
    let mut h = Harness::builder()
        .with_size(egui::vec2(1280.0, 800.0))
        .with_max_steps(64)
        .with_context(ctx)
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h.run_steps(4);
    h
}

fn shows_range(h: &H) -> bool {
    h.query_all_by_role(Role::Tooltip).any(|node| node.accesskit_node().label().as_deref() == Some(RANGE))
}

#[test]
fn hovering_the_opacity_field_shows_its_range() {
    let mut h = dialog();
    assert!(!shows_range(&h), "no tooltip before the hover");
    let field = h.get_by_role_and_label(Role::SpinButton, "Opacity").rect().center();
    h.hover_at(field);
    // Let the real tooltip delay pass on the harness clock.
    h.run_steps(45);
    assert!(shows_range(&h), "hovering the Opacity field shows {RANGE:?}");
}

#[test]
fn hovering_the_popup_sliders_knob_shows_its_range() {
    let mut h = dialog();
    h.get_by_role_and_label(Role::Button, "Slider").click();
    h.run_steps(4);
    // Opacity starts at 100 %, so the knob rests at the end of the track.
    let track = h.get_by_role(Role::Slider).rect();
    let knob = egui::pos2(track.right() - track.height() / 2.0, track.center().y);
    h.hover_at(knob);
    h.run_steps(45);
    assert!(shows_range(&h), "hovering the popup slider's knob shows {RANGE:?}");
}
