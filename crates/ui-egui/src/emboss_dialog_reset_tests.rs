//! #29772: Alt + Reset in Emboss restores the three values the dialog opened with.

use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;

use crate::PhotocraftApp;

type App = Harness<'static, Box<PhotocraftApp>>;
const EMBOSS: &str = "filter.stylize.emboss";
const ROWS: [&str; 3] = ["angle", "height", "amount"];

fn harness() -> App {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 32, "height": 32, "background": "white"})).unwrap();
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(1000.0, 720.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h.run_steps(2);
    h
}

fn change(h: &mut App, id: DialogId, values: [i32; 3]) {
    let ctx = h.ctx.clone();
    for (key, value) in ROWS.into_iter().zip(values) {
        h.state_mut().framework.dialogs.set_json_field(&ctx, id, key, json!(value)).unwrap();
    }
    h.run_steps(3);
    assert_values(h, id, values);
}

fn assert_values(h: &App, id: DialogId, values: [i32; 3]) {
    let dialog = h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("Emboss stays open");
    assert_eq!(ROWS.map(|key| dialog.fields().number(key).unwrap()), values.map(f64::from));
}

fn check_reset(h: &mut App, id: DialogId, opening: [i32; 3]) {
    h.run_steps(4);
    assert_values(h, id, opening);
    change(h, id, [90, 12, 70]);
    h.get_by_label("Cancel").click_modifiers(egui::Modifiers::ALT);
    h.run_steps(4);
    assert_values(h, id, opening);
}

#[test]
fn reset_restores_first_use_then_the_last_confirmation_even_after_cancel() {
    let mut h = harness();
    let id = crate::filter_dialog::open(h.state_mut(), EMBOSS).unwrap();
    check_reset(&mut h, id, [135, 3, 100]);
    change(&mut h, id, [30, 7, 250]);
    h.get_by_label("OK").click();
    h.run_steps(6);

    let id = crate::filter_dialog::open(h.state_mut(), EMBOSS).unwrap();
    h.run_steps(4);
    change(&mut h, id, [-60, 2, 175]);
    h.get_by_label("Cancel").click();
    h.run_steps(4);
    let id = crate::filter_dialog::open(h.state_mut(), EMBOSS).unwrap();
    check_reset(&mut h, id, [30, 7, 250]);
}

#[test]
fn reset_uses_the_smart_filters_stored_values() {
    let mut h = harness();
    let stored = json!({"angle": 45, "height": 6, "amount": 180});
    h.state_mut().run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    h.state_mut().run(EMBOSS, stored.clone()).unwrap();
    let layer = h.state().session.active().unwrap().active_layer.unwrap();
    let target = crate::smart_filter_dialog::target(h.state(), layer, 0).unwrap();
    let id = crate::filter_dialog::open_smart_edit(h.state_mut(), EMBOSS, stored.as_object().unwrap(), target).unwrap();
    check_reset(&mut h, id, [45, 6, 180]);
}
