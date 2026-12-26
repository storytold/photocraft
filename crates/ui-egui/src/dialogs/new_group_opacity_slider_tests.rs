//! #25807: the New Group dialog's Opacity field has the arrow that opens a 0-100 % slider, as New Layer's does; the
//! arrow is no Tab stop, typed values past the ends are held to them with the range alert New Layer gives, and hovering the field shows the range.

use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use super::NEW_GROUP;
use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

const RANGE: &str = "Minimum: 0, Maximum: 100";

/// A document with the New Group dialog open over it.
fn dialog() -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 16, "height": 16})).unwrap();
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, NEW_GROUP, json!({})).unwrap();
    let mut h = Harness::builder()
        .with_size(egui::vec2(1280.0, 800.0))
        .with_max_steps(64)
        .with_context(ctx)
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h.run_steps(4);
    h
}

fn opacity(h: &H) -> f64 {
    h.get_by_role_and_label(Role::SpinButton, "Opacity").accesskit_node().numeric_value().expect("the Opacity field has a number")
}

/// OK on the dialog; the opacity of the group it makes, in percent.
fn ok_percent(mut h: H) -> f64 {
    let id = crate::new_layer_ui::testing::top(h.state());
    let ctx = h.ctx.clone();
    crate::dialogs::confirm(h.state_mut(), &ctx, id).unwrap();
    let doc = &h.state().session.active().unwrap().doc;
    let group = doc.walk().into_iter().map(|(_, _, l)| l).find(|l| l.is_group()).expect("OK makes a group");
    f64::from(group.opacity) * 100.0
}

/// Types `text` over the Opacity field's value and leaves the field with Tab; whether a range alert came up (it is
/// answered with OK, so the dialog is on top again).
fn type_opacity(h: &mut H, text: &str) -> bool {
    let id = crate::new_layer_ui::testing::top(h.state());
    h.get_by_role_and_label(Role::SpinButton, "Opacity").click();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_steps(1);
    h.event(egui::Event::Text(text.to_owned()));
    h.run_steps(1);
    h.key_press(egui::Key::Tab);
    h.run_steps(4);
    let alerted = crate::new_layer_ui::testing::top(h.state()) != id;
    let ctx = h.ctx.clone();
    for _ in 0..3 {
        let top = crate::new_layer_ui::testing::top(h.state());
        if top == id {
            break;
        }
        crate::dialogs::confirm(h.state_mut(), &ctx, top).unwrap();
        h.run_steps(2);
    }
    alerted
}

#[test]
fn the_arrow_opens_a_slider_that_sets_the_field_live_and_ok_uses_its_whole_percent() {
    let mut h = dialog();
    assert_eq!(h.query_all_by_role(Role::Slider).count(), 0, "no slider until the arrow is clicked");
    h.get_by_role_and_label(Role::Button, "Slider").click();
    h.run_steps(4);
    let start = opacity(&h);

    let track = h.get_by_role(Role::Slider).rect();
    let at = |fraction: f32| egui::pos2(track.left() + track.width() * fraction, track.center().y);
    h.hover_at(at(0.9));
    h.drag_at(at(0.9));
    h.run_steps(2);
    h.hover_at(at(0.4));
    h.run_steps(2);
    let dragged = opacity(&h);
    assert!(dragged < start, "dragging left lowers the field live, {start} to {dragged}");
    h.drop_at(at(0.4));
    h.run_steps(2);
    let value = opacity(&h);
    assert_eq!(value.fract(), 0.0, "whole percents, got {value}");

    // A click outside the popup closes it and keeps the value.
    h.get_by_role_and_label(Role::TextInput, "Name").click();
    h.run_steps(4);
    assert_eq!(h.query_all_by_role(Role::Slider).count(), 0, "a click outside closes the slider");
    assert_eq!(opacity(&h), value);
    let made = ok_percent(h);
    assert!((made - value).abs() < 1e-3, "the group's opacity {made} % is the field's {value} %");
}

#[test]
fn tab_skips_the_slider_arrow() {
    let mut h = dialog();
    h.get_by_role_and_label(Role::SpinButton, "Opacity").click();
    h.run_steps(2);
    assert!(h.get_by_role_and_label(Role::SpinButton, "Opacity").is_focused());
    h.key_press(egui::Key::Tab);
    h.run_steps(2);
    assert!(!h.get_by_role_and_label(Role::SpinButton, "Opacity").is_focused(), "Tab leaves the field");
    assert!(!h.get_by_role_and_label(Role::Button, "Slider").is_focused(), "Tab passes over the arrow");
}

#[test]
fn typed_values_past_the_ends_are_held_to_them_and_say_the_range() {
    for (typed, held) in [("150", 100.0), ("-5", 0.0), ("50", 50.0)] {
        let mut h = dialog();
        let alerted = type_opacity(&mut h, typed);
        assert_eq!(alerted, held != 50.0, "{typed:?} brings the range alert only when past an end");
        assert_eq!(opacity(&h), held, "{typed:?} shows {held}");
        let made = ok_percent(h);
        assert!((made - held).abs() < 1e-3, "{typed:?} makes a group at {held} %, got {made}");
    }
}

#[test]
fn hovering_the_opacity_field_shows_its_range() {
    let mut h = dialog();
    let shows = |h: &H| h.query_all_by_role(Role::Tooltip).any(|n| n.accesskit_node().label().as_deref() == Some(RANGE));
    assert!(!shows(&h), "no tooltip before the hover");
    let field = h.get_by_role_and_label(Role::SpinButton, "Opacity").rect().center();
    h.hover_at(field);
    h.run_steps(45);
    assert!(shows(&h), "hovering the Opacity field shows {RANGE:?}");
}
