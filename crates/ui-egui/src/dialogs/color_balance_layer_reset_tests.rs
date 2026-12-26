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
    for (tone, key, preserve) in [("Shadows", "shadows", true), ("Midtones", "midtones", false), ("Highlights", "highlights", true)] {
        let mut h = app_harness("colorBalance", "rgb", 8);
        let (id, _) = layer(&h);
        let bg = h.state().session.active().unwrap().doc.layers[0].id;

        // Changing Preserve Luminosity alone leaves all nine fields zero and both buttons greyed.
        h.state_mut().run("layer.setAdjustment", json!({"layer": id.0, "preserveLuminosity": !preserve})).unwrap();
        h.run_steps(4);
        assert_buttons_disabled(&h, true);
        h.state_mut().run("layer.setAdjustment", json!({"layer": id.0, "preserveLuminosity": preserve})).unwrap();
        h.run_steps(4);
        assert_buttons_disabled(&h, true);

        // Select a layer with a single tone set before the panel shows it. Each tone can enable
        // the buttons independently of the visible tone or the Preserve Luminosity setting.
        h.state_mut().session.select_layer(bg).unwrap();
        h.run_steps(4);
        let mut params = json!({"layer": id.0});
        params[key] = json!([5, -12, 8]);
        h.state_mut().run("layer.setAdjustment", params).unwrap();
        h.state_mut().session.select_layer(id).unwrap();
        h.run_steps(4);
        let before = layer(&h).1;
        let history = history_len(&h);
        assert_buttons_disabled(&h, false);

        h.get_by_role_and_label(Role::RadioButton, tone).click();
        h.run_steps(4);
        assert_eq!(shown_tone(&h), Some(tone));
        h.get_by_role_and_label(Role::Button, "Reset to defaults").click();
        h.run_steps(4);
        assert_eq!(color_balance_of(&layer(&h).1), ([0.0; 3], [0.0; 3], [0.0; 3], preserve));
        assert_eq!(shown_tone(&h), Some("Midtones"));
        assert_buttons_disabled(&h, true);
        assert_eq!(history_len(&h), history + 1);
        assert_eq!(h.state().session.active().unwrap().history.undo_label(), Some("Modify Color Balance Layer"));

        assert!(h.state_mut().session.undo());
        h.run_steps(4);
        assert_eq!(layer(&h).1, before, "one Undo restores the previous adjustment");
        assert_buttons_disabled(&h, false);
    }
}
