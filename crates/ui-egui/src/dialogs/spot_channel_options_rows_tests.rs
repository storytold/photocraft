//! #32122: a spot channel's options open as "Spot Channel Options" with Name and the group Ink Characteristics (Color,
//! Solidity %), without the Color Indicates choices; New Spot Channel has the same group; an alpha channel's options
//! are as before.

use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use super::{open, open_new_spot};
use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

/// `Alpha 1` (index 0) and the spot channel `Ink` (index 1, green, 40 %).
fn harness() -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 16, "height": 16})).unwrap();
    app.run("channel.new", json!({})).unwrap();
    app.run("channel.newSpot", json!({"name": "Ink", "color": "#00ff00", "solidity": 40})).unwrap();
    let harness = Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(900.0, 750.0)).build_ui_state(
        |ui, app: &mut Box<PhotocraftApp>| {
            if ui.ctx().fonts(|fonts| fonts.families().contains(&egui::FontFamily::Name("medium".into()))) {
                crate::dialogs::run(app, ui);
            }
        },
        app,
    );
    PhotocraftApp::setup_context(&harness.ctx, Default::default());
    harness
}

fn show(h: &mut H, opener: impl FnOnce(&mut PhotocraftApp)) {
    opener(h.state_mut());
    h.run_steps(4);
}

fn has(h: &H, label: &str) -> bool {
    h.query_all_by_label(label).next().is_some()
}

fn choices(h: &H) -> usize {
    h.query_all_by_role(Role::RadioButton).count()
}

fn solidity(h: &H) -> Option<f64> {
    h.query_by_role(Role::SpinButton).and_then(|n| n.accesskit_node().numeric_value())
}

#[test]
fn a_spot_channels_options_have_the_spot_title_the_group_and_no_choices() {
    let mut h = harness();
    show(&mut h, |app| {
        open(app, &json!(1)).unwrap();
    });
    assert!(has(&h, "Spot Channel Options"));
    assert!(has(&h, "Ink Characteristics"));
    assert!(!has(&h, "Color Indicates"));
    assert_eq!(choices(&h), 0);
    assert!(has(&h, "Name") && has(&h, "Color") && has(&h, "Solidity"));
    assert_eq!(solidity(&h), Some(40.0));
}

#[test]
fn new_spot_channel_has_the_group() {
    let mut h = harness();
    show(&mut h, |app| {
        open_new_spot(app).unwrap();
    });
    assert!(has(&h, "New Spot Channel"));
    assert!(has(&h, "Ink Characteristics"));
    assert_eq!(choices(&h), 0);
}

#[test]
fn an_alpha_channels_options_are_unchanged() {
    let mut h = harness();
    show(&mut h, |app| {
        open(app, &json!(0)).unwrap();
    });
    assert!(has(&h, "Channel Options"));
    assert!(!has(&h, "Spot Channel Options"));
    assert!(!has(&h, "Ink Characteristics"));
    assert_eq!(choices(&h), 3);
    assert!(has(&h, "Opacity"));
}

fn press_ok(h: &mut H) {
    h.get_by_label("OK").click();
    h.run_steps(4);
    assert!(h.state().framework.dialogs.is_empty());
}

#[test]
fn ok_on_a_spot_channel_leaves_it_a_spot_channel_with_the_edited_solidity() {
    let mut h = harness();
    let id = open(h.state_mut(), &json!(1)).unwrap();
    h.run_steps(4);
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, "opacity", json!(70.0)).unwrap();
    h.run_steps(2);
    press_ok(&mut h);
    let ch = h.state().session.active().unwrap().doc.channels[1].clone();
    assert_eq!(ch.name, "Ink");
    assert_eq!(ch.spot.map(|(ink, s)| (ink.to_rgb(), (s * 100.0).round())), Some(([0.0, 1.0, 0.0], 70.0)));
}

/// Automation can still turn a spot channel back into an alpha channel.
#[test]
fn channel_options_params_still_turn_a_spot_channel_into_an_alpha_channel() {
    let mut h = harness();
    let r: Result<Value, _> = h.state_mut().run("channel.options", json!({"channel": 1, "indicates": "masked"})).map(|_| Value::Null);
    r.unwrap();
    assert!(h.state().session.active().unwrap().doc.channels[1].spot.is_none());
}
