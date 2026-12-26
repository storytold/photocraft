//! #32426: in Warp Text, picking None and then a style starts from the default values; one style to another keeps them.

use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use egui::accesskit::Role;
use egui_kittest::kittest::Queryable;
use serde_json::{Value, json};

use super::{command_params, open};
use crate::PhotocraftApp;

type Harness = egui_kittest::Harness<'static, Box<PhotocraftApp>>;

/// Picks `style` in the dialog's Style list and returns the values the dialog then holds.
fn pick(h: &mut Harness, id: DialogId, style: &str) -> Value {
    h.get_by_role_and_label(Role::ComboBox, "Style").click();
    h.run_steps(3);
    h.get_by_role_and_label(Role::ListBoxOption, style).click();
    h.run_steps(3);
    let fields = h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("the dialog is open").fields();
    let p = command_params("type.warpText", fields);
    json!([p["style"], p["bend"], p["horizontalDistortion"], p["verticalDistortion"], p["orientation"]])
}

#[test]
fn a_style_picked_after_none_starts_from_the_defaults() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 100, "height": 50})).unwrap();
    app.run("type.create", json!({"text": "W", "x": 20, "y": 40, "size": 20})).unwrap();
    app.run("type.warpText", json!({"style": "twist", "bend": -20, "horizontalDistortion": 30, "verticalDistortion": 10, "orientation": "vertical"})).unwrap();
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(900.0, 1600.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    let id = open(h.state_mut(), "type.warpText").unwrap();
    h.run_steps(3);
    assert_eq!(pick(&mut h, id, "Squeeze"), json!(["squeeze", -20.0, 30.0, 10.0, "vertical"]), "another style keeps the values");
    assert_eq!(pick(&mut h, id, "None"), json!(["none", 50.0, 0.0, 0.0, "horizontal"]));
    assert_eq!(pick(&mut h, id, "Arc"), json!(["arc", 50.0, 0.0, 0.0, "horizontal"]));
}
