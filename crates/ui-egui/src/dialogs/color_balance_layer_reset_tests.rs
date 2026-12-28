//! #25609: Color Balance's Reset uses the current tone values, including on first selection.

use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use super::{app_harness, color_balance_of, history_len, layer, shown_tone};
use crate::PhotocraftApp;

fn assert_buttons_disabled(h: &Harness<'_, Box<PhotocraftApp>>, disabled: bool) {
    for label in ["View previous state", "Reset to defaults"] {
        assert_eq!(h.get_by_role_and_label(Role::Button, label).accesskit_node().is_disabled(), disabled, "{label}");
    }
}

#[test]
fn color_balance_reset_follows_current_tones_and_preserves_luminosity() {
    let mut h = app_harness("colorBalance", "rgb", 8);
    let (id, _) = layer(&h);
    let bg = h.state().session.active().unwrap().doc.layers[0].id;

    // Changing Preserve Luminosity alone leaves all nine fields zero and both buttons greyed.
    h.state_mut().run("layer.setAdjustment", json!({"layer": id.0, "preserveLuminosity": false})).unwrap();
    h.run_steps(4);
    assert_buttons_disabled(&h, true);

    // Each tone alone enables the buttons.
    for tone in ["shadows", "midtones", "highlights"] {
        let mut params = json!({"layer": id.0, "shadows": [0, 0, 0], "midtones": [0, 0, 0], "highlights": [0, 0, 0]});
        h.state_mut().run("layer.setAdjustment", params.clone()).unwrap();
        h.run_steps(2);
        assert_buttons_disabled(&h, true);
        params[tone] = json!([5, -12, 8]);
        h.state_mut().run("layer.setAdjustment", params).unwrap();
        h.run_steps(2);
        assert_buttons_disabled(&h, false);
    }

    // Reset has to clear all three tones, not only the shown one.
    h.state_mut().run("layer.setAdjustment", json!({"layer": id.0, "shadows": [5, -12, 8], "midtones": [5, -12, 8], "highlights": [5, -12, 8]})).unwrap();

    // Show the layer anew: its tones enable the buttons though nothing changed since the panel shows it.
    h.state_mut().session.select_layer(bg).unwrap();
    h.run_steps(4);
    h.state_mut().session.select_layer(id).unwrap();
    h.run_steps(4);
    let before = layer(&h).1;
    let history = history_len(&h);
    assert_buttons_disabled(&h, false);

    h.get_by_role_and_label(Role::RadioButton, "Highlights").click();
    h.run_steps(4);
    assert_eq!(shown_tone(&h), Some("Highlights"));
    h.get_by_role_and_label(Role::Button, "Reset to defaults").click();
    h.run_steps(4);
    assert_eq!(color_balance_of(&layer(&h).1), ([0.0; 3], [0.0; 3], [0.0; 3], false));
    assert_eq!(shown_tone(&h), Some("Midtones"));
    assert_buttons_disabled(&h, true);
    assert_eq!(history_len(&h), history + 1);
    assert_eq!(h.state().session.active().unwrap().history.undo_label(), Some("Modify Color Balance Layer"));

    assert!(h.state_mut().session.undo());
    h.run_steps(4);
    assert_eq!(layer(&h).1, before, "one Undo restores the previous adjustment");
    assert_buttons_disabled(&h, false);

    h.state_mut().run("layer.setAdjustment", json!({"layer": id.0, "preserveLuminosity": true})).unwrap();
    h.run_steps(4);
    h.get_by_role_and_label(Role::Button, "Reset to defaults").click();
    h.run_steps(4);
    assert_eq!(color_balance_of(&layer(&h).1), ([0.0; 3], [0.0; 3], [0.0; 3], true), "Reset keeps Preserve Luminosity on");
}
