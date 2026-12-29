use egui::accesskit::Role;
use egui::{Event, Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use photocraft_doc::Adjustment;

use super::{app_harness, history_len, layer, open_picker, photo_filter_color, show_in_picker};
use crate::PhotocraftApp;

fn type_density(h: &mut Harness<'_, Box<PhotocraftApp>>, value: &str) {
    h.get_by_role_and_label(Role::SpinButton, "Density:").click();
    h.run_steps(1);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.event(Event::Text(value.to_owned()));
    h.run_steps(1);
    h.key_press(Key::Tab);
    h.run_steps(4);
}

/// #25854: a Density edit, a Filter preset pick, a Color Picker OK and another Density edit on one Photo Filter layer are one History step,
/// and one Undo restores the layer from before the first of them.
#[test]
fn photo_filter_density_preset_pick_and_colour_ok_are_one_history_step() {
    let mut h = app_harness("photoFilter", "rgb", 8);
    let original: Adjustment = layer(&h).1;
    let history = history_len(&h);

    type_density(&mut h, "60");
    let typed = layer(&h).1;
    assert_ne!(typed, original, "typing changed the density");
    assert_eq!(history_len(&h), history + 1, "typing is a History step");

    h.get_by_role_and_label(Role::ComboBox, "Filter:").click();
    h.run_steps(3);
    h.get_by_role_and_label(Role::ListBoxOption, "Cooling Filter (80)").click();
    h.run_steps(4);
    assert_ne!(layer(&h).1, typed, "the pick changed the filter");
    assert_eq!(history_len(&h), history + 1, "the pick joins the Density step");

    h.get_by_role_and_label(Role::RadioButton, "Color:").click();
    h.run_steps(3);
    let picker = open_picker(&mut h, "Photo Filter Color");
    show_in_picker(&mut h, picker, "#00ff00");
    let ctx = h.ctx.clone();
    crate::dialogs::confirm(h.state_mut(), &ctx, picker).expect("OK is enabled");
    h.run_steps(4);
    assert_eq!(photo_filter_color(&layer(&h).1), [0.0, 1.0, 0.0]);
    assert_eq!(history_len(&h), history + 1, "the colour joins it too");

    let coloured = layer(&h).1;
    type_density(&mut h, "55");
    assert_ne!(layer(&h).1, coloured, "typing changed the density");
    assert_eq!(history_len(&h), history + 1, "and so does the next Density edit");

    h.state_mut().run("edit.undo", serde_json::json!({})).unwrap();
    h.run_steps(4);
    assert_eq!(layer(&h).1, original, "one Undo restored the layer from before them all");
}
