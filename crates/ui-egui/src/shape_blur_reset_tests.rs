//! #31918: Alt + Reset in the Shape Blur dialog goes back to the radius and the shape the dialog opened with.

use craft::ui::dialog::DialogId;
use serde_json::json;

use crate::shape_blur_dialog_ok_tests::{App, COMMAND, app, click, edit, open, sent, set};

/// The radius and the shape in the open dialog; a library shape has none.
fn values(h: &App, id: DialogId) -> (Option<f64>, Option<String>) {
    let sent = sent(h, id);
    (sent.get("radius").and_then(|radius| radius.as_f64()), sent.get("shape").and_then(|shape| shape.as_str()).map(str::to_owned))
}

fn at(radius: f64, shape: &str) -> (Option<f64>, Option<String>) {
    (Some(radius), Some(shape.to_owned()))
}

#[test]
fn reset_goes_back_to_the_last_confirmed_values() {
    let mut h = app(false);
    let id = open(&mut h);
    set(&mut h, id, &json!({"radius": 40, "shape": "heart"}));
    click(&mut h, "Cancel", egui::Modifiers::ALT);
    assert_eq!(values(&h, id), (Some(10.0), None), "at the first use: a library shape (#31908)");
    set(&mut h, id, &json!({"radius": 12, "shape": "star"}));
    click(&mut h, "OK", egui::Modifiers::NONE);

    let id = open(&mut h);
    set(&mut h, id, &json!({"radius": 40, "shape": "heart"}));
    click(&mut h, "Cancel", egui::Modifiers::NONE);
    let id = open(&mut h);
    set(&mut h, id, &json!({"radius": 30, "shape": "ring"}));
    click(&mut h, "Cancel", egui::Modifiers::ALT);
    assert_eq!(values(&h, id), at(12.0, "star"), "not the cancelled values");
}

#[test]
fn reset_goes_back_to_the_values_of_a_recorded_step() {
    let mut h = app(false);
    let id = open(&mut h);
    set(&mut h, id, &json!({"radius": 12, "shape": "heart"}));
    click(&mut h, "OK", egui::Modifiers::NONE);

    let id = crate::panels::actions::open_recorded_editor(h.state_mut(), COMMAND, &json!({"radius": 30, "shape": "star"})).unwrap();
    h.run_steps(4);
    assert_eq!(values(&h, id), at(30.0, "star"), "the step's own values");
    set(&mut h, id, &json!({"radius": 40, "shape": "ring"}));
    click(&mut h, "Cancel", egui::Modifiers::ALT);
    assert_eq!(values(&h, id), at(30.0, "star"), "not the last confirmed values");
}

#[test]
fn reset_goes_back_to_the_values_of_the_smart_filter() {
    let library = json!({"radius": 8, "shapeId": "test-wedge", "shapeName": "Wedge"});
    for stored in [json!({"radius": 7, "shape": "cross"}), library] {
        let mut h = app(true);
        h.state_mut().run(COMMAND, stored.clone()).unwrap();
        let id = edit(&mut h);
        let opened = sent(&h, id);
        set(&mut h, id, &json!({"radius": 40, "shape": "heart"}));
        assert!(sent(&h, id) != opened);
        click(&mut h, "Cancel", egui::Modifiers::ALT);
        assert_eq!(sent(&h, id), opened, "{stored}");
    }
}
