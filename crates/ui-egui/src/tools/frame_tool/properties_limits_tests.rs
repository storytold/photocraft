//! #31345: on the Properties panel's frame page W and H take 1 to 299999 px, X and Y -299999 to 299999 px. A typed value
//! outside lands on the nearest one with the range alert; text that is no number keeps the old value with the invalid
//! entry alert and adds no History step.

use super::*;
use crate::i18n::Lang;
use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;

type PageHarness = Harness<'static, Box<PhotocraftApp>>;

/// The frame page of an empty 100 × 80 frame at 20,30.
fn page() -> (PageHarness, LayerId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 300, "height": 200, "background": "white"})).unwrap();
    let id = LayerId(app.run("layer.new.frame", json!({"x": 20, "y": 30, "width": 100, "height": 80})).unwrap()["layer"].as_u64().unwrap());
    app.sync_views();
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(400.0, 600.0)).build_ui_state(
        move |ui, app: &mut Box<PhotocraftApp>| {
            let _language = crate::i18n::language_scope(Lang::EN);
            let layer = app.session.active().and_then(|st| st.doc.layer(id)).cloned();
            if let Some(layer) = layer {
                properties(app, ui, &layer);
            }
        },
        app,
    );
    h.run_steps(3);
    (h, id)
}

/// Types `text` into the number field `name` and presses Enter.
fn type_into(h: &mut PageHarness, name: &str, text: &str) {
    h.get_by_role_and_label(Role::SpinButton, name).click();
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.get_by_role_and_label(Role::SpinButton, name).type_text(text);
    h.run_steps(1);
    h.key_press(Key::Enter);
    h.run_steps(4);
}

/// Width, height, x and y of the frame.
fn geometry(h: &PageHarness, id: LayerId) -> [f64; 4] {
    let [w, _, _, height, x, y] = h.state().session.active().unwrap().doc.layer(id).unwrap().frame.as_ref().unwrap().transform.m;
    [w, height, x, y].map(f64::round)
}

/// The text of every open alert, without thousands marks.
fn alerts(h: &PageHarness) -> Vec<String> {
    let open = h.state().framework.dialogs.open_dialogs();
    open.iter().filter_map(|d| Some(d.fields.as_ref()?.get("message")?.as_str()?.replace(',', ""))).collect()
}

fn steps(h: &PageHarness) -> usize {
    h.state().session.active().unwrap().history.past_len()
}

const FIELDS: [&str; 4] = ["Width", "Height", "X", "Y"];
const START: [f64; 4] = [100.0, 80.0, 20.0, 30.0];

#[test]
fn a_value_outside_the_range_lands_on_the_nearest_with_the_range_alert() {
    for (i, text, want) in [
        (0, "0", 1.0),
        (0, "400000", 299_999.0),
        (0, "300000", 299_999.0),
        (1, "0", 1.0),
        (1, "400000", 299_999.0),
        (2, "-400000", -299_999.0),
        (2, "400000", 299_999.0),
        (3, "-400000", -299_999.0),
        (3, "400000", 299_999.0),
    ] {
        let (mut h, id) = page();
        let before = steps(&h);
        type_into(&mut h, FIELDS[i], text);
        let mut geometry_wanted = START;
        geometry_wanted[i] = want;
        assert_eq!(geometry(&h, id), geometry_wanted, "{} {text}", FIELDS[i]);
        assert_eq!(steps(&h), before + 1, "{} {text}: one History step", FIELDS[i]);
        let alerts = alerts(&h);
        assert_eq!(alerts.len(), 1, "{} {text}: one alert: {alerts:?}", FIELDS[i]);
        let low = if i < 2 { " 1 " } else { "-299999 " };
        assert!(alerts[0].contains(low) && alerts[0].contains(" 299999"), "{} {text} states the range: {alerts:?}", FIELDS[i]);
    }
}

#[test]
fn text_that_is_no_number_keeps_the_value_with_the_invalid_entry_alert() {
    for name in FIELDS {
        let (mut h, id) = page();
        let before = steps(&h);
        type_into(&mut h, name, "abc");
        assert_eq!(geometry(&h, id), START, "{name}");
        assert_eq!(steps(&h), before, "{name}: no History step");
        let alerts = alerts(&h);
        assert_eq!(alerts.len(), 1, "{name}: one alert: {alerts:?}");
        assert!(alerts[0].starts_with("Invalid numeric entry") && alerts[0].contains(" 299999"), "{name}: {alerts:?}");
    }
}

#[test]
fn a_value_in_the_range_is_taken_without_an_alert() {
    for (i, text, want) in [(0, "1", 1.0), (0, "299999", 299_999.0), (1, "150", 150.0), (2, "-250", -250.0), (3, "-299999", -299_999.0)] {
        let (mut h, id) = page();
        type_into(&mut h, FIELDS[i], text);
        let mut geometry_wanted = START;
        geometry_wanted[i] = want;
        assert_eq!(geometry(&h, id), geometry_wanted, "{} {text}", FIELDS[i]);
        assert_eq!(alerts(&h), [""; 0], "{} {text}: no alert", FIELDS[i]);
    }
}
