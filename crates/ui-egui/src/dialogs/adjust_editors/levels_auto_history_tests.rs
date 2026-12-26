use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use photocraft_doc::Adjustment;
use serde_json::json;

use super::{app_harness, click, layer};
use crate::PhotocraftApp;

fn type_value(h: &mut Harness<'_, Box<PhotocraftApp>>, field: &str, value: &str) {
    h.get_by_role_and_label(Role::SpinButton, field).click();
    h.run_steps(1);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text(value.to_owned()));
    h.run_steps(1);
    h.key_press(egui::Key::Tab);
    h.run_steps(4);
}

#[test]
fn levels_auto_coalesces_with_the_edit_it_follows() {
    let mut h = app_harness("levels", "rgb", 8);
    let start_history = h.state().session.active().unwrap().history.past_len();
    let start = layer(&h).1;

    type_value(&mut h, "Output black", "20");
    let edited = layer(&h).1;
    assert_ne!(edited, start, "typing changed the Levels");
    assert_eq!(h.state().session.active().unwrap().history.past_len(), start_history + 1);

    let auto = h.query_all_by_label("Auto").last().map(|n| n.rect().center()).expect("an Auto button");
    click(&mut h, auto);
    h.run_steps(4);
    let automatic = layer(&h).1;
    assert_ne!(automatic, edited, "Auto changed the Levels");
    assert_eq!(h.state().session.active().unwrap().history.past_len(), start_history + 1, "Auto joined the pending edit's History step");

    type_value(&mut h, "Output black", "30");
    assert_ne!(layer(&h).1, automatic, "the next field edit changed the Levels");
    assert_eq!(h.state().session.active().unwrap().history.past_len(), start_history + 1);

    h.get_by_role_and_label(Role::Button, "Reset to defaults").scroll_to_me();
    h.run_steps(2);
    let reset = h.get_by_role_and_label(Role::Button, "Reset to defaults").rect();
    click(&mut h, reset.center());
    assert_eq!(h.state().session.active().unwrap().history.past_len(), start_history + 1);

    h.state_mut().run("edit.undo", json!({})).unwrap();
    h.run_steps(4);
    assert_eq!(layer(&h).1, start, "one Undo restored the state before both edits");
    assert!(matches!(layer(&h).1, Adjustment::Levels { .. }));
}
