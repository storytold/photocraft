//! #17372: what the New Layer dialog's Opacity field makes of typed text, as measured in the reference application:
//! whole percents (a fraction rounds, with the region's decimal mark), an empty field is 0 %, values past the ends
//! are held to 0-100 %, and text that is no number keeps the previous value.

use craft::ui::dialog::DialogId;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use super::COMMAND;
use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

/// A document with the New Layer dialog open over it, and the dialog's id. The menu is invoked after the first frames,
/// as in the app, so the dialog reads numbers in the region the context was set up with.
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
    (h, id)
}

/// The region's decimal mark, as the field reads it: the tests type fractions with it.
fn decimal(h: &H) -> char {
    craft::ui::runtime::env::Env::of_root(&h.ctx).units().reader(None).decimal_separator()
}

/// The number the Opacity field holds.
fn shown(h: &H) -> Option<f64> {
    h.get_by_role_and_label(Role::SpinButton, "Opacity").accesskit_node().numeric_value()
}

/// Selects the Opacity field's text, replaces it with `text` (clears it when empty) and leaves the field with Tab.
/// A range alert the value brings is answered with OK, so the dialog is on top again.
fn type_opacity(h: &mut H, id: DialogId, text: &str) {
    h.get_by_role_and_label(Role::SpinButton, "Opacity").click();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_steps(1);
    h.key_press(egui::Key::Backspace);
    h.run_steps(1);
    if !text.is_empty() {
        h.event(egui::Event::Text(text.to_owned()));
        h.run_steps(1);
    }
    h.key_press(egui::Key::Tab);
    h.run_steps(4);
    let ctx = h.ctx.clone();
    for _ in 0..3 {
        let top = super::testing::top(h.state());
        if top == id {
            break;
        }
        crate::dialogs::confirm(h.state_mut(), &ctx, top).unwrap();
        h.run_steps(2);
    }
}

/// OK on the dialog; the opacity of the layer it makes, in percent.
fn ok_percent(mut h: H, id: DialogId) -> f64 {
    let ctx = h.ctx.clone();
    let layers = h.state().session.active().unwrap().doc.layers.len();
    crate::dialogs::confirm(h.state_mut(), &ctx, id).unwrap();
    let doc = &h.state().session.active().unwrap().doc;
    assert_eq!(doc.layers.len(), layers + 1, "OK made the layer");
    f64::from(doc.layers.last().unwrap().opacity) * 100.0
}

/// What the field shows and the opacity of the layer OK makes, after typing `typed` over a field holding `from`
/// (the dialog's 100 % when `from` is empty). Each `.` in the typed text stands for the region's decimal mark.
fn made_from(from: &str, typed: &str) -> (Option<f64>, f64) {
    let (mut h, id) = dialog();
    let mark = decimal(&h).to_string();
    if !from.is_empty() {
        type_opacity(&mut h, id, from);
    }
    type_opacity(&mut h, id, &typed.replace('.', &mark));
    let field = shown(&h);
    (field, ok_percent(h, id))
}

#[test]
fn a_typed_fraction_rounds_to_a_whole_percent() {
    for (typed, whole) in [("33.6", 34.0), ("33.4", 33.0)] {
        let (field, layer) = made_from("60", typed);
        assert_eq!(field, Some(whole), "{typed:?} shows the whole percent");
        assert!((layer - whole).abs() < 1e-3, "{typed:?} makes a layer at {whole} %, got {layer}");
    }
}

/// The control surface sets the field as typing does: a fraction makes a layer at the whole percent.
#[test]
fn a_fraction_set_by_automation_makes_a_whole_percent_layer() {
    let (mut h, id) = dialog();
    super::testing::set(h.state_mut(), id, "opacity", json!(33.6)).unwrap();
    h.run_steps(2);
    let layer = ok_percent(h, id);
    assert!((layer - 34.0).abs() < 1e-3, "33.6 makes a layer at 34 %, got {layer}");
}

#[test]
fn a_cleared_field_is_zero_percent() {
    let (field, layer) = made_from("60", "");
    assert_eq!(field, Some(0.0), "the cleared field reads 0");
    assert!(layer.abs() < 1e-3, "a cleared field makes a layer at 0 %, got {layer}");
}

#[test]
fn values_past_the_ends_are_held_to_the_range_and_text_keeps_the_previous_value() {
    let (_, high) = made_from("60", "150");
    assert!((high - 100.0).abs() < 1e-3, "150 makes a layer at 100 %, got {high}");
    let (_, low) = made_from("60", "-5");
    assert!(low.abs() < 1e-3, "-5 makes a layer at 0 %, got {low}");
    let (_, kept) = made_from("60", "abc");
    assert!((kept - 60.0).abs() < 1e-3, "\"abc\" keeps the 60 % typed before, got {kept}");
}
