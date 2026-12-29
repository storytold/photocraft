//! #29844: Alt + Reset in the Fibers dialog goes back to the values and the pattern it opened with.

use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::{Value, json};

use crate::PhotocraftApp;

const ID: &str = "filter.render.fibers";

type App = Harness<'static, Box<PhotocraftApp>>;

/// The app with a small grey picture and its dialogs on screen.
fn app() -> App {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.use_en_us_number_region_in_raw_ui();
    app.run("file.new", json!({"width": 60, "height": 40, "background": "#808080"})).unwrap();
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(1000.0, 900.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h.run_steps(2);
    h
}

fn open(h: &mut App) -> DialogId {
    let id = crate::filter_dialog::open(h.state_mut(), ID).expect("the dialog opens");
    h.run_steps(4);
    id
}

/// The dialog's value `key`, as the command gets it.
fn value(h: &App, id: DialogId, key: &str) -> Value {
    let dialog = h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("the dialog is open");
    crate::filter_dialog::command_params(ID, dialog.fields())[key].clone()
}

/// Sets a value as `ui.dialog.set` does; false when the dialog refuses it.
fn set(h: &mut App, id: DialogId, key: &str, value: Value) -> bool {
    let ctx = h.ctx.clone();
    let took = h.state_mut().framework.dialogs.set_json_field(&ctx, id, key, value).is_ok();
    h.run_steps(2);
    took
}

fn press(h: &mut App, label: &str) {
    h.get_by_role_and_label(Role::Button, label).click();
    h.run_steps(6);
}

/// Variance, Strength and the seed.
fn values(h: &App, id: DialogId) -> [f64; 3] {
    ["variance", "strength", "seed"].map(|key| value(h, id, key).as_f64().unwrap())
}

fn set_all(h: &mut App, id: DialogId, values: [i64; 3]) {
    for (key, value) in ["variance", "strength", "seed"].into_iter().zip(values) {
        assert!(set(h, id, key, json!(value)), "{key}");
    }
}

/// Alt turns Cancel into Reset.
fn alt_reset(h: &mut App) {
    h.get_by_role_and_label(Role::Button, "Cancel").click_modifiers(egui::Modifiers::ALT);
    h.run_steps(4);
}

#[test]
fn reset_returns_to_the_opening_values() {
    let mut h = app();
    // The first use.
    let id = open(&mut h);
    let first = values(&h, id);
    assert_eq!(first[..2], [16.0, 4.0]);
    set_all(&mut h, id, [64, 64, 99]);
    alt_reset(&mut h);
    assert_eq!(values(&h, id), first);
    set_all(&mut h, id, [30, 10, 607_567]);
    press(&mut h, "OK");

    // Values from a cancelled dialog are not what Reset returns to.
    let id = open(&mut h);
    set_all(&mut h, id, [5, 6, 7]);
    press(&mut h, "Cancel");

    let id = open(&mut h);
    let opened = values(&h, id);
    assert_eq!(opened[..2], [30.0, 10.0]);
    assert!(![7.0, 607_567.0].contains(&opened[2]), "a new seed after a Cancel (#29838)");
    set_all(&mut h, id, [64, 1, 3]);
    alt_reset(&mut h);
    assert_eq!(values(&h, id), opened, "and the dialog stays open");
}

#[test]
fn reset_while_editing_a_smart_filter_returns_to_its_values() {
    let mut h = app();
    let app = h.state_mut();
    app.run("layer.new.layerFromBackground", json!({})).unwrap();
    app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    let stored = json!({"variance": 20, "strength": 7, "seed": 1234});
    let id = crate::filter_dialog::open_smart_edit(app, ID, stored.as_object().unwrap(), Value::Null).expect("the smart filter opens");
    h.run_steps(4);
    assert_eq!(values(&h, id), [20.0, 7.0, 1234.0]);
    set_all(&mut h, id, [64, 1, 3]);
    alt_reset(&mut h);
    assert_eq!(values(&h, id), [20.0, 7.0, 1234.0]);
}
