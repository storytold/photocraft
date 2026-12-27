//! #31351: on the Properties panel's frame page a W, H, X or Y change is one History step named "Edit Frame", and a
//! stroke change (the colour picker of the stroke well included) one step named "Set Frame Stroke", as in the
//! reference. A bare `layer.frame.set` keeps "Frame Properties", and moving an empty frame on the canvas keeps "Move".

use super::*;
use crate::i18n::Lang;
use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;

type PageHarness = Harness<'static, Box<PhotocraftApp>>;

/// The frame page of an empty 100 × 80 frame at 20,20 with a stroke, drawn with the app's dialogs.
fn page() -> (PageHarness, LayerId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 300, "height": 200, "background": "white"})).unwrap();
    let id = LayerId(app.run("layer.new.frame", json!({"x": 20, "y": 20, "width": 100, "height": 80})).unwrap()["layer"].as_u64().unwrap());
    app.run("layer.frame.set", json!({"layer": id.0, "stroke": {"color": [0.0, 0.0, 1.0, 1.0], "width": 6.0, "align": "inside"}})).unwrap();
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(400.0, 600.0)).build_ui_state(
        move |ui, app: &mut Box<PhotocraftApp>| {
            let _language = crate::i18n::language_scope(Lang::EN);
            let layer = app.session.active().and_then(|st| st.doc.layer(id)).cloned();
            if let Some(layer) = layer {
                properties(app, ui, &layer);
            }
            crate::dialogs::run(app, ui);
        },
        app,
    );
    h.run_steps(3);
    (h, id)
}

fn entries(app: &PhotocraftApp) -> Vec<String> {
    app.session.active().unwrap().history.entries().iter().map(|e| e.to_string()).collect()
}

/// Types `text` into the number field `name` and presses Enter.
fn type_into(h: &mut PageHarness, name: &str, text: &str) {
    h.get_by_role_and_label(Role::SpinButton, name).click();
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.get_by_role_and_label(Role::SpinButton, name).type_text(text);
    h.key_press(Key::Enter);
    h.run_steps(4);
}

#[test]
fn size_and_position_changes_are_edit_frame_steps() {
    let (mut h, id) = page();
    for (name, text) in [("Width", "150"), ("Height", "60"), ("X", "40"), ("Y", "10")] {
        let before = entries(h.state()).len();
        type_into(&mut h, name, text);
        let after = entries(h.state());
        assert_eq!(after.len(), before + 1, "{name}: one step");
        assert_eq!(after.last().map(String::as_str), Some("Edit Frame"), "{name}");
    }
    let t = h.state().session.active().unwrap().doc.layer(id).unwrap().frame.as_ref().unwrap().transform.m;
    assert_eq!(t.map(f64::round), [150., 0., 0., 60., 40., 10.], "the fields took the values");
}

#[test]
fn the_stroke_colour_from_the_well_is_a_set_frame_stroke_step() {
    let (mut h, _) = page();
    let before = entries(h.state()).len();
    h.get_by_role_and_label(Role::ColorWell, "Stroke Color").click();
    h.run_steps(3);
    let dialog = crate::color_picker_ui::top(h.state()).expect("the well opens the Color Picker");
    crate::color_picker_ui::testing::set_color(h.state_mut(), dialog, "#ff0000");
    let ctx = h.ctx.clone();
    crate::dialogs::confirm(h.state_mut(), &ctx, dialog).unwrap();
    h.run_steps(3);
    let after = entries(h.state());
    assert_eq!(after.len(), before + 1, "one step");
    assert_eq!(after.last().map(String::as_str), Some("Set Frame Stroke"));
}

#[test]
fn a_bare_set_and_an_edit_frame_with_a_stroke_keep_their_rules() {
    let (mut h, id) = page();
    let app = h.state_mut();
    app.run("layer.frame.set", json!({"layer": id.0, "transform": [100, 0, 0, 80, 30, 30]})).unwrap();
    assert_eq!(entries(app).last().map(String::as_str), Some("Frame Properties"), "no historyName: as before");
    let before = entries(app);
    let bad = json!({"layer": id.0, "transform": [100, 0, 0, 80, 40, 40], "stroke": null, "historyName": "Edit Frame"});
    assert!(app.run("layer.frame.set", bad).is_err(), "Edit Frame takes a transform alone");
    assert_eq!(entries(app), before, "a refused call adds nothing");
}
