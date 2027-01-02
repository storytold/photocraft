//! #25845: a Density typed into a Photo Filter layer's Properties past its 1..100 range shows the range alert, worded as
//! the reference application words it, and keeps the closest value; a value in range shows none.

use egui::accesskit::Role;
use egui::{Event, Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::Adjustment;

use super::{app_harness, layer};
use crate::PhotocraftApp;

const ALERT: &str = "An integer between 1 and 100 is required. Closest value inserted.";

fn type_density(h: &mut Harness<'_, Box<PhotocraftApp>>, text: &str) {
    h.query_all_by_role(Role::SpinButton)
        .find(|node| node.accesskit_node().label().is_some_and(|label| label.trim_end_matches(':') == "Density"))
        .expect("the Density field")
        .click();
    h.run_steps(1);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.event(Event::Text(text.to_owned()));
    h.run_steps(1);
    h.key_press(Key::Tab);
    h.run_steps(4);
}

/// The messages of the open alerts.
fn alerts(h: &Harness<'_, Box<PhotocraftApp>>) -> Vec<String> {
    h.state().framework.dialogs.open_dialogs().iter().filter_map(|d| d.fields.as_ref()?.get("message")?.as_str().map(str::to_owned)).collect()
}

fn density(h: &Harness<'_, Box<PhotocraftApp>>) -> f32 {
    match layer(h).1 {
        Adjustment::PhotoFilter { density, .. } => density,
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_layer_density_typed_past_its_range_alerts_and_keeps_the_closest_value() {
    let mut h = app_harness("photoFilter", "rgb", 8);
    type_density(&mut h, "100");
    let full = density(&h);
    type_density(&mut h, "40");
    assert!(density(&h) < full, "40 took");
    assert!(alerts(&h).is_empty(), "a value in range shows no alert: {:?}", alerts(&h));

    type_density(&mut h, "150");
    assert_eq!(density(&h), full, "150 keeps the closest value, 100");
    assert_eq!(alerts(&h), vec![ALERT.to_owned()], "the range alert, worded as the reference words it");
}
