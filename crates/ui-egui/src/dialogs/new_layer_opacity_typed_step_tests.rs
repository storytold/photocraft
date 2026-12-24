//! #19641: Up and Down in the New Layer dialog's Opacity field step the number typed there, not the value committed
//! before it, as measured in the reference application: with 51 committed, "33.6" (the region's decimal mark) and Up
//! gives 35, Down 33; an empty field and Up gives 1; text that is no number steps the previous value. After each step
//! the whole text is selected, so typing replaces it.

use craft::ui::dialog::DialogId;
use egui::Key;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use super::COMMAND;
use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

/// A document with the New Layer dialog open over it, its Opacity field committed at 51 %. The menu is invoked after
/// the first frames, as in the app, so the dialog reads numbers in the region the context was set up with.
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
    super::testing::set(h.state_mut(), id, "opacity", json!(51.0)).unwrap();
    h.run_steps(2);
    assert_eq!(opacity(&h), Some(51.0), "the field starts at 51");
    (h, id)
}

fn opacity(h: &H) -> Option<f64> {
    h.get_by_role_and_label(Role::SpinButton, "Opacity").accesskit_node().numeric_value()
}

/// The region's decimal mark, as the field reads it.
fn decimal(h: &H) -> char {
    craft::ui::runtime::env::Env::of_root(&h.ctx).units().reader(None).decimal_separator()
}

/// Focuses the Opacity field, replaces its text with `text` (clears it when empty) without committing it, and
/// presses `key`.
fn type_then(h: &mut H, text: &str, key: Key) {
    h.get_by_role_and_label(Role::SpinButton, "Opacity").click();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, Key::A);
    h.run_steps(1);
    h.key_press(Key::Backspace);
    h.run_steps(1);
    if !text.is_empty() {
        h.event(egui::Event::Text(text.to_owned()));
        h.run_steps(1);
    }
    h.key_press(key);
    h.run_steps(2);
}

/// OK on the dialog; the opacity of the layer it makes, in percent.
fn ok_percent(mut h: H, id: DialogId) -> f64 {
    let ctx = h.ctx.clone();
    crate::dialogs::confirm(h.state_mut(), &ctx, id).unwrap();
    f64::from(h.state().session.active().unwrap().doc.layers.last().unwrap().opacity) * 100.0
}

#[test]
fn an_arrow_steps_the_typed_fraction_not_the_committed_value() {
    for (key, want) in [(Key::ArrowUp, 35.0), (Key::ArrowDown, 33.0)] {
        let (mut h, id) = dialog();
        let typed = format!("33{}6", decimal(&h));
        type_then(&mut h, &typed, key);
        assert_eq!(opacity(&h), Some(want), "51 committed, {typed:?} then {key:?}");
        let layer = ok_percent(h, id);
        assert!((layer - want).abs() < 1e-3, "OK makes the layer at the stepped {want} %, got {layer}");
    }
}

#[test]
fn up_on_an_empty_field_gives_one() {
    let (mut h, _) = dialog();
    type_then(&mut h, "", Key::ArrowUp);
    assert_eq!(opacity(&h), Some(1.0), "an empty field steps from blank");
}

#[test]
fn up_over_text_that_is_no_number_steps_the_previous_value() {
    let (mut h, _) = dialog();
    type_then(&mut h, "abc", Key::ArrowUp);
    assert_eq!(opacity(&h), Some(52.0), "\"abc\" then Up steps the committed 51");
}

#[test]
fn typing_after_a_step_replaces_the_whole_text() {
    for typed in ["30", "", "abc"] {
        let (mut h, id) = dialog();
        type_then(&mut h, typed, Key::ArrowUp);
        // The step selects the whole text: what is typed next replaces it instead of joining it.
        h.event(egui::Event::Text("7".to_owned()));
        h.run_steps(1);
        h.key_press(Key::Tab);
        h.run_steps(4);
        assert_eq!(opacity(&h), Some(7.0), "{typed:?}, Up, then 7 leaves 7");
        let layer = ok_percent(h, id);
        assert!((layer - 7.0).abs() < 1e-3, "OK makes the layer at 7 %, got {layer}");
    }
}
