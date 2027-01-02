//! #16745: the Color Picker's Add to Swatches asks for the swatch's name first, in the "Color Swatch Name" dialog: the
//! new colour's chip and `Name:`, pre-filled with the first free "Swatch N" and selected so typing replaces it. OK adds
//! the swatch under that name and returns to the picker, which stays open; Cancel adds nothing. Over the control
//! channel the dialog is listed by `ui.inspect` and confirmed with a `name` field.

use craft::color_ui::ui::ColorPickerDialog;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::{Value, json};

use super::*;
use crate::control::{ControlRequest, Reply, handle};

/// A harness running the app's dialog pass, so clicks and keys reach the hosted dialogs.
fn harness() -> Harness<'static, Box<PhotocraftApp>> {
    let app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(vec2(900.0, 640.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::studio());
    h.run_steps(2);
    h
}

/// Opens the foreground picker on #336699 and clicks its Add to Swatches; returns the picker's id.
fn add_to_swatches(h: &mut Harness<'static, Box<PhotocraftApp>>) -> DialogId {
    let picker = open(h.state_mut(), "foreground");
    testing::set_color(h.state_mut(), picker, "#336699");
    h.run_steps(4);
    h.get_by_label("Add to Swatches").click();
    h.run_steps(4);
    picker
}

/// Every swatch as (name, hex).
fn swatches(app: &mut PhotocraftApp) -> Vec<(String, String)> {
    let listed = app.session.execute("swatches.list", json!({})).unwrap();
    let groups = listed["groups"].as_array().cloned().unwrap_or_default();
    groups
        .iter()
        .flat_map(|g| g["swatches"].as_array().cloned().unwrap_or_default())
        .map(|s| (s["name"].as_str().unwrap_or_default().to_owned(), s["hex"].as_str().unwrap_or_default().to_owned()))
        .collect()
}

/// The top hosted dialog as `ui.inspect` lists it.
fn top(app: &mut PhotocraftApp) -> Value {
    let ctx = app.ctx().clone();
    let (req, _rx) = ControlRequest::new("ui.inspect", json!({}));
    let Reply::Done(reply) = handle(app, &ctx, &req) else { panic!("ui.inspect replies at once") };
    reply["result"]["dialogs"].as_array().and_then(|d| d.last().cloned()).unwrap_or(Value::Null)
}

fn call(app: &mut PhotocraftApp, method: &str, params: Value) -> Value {
    let ctx = app.ctx().clone();
    let (req, _rx) = ControlRequest::new(method, params);
    let Reply::Done(reply) = handle(app, &ctx, &req) else { panic!("{method} replies at once") };
    reply
}

fn picker_open(h: &Harness<'static, Box<PhotocraftApp>>, picker: DialogId) -> bool {
    h.state().framework.dialogs.get_by_id::<ColorPickerDialog>(picker).is_some()
}

#[test]
fn add_to_swatches_asks_for_the_name_with_the_first_free_number_and_returns_to_the_picker() {
    let mut h = harness();
    for name in ["Swatch 1", "Swatch 3"] {
        h.state_mut().run("swatches.add", json!({"color": "#000000", "name": name})).unwrap();
    }
    let before = swatches(h.state_mut());
    let picker = add_to_swatches(&mut h);
    let dialog = top(h.state_mut());
    assert_eq!(dialog["key"], "colorPicker.swatchName", "{dialog}");
    assert!(h.query_all_by_label("Color Swatch Name").next().is_some(), "the dialog's title");
    assert_eq!(dialog["fields"]["name"], "Swatch 2", "pre-filled with the first free number: {dialog}");
    assert!(h.get_all_by_role_and_label(egui::accesskit::Role::ColorWell, "Swatch color").next().is_some(), "the chip shows the colour");
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert_eq!(top(h.state_mut())["id"], json!(picker.value().to_string()), "Escape returns to the picker");
    assert_eq!(swatches(h.state_mut()), before, "and adds nothing");

    // Enter on the untouched default name answers the top dialog's OK, not the picker's, and adds the swatch under it.
    h.get_by_label("Add to Swatches").click();
    h.run_steps(4);
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
    let defaulted = swatches(h.state_mut());
    assert_eq!(defaulted.len(), before.len() + 1);
    assert!(defaulted.contains(&("Swatch 2".to_owned(), "#336699".to_owned())), "{defaulted:?}");
    assert!(picker_open(&h, picker), "OK on the default name returns to the picker, which stays open");

    // Typing replaces the selected default name.
    h.get_by_label("Add to Swatches").click();
    h.run_steps(4);
    h.event(egui::Event::Text("Sea".into()));
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
    let after = swatches(h.state_mut());
    assert_eq!(after.len(), defaulted.len() + 1);
    assert!(after.contains(&("Sea".to_owned(), "#336699".to_owned())), "{after:?}");
    assert!(picker_open(&h, picker), "OK returns to the picker, which stays open");

    // Over the control channel: a blank name, which `swatches.add` refuses, keeps the dialog open and adds nothing.
    h.get_by_label("Add to Swatches").click();
    h.run_steps(4);
    let dialog = top(h.state_mut())["id"].clone();
    for (name, count) in [("  ", after.len()), ("Deep Sea", after.len() + 1)] {
        assert_eq!(call(h.state_mut(), "ui.dialog.set", json!({"dialog": dialog, "field": "name", "value": name}))["ok"], true);
        let confirmed = call(h.state_mut(), "ui.dialog.confirm", json!({"dialog": dialog}));
        if !name.trim().is_empty() {
            assert_eq!(confirmed["ok"], true, "{name:?}: {confirmed}");
        }
        h.run_steps(2);
        assert_eq!(swatches(h.state_mut()).len(), count, "{name:?}");
        assert_eq!(top(h.state_mut())["id"] == dialog, name.trim().is_empty(), "only the blank name keeps the dialog open");
    }
    assert!(picker_open(&h, picker), "confirming the name returns to the picker, which stays open");
    assert!(swatches(h.state_mut()).contains(&("Deep Sea".to_owned(), "#336699".to_owned())));
}
