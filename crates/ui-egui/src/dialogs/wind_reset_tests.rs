//! Wind Reset restores the values the dialog opened with (#32463).

use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::{Value, json};

use super::*;

const WIND: &str = "filter.stylize.wind";
type App = Harness<'static, Box<PhotocraftApp>>;

fn harness() -> App {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
    let h = Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(1200.0, 900.0)).build_ui_state(|ui, app| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h
}

fn params(h: &App, id: DialogId) -> Value {
    let dialog = h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("dialog is open");
    command_params(WIND, dialog.fields())
}

fn set(h: &mut App, id: DialogId, key: &str, value: Value) {
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, key, value).unwrap();
    h.run_steps(2);
}

fn reset(h: &mut App) {
    h.event(egui::Event::ModifiersChanged(egui::Modifiers::ALT));
    h.run_steps(2);
    let pos = h.get_by_label("Reset").rect().center();
    h.event(egui::Event::PointerMoved(pos));
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::ALT });
        h.run_steps(1);
    }
    h.event(egui::Event::ModifiersChanged(egui::Modifiers::NONE));
    h.run_steps(3);
}

#[test]
fn wind_reset_restores_first_use_and_last_confirmed_settings() {
    let mut h = harness();
    let first = open(h.state_mut(), WIND).unwrap();
    h.run_steps(3);
    let defaults = params(&h, first);
    set(&mut h, first, "method", json!("blast"));
    set(&mut h, first, "direction", json!("fromLeft"));
    reset(&mut h);
    assert_eq!(params(&h, first), defaults);

    set(&mut h, first, "method", json!("blast"));
    set(&mut h, first, "direction", json!("fromLeft"));
    set(&mut h, first, "seed", json!(7));
    let ctx = h.ctx.clone();
    crate::dialogs::confirm(h.state_mut(), &ctx, first).unwrap();
    h.run_steps(3);
    let next = open(h.state_mut(), WIND).unwrap();
    h.run_steps(3);
    let opening = params(&h, next);
    assert_eq!(opening["method"], "blast");
    assert_eq!(opening["direction"], "fromLeft");
    set(&mut h, next, "method", json!("wind"));
    set(&mut h, next, "direction", json!("fromRight"));
    set(&mut h, next, "seed", json!(19));
    reset(&mut h);
    assert_eq!(params(&h, next), opening);
}

#[test]
fn wind_smart_filter_reset_restores_recorded_settings() {
    let mut h = harness();
    let recorded = json!({"method":"blast", "direction":"fromLeft", "seed":7});
    let id = open_smart_edit(h.state_mut(), WIND, recorded.as_object().unwrap(), Value::Null).unwrap();
    h.run_steps(3);
    let opening = params(&h, id);
    set(&mut h, id, "method", json!("wind"));
    set(&mut h, id, "direction", json!("fromRight"));
    set(&mut h, id, "seed", json!(19));
    reset(&mut h);
    assert_eq!(params(&h, id), opening);
}
