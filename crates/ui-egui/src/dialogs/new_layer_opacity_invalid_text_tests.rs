//! #19646: what the New Layer dialog's Opacity field makes of typed text the region's number format does not read, as
//! measured in the reference application: text with a digit that does not fit the format ("33.6" where the decimal
//! mark is a comma, "33,6" where it is a point, "1,2,3") is 0 % and Enter makes the layer, "1e2" is 100 %, and text
//! without a number ("abc") keeps the previous value.

use craft::ui::dialog::DialogId;
use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use super::COMMAND;
use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

/// A document with the New Layer dialog open over it at 60 %, and the dialog's id. The menu is invoked after the first
/// frames, as in the app, so the dialog reads numbers in the region the context was set up with.
fn dialog() -> (H, DialogId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 16, "height": 16})).unwrap();
    let ctx = app.ctx().clone();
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
    super::testing::set(h.state_mut(), id, "opacity", json!(60.0)).unwrap();
    h.run_steps(2);
    (h, id)
}

/// The region's decimal mark and the other one, as the field reads them.
fn marks(h: &H) -> (char, char) {
    let decimal = craft::ui::runtime::env::Env::of_root(&h.ctx).units().reader(None).decimal_separator();
    (decimal, if decimal == ',' { '.' } else { ',' })
}

/// Types `text` over the Opacity field's value and presses Enter; the opacity in percent of the layer it made, or
/// `None` when the dialog is still open and made none.
fn enter_typed(h: &mut H, id: DialogId, text: &str) -> Option<f64> {
    h.get_by_role_and_label(Role::SpinButton, "Opacity").click();
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.run_steps(1);
    h.event(egui::Event::Text(text.to_owned()));
    h.run_steps(1);
    let layers = h.state().session.active().unwrap().doc.layers.len();
    h.key_press(Key::Enter);
    h.run_steps(4);
    let doc = &h.state().session.active().unwrap().doc;
    if h.state().framework.dialogs.stack().top() == Some(id) {
        assert_eq!(doc.layers.len(), layers, "{text:?}: the open dialog made no layer");
        return None;
    }
    assert_eq!(doc.layers.len(), layers + 1, "{text:?}: Enter made one layer");
    Some(f64::from(doc.layers.last().unwrap().opacity) * 100.0)
}

fn made(text: &str) -> Option<f64> {
    let (mut h, id) = dialog();
    enter_typed(&mut h, id, text)
}

#[test]
fn text_with_digits_in_the_other_number_format_makes_the_layer_at_zero_percent() {
    let (h, _) = dialog();
    let (_, other) = marks(&h);
    drop(h);
    for typed in [format!("33{other}6"), format!("12{other}0"), "1,2,3".to_owned()] {
        let layer = made(&typed).unwrap_or_else(|| panic!("{typed:?} + Enter makes the layer"));
        assert!(layer.abs() < 1e-3, "{typed:?} makes a layer at 0 %, got {layer}");
    }
}

#[test]
fn an_exponent_makes_the_layer_at_its_number() {
    let layer = made("1e2").expect("\"1e2\" + Enter makes the layer");
    assert!((layer - 100.0).abs() < 1e-3, "\"1e2\" makes a layer at 100 %, got {layer}");
}

/// Neighbours that keep today's behaviour: the region's own format reads as before, and text without a digit keeps the
/// previous value.
#[test]
fn the_regions_format_reads_as_before_and_text_without_a_digit_keeps_the_value() {
    let (h, _) = dialog();
    let (decimal, _) = marks(&h);
    drop(h);
    let layer = made(&format!("33{decimal}6")).expect("a fraction in the region's format makes the layer");
    assert!((layer - 34.0).abs() < 1e-3, "33{decimal}6 makes a layer at 34 %, got {layer}");

    // "abc" is no number: the field keeps 60 % when it is left, and OK makes the layer with it.
    let (mut h, id) = dialog();
    h.get_by_role_and_label(Role::SpinButton, "Opacity").click();
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.run_steps(1);
    h.event(egui::Event::Text("abc".to_owned()));
    h.run_steps(1);
    h.key_press(Key::Tab);
    h.run_steps(4);
    let kept = h.get_by_role_and_label(Role::SpinButton, "Opacity").accesskit_node().numeric_value();
    assert_eq!(kept, Some(60.0), "\"abc\" keeps the previous 60 %");
    let ctx = h.ctx.clone();
    crate::dialogs::confirm(h.state_mut(), &ctx, id).unwrap();
    let layer = f64::from(h.state().session.active().unwrap().doc.layers.last().unwrap().opacity) * 100.0;
    assert!((layer - 60.0).abs() < 1e-3, "OK makes the layer at the kept 60 %, got {layer}");
}
