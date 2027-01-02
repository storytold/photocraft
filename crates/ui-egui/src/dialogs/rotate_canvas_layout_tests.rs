//! #14462: Image › Image Rotation › Arbitrary opens the reference application's Rotate Canvas
//! dialog: titled "Rotate Canvas", one row with the Angle field (`°`, two decimals) behind a
//! scrubby label, then the Clockwise and Counter clockwise radios, OK and Cancel. No slider, no
//! Interpolation control, no Preview, and Alt does not turn Cancel into Reset. The command and its
//! params stay as they are.

use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::{DialogFields, FieldValue};
use egui::accesskit::Role;
use egui::{Event, Modifiers, PointerButton, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::{Value, json};

use super::rotate_canvas_ui::COMMAND;
use crate::PhotocraftApp;
use crate::new_layer_ui::testing::{fields, set, top};

type H = Harness<'static, Box<PhotocraftApp>>;

/// The app's dialogs over a 64x32 document, with the dialog opened through the menu and drawn a few frames.
fn dialog() -> (H, DialogId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 32, "background": "white"})).unwrap();
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(vec2(1600.0, 900.0))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h.run_steps(3);
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, COMMAND, json!({})).unwrap();
    let id = top(h.state());
    h.run_steps(4);
    (h, id)
}

fn angle(h: &H, id: DialogId) -> Option<f64> {
    fields(h.state(), id).number("angle")
}

fn direction(h: &H, id: DialogId) -> Option<String> {
    fields(h.state(), id).text("direction").map(str::to_owned)
}

fn set_angle(h: &mut H, id: DialogId, v: f64) {
    set(h.state_mut(), id, "angle", json!(v)).unwrap();
    h.run_steps(2);
}

/// Drags the Angle label `dx` points to the right (left when negative), in small moves.
fn scrub(h: &mut H, dx: f32) {
    let label = h.get_by_role_and_label(Role::Label, "Angle").rect();
    let from = label.center();
    h.event(Event::PointerMoved(from));
    h.run_steps(1);
    h.event(Event::PointerButton { pos: from, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run_steps(1);
    let steps = 10;
    for k in 1..=steps {
        h.event(Event::PointerMoved(from + vec2(dx * k as f32 / steps as f32, 0.0)));
        h.run_steps(1);
    }
    let to = from + vec2(dx, 0.0);
    h.event(Event::PointerButton { pos: to, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(2);
}

#[test]
fn the_radios_set_cw_and_ccw_and_ok_runs_them() {
    let (mut h, id) = dialog();
    assert_eq!(direction(&h, id).as_deref(), Some("cw"), "a fresh dialog is Clockwise");
    h.get_by_role_and_label(Role::RadioButton, "Counter clockwise").click();
    h.run_steps(2);
    assert_eq!(direction(&h, id).as_deref(), Some("ccw"));
    h.get_by_role_and_label(Role::RadioButton, "Clockwise").click();
    h.run_steps(2);
    assert_eq!(direction(&h, id).as_deref(), Some("cw"));
    h.get_by_role_and_label(Role::RadioButton, "Counter clockwise").click();
    h.run_steps(2);
    set_angle(&mut h, id, 90.0);
    let params = crate::filter_dialog::command_params(COMMAND, fields(h.state(), id));
    assert_eq!(params, json!({"angle": 90.0, "direction": "ccw"}), "OK sends the angle and the radio's direction");
    crate::dialogs::testing::confirm(h.state_mut(), id).unwrap();
    h.run_steps(3);
    let st = h.state().session.active().unwrap();
    assert_eq!((st.doc.size.width, st.doc.size.height), (32, 64), "90° Counter clockwise turns 64x32 upright");
}

/// Dragging the Angle label moves it 1° per point, independently of the arrow keys' hundredth-degree step.
#[test]
fn a_50_point_scrub_of_the_angle_label_turns_30_into_80() {
    let (mut h, id) = dialog();
    set_angle(&mut h, id, 30.0);
    scrub(&mut h, 50.0);
    assert_eq!(angle(&h, id), Some(80.0));
    scrub(&mut h, -20.0);
    assert_eq!(angle(&h, id), Some(60.0), "dragging left lowers it");
}

#[test]
fn a_set_angle_keeps_the_hundredths_and_stops_at_359_99() {
    let (mut h, id) = dialog();
    set_angle(&mut h, id, 33.69);
    assert_eq!(crate::filter_dialog::command_params(COMMAND, fields(h.state(), id))["angle"], json!(33.69));
    // An agent's value reaches the row's key unchecked; OK sends it in the field's range at two decimals.
    for (set_to, sent) in [(400.0, 359.99), (-400.0, -359.99), (12.3456, 12.35)] {
        set_angle(&mut h, id, set_to);
        assert_eq!(crate::filter_dialog::command_params(COMMAND, fields(h.state(), id))["angle"], json!(sent), "{set_to}");
    }
}

/// The dialog has no Interpolation row, but values that carry one (a recorded step shown again) still send it.
#[test]
fn a_recorded_interpolation_still_runs() {
    let mut f = DialogFields::new();
    f.set("angle", FieldValue::Number(12.5));
    f.set("direction", FieldValue::Text("ccw".into()));
    f.set("interpolation", FieldValue::Json(json!("nearest")));
    let params = crate::filter_dialog::command_params(COMMAND, &f);
    assert_eq!(params, json!({"angle": 12.5, "direction": "ccw", "interpolation": "nearest"}));
    assert_eq!(params.get("__preview"), None::<&Value>);
}
