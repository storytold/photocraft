//! #30542: Alt + Reset restores both values the Color Decontaminate dialog opened with.

use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;

use crate::PhotocraftApp;

type App = Harness<'static, Box<PhotocraftApp>>;

fn open(h: &mut App) -> DialogId {
    let id = super::filter_dialog::open(h.state_mut(), "layer.matting.colorDecontaminate").unwrap();
    h.run_steps(4);
    id
}

fn values(h: &App, id: DialogId) -> [f64; 2] {
    let dialog = h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("the dialog stays open");
    ["amount", "radius"].map(|key| dialog.fields().number(key).unwrap())
}

fn edit(h: &mut App, id: DialogId, amount: i32, radius: i32) {
    let ctx = h.ctx.clone();
    for (key, value) in [("amount", amount), ("radius", radius)] {
        h.state_mut().framework.dialogs.set_json_field(&ctx, id, key, json!(value)).unwrap();
    }
    h.run_steps(3);
    assert_eq!(values(h, id), [f64::from(amount), f64::from(radius)]);
}

fn check_reset(h: &mut App, id: DialogId) {
    let opening = values(h, id);
    edit(h, id, 80, 12);
    assert_ne!(values(h, id), opening);
    h.get_by_label("Cancel").click_modifiers(egui::Modifiers::ALT);
    h.run_steps(4);
    assert_eq!(values(h, id), opening);
}

#[test]
fn reset_restores_the_opening_amount_and_radius_even_after_cancel() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 32, "height": 32, "background": "white"})).unwrap();
    app.run("layer.new.layerFromBackground", json!({})).unwrap();
    app.run("layer.layerMask.revealAll", json!({})).unwrap();
    app.run("channel.target.composite", json!({})).unwrap();
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(1000.0, 700.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h.run_steps(2);

    let id = open(&mut h);
    check_reset(&mut h, id);
    edit(&mut h, id, 37, 7);
    h.get_by_label("OK").click();
    h.run_steps(6);

    let id = open(&mut h);
    assert_eq!(values(&h, id), [37.0, 7.0]);
    check_reset(&mut h, id);
    edit(&mut h, id, 61, 3);
    h.get_by_label("Cancel").click();
    h.run_steps(4);

    let id = open(&mut h);
    assert_eq!(values(&h, id), [37.0, 7.0]);
    check_reset(&mut h, id);
}
