//! #19639: the step keys of the New Layer dialog's Opacity field, as measured in the reference application. In the
//! field Shift+Up and Shift+Down add or take ten from the value as it is (51 goes to 61, not 60), Alt+arrows step by
//! one and Alt+Down opens no slider, Page Up and Page Down do nothing; Up, Down and Ctrl+Up step by one. In the open
//! slider the arrows step by one, Shift+arrows by ten, Home and End go to the ends and the Page keys do nothing.

use craft::ui::dialog::DialogId;
use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use super::COMMAND;
use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

/// A document with the New Layer dialog open over it, its Opacity field set to `start` and focused.
fn dialog(start: f64) -> (H, DialogId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 16, "height": 16})).unwrap();
    let ctx = app.ctx().clone();
    crate::canvas::testing::not_a_mac(&ctx);
    let mut h = Harness::builder()
        .with_size(egui::vec2(1280.0, 800.0))
        .with_max_steps(64)
        .with_context(ctx.clone())
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h.run_steps(2);
    crate::menus::invoke(h.state_mut(), &ctx, COMMAND, json!({})).unwrap();
    let id = super::testing::top(h.state());
    h.run_steps(4);
    super::testing::set(h.state_mut(), id, "opacity", json!(start)).unwrap();
    h.run_steps(2);
    h.get_by_role_and_label(Role::SpinButton, "Opacity").click();
    h.run_steps(2);
    assert_eq!(opacity(&h), start, "the field starts at {start}");
    (h, id)
}

fn opacity(h: &H) -> f64 {
    h.get_by_role_and_label(Role::SpinButton, "Opacity").accesskit_node().numeric_value().expect("the Opacity field has a number")
}

fn press(h: &mut H, mods: Modifiers, key: Key) {
    h.key_press_modifiers(mods, key);
    h.run_steps(2);
}

fn slider_open(h: &H) -> bool {
    h.query_all_by_role(Role::Slider).count() > 0
}

#[test]
fn shift_arrows_add_or_take_ten_from_the_value_as_it_is_held_to_the_range() {
    for (start, key, want) in [(51.0, Key::ArrowUp, 61.0), (60.0, Key::ArrowDown, 50.0), (95.0, Key::ArrowUp, 100.0), (5.0, Key::ArrowDown, 0.0)] {
        let (mut h, _) = dialog(start);
        press(&mut h, Modifiers::SHIFT, key);
        assert_eq!(opacity(&h), want, "{start} Shift+{key:?}");
    }
    let (mut h, _) = dialog(97.0);
    press(&mut h, Modifiers::SHIFT, Key::ArrowUp);
    assert_eq!(opacity(&h), 100.0, "97 Shift+Up is held at 100");
    press(&mut h, Modifiers::SHIFT, Key::ArrowDown);
    assert_eq!(opacity(&h), 90.0, "100 Shift+Down");
}

#[test]
fn alt_arrows_step_by_one_and_open_no_slider_and_page_keys_do_nothing() {
    let (mut h, _) = dialog(51.0);
    for (mods, key, want) in [
        (Modifiers::NONE, Key::ArrowUp, 52.0),
        (Modifiers::NONE, Key::ArrowDown, 51.0),
        (Modifiers::COMMAND, Key::ArrowUp, 52.0),
        (Modifiers::ALT, Key::ArrowUp, 53.0),
        (Modifiers::ALT, Key::ArrowDown, 52.0),
        (Modifiers::NONE, Key::PageUp, 52.0),
        (Modifiers::NONE, Key::PageDown, 52.0),
        (Modifiers::NONE, Key::F4, 52.0),
    ] {
        press(&mut h, mods, key);
        assert_eq!(opacity(&h), want, "{mods:?} {key:?}");
        assert!(!slider_open(&h), "{mods:?} {key:?} opens no slider");
    }
}

#[test]
fn the_open_slider_steps_by_arrows_and_ends_and_ignores_page_keys() {
    let (mut h, id) = dialog(50.0);
    h.get_by_role_and_label(Role::Button, "Slider").click();
    h.run_steps(4);
    h.get_by_role(Role::Slider).click();
    h.run_steps(2);
    let before = opacity(&h);
    press(&mut h, Modifiers::NONE, Key::PageUp);
    press(&mut h, Modifiers::NONE, Key::PageDown);
    assert_eq!(opacity(&h), before, "Page Up and Page Down leave the slider's value");
    for (mods, key, want) in [
        (Modifiers::NONE, Key::Home, 0.0),
        (Modifiers::NONE, Key::ArrowUp, 1.0),
        (Modifiers::SHIFT, Key::ArrowUp, 11.0),
        (Modifiers::NONE, Key::End, 100.0),
        (Modifiers::NONE, Key::ArrowDown, 99.0),
        (Modifiers::SHIFT, Key::ArrowDown, 89.0),
    ] {
        press(&mut h, mods, key);
        assert_eq!(opacity(&h), want, "slider {mods:?} {key:?}");
    }
    let ctx = h.ctx.clone();
    crate::dialogs::confirm(h.state_mut(), &ctx, id).unwrap();
    let layer = h.state().session.active().unwrap().doc.layers.last().unwrap().opacity;
    assert!((f64::from(layer) * 100.0 - 89.0).abs() < 1e-3, "OK makes the layer at the stepped 89 %, got {layer}");
}
