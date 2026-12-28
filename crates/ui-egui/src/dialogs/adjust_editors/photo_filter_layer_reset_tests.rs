//! #25850: the Properties Reset of a Photo Filter layer sets Warming Filter (85) and density 25 but leaves Preserve
//! Luminosity as it is, in one "Modify Photo Filter Layer" history state.

use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use photocraft_doc::Adjustment;
use serde_json::json;

use crate::PhotocraftApp;
use crate::adjust_editors::ui_tests::{app_harness, click, layer};

fn history(h: &Harness<'_, Box<PhotocraftApp>>) -> Vec<String> {
    h.state().session.active().unwrap().history.entries()
}

#[test]
fn properties_reset_restores_warming_85_and_25_and_keeps_preserve_luminosity() {
    let mut h = app_harness("photoFilter", "rgb", 8);
    let (id, _) = layer(&h);
    // Both settings: a Reset that always turned it off would pass with the setting off alone.
    for preserve in [false, true] {
        h.state_mut().run("layer.setAdjustment", json!({"layer": id.0, "color": "#006dff", "density": 60, "preserveLuminosity": preserve})).unwrap();
        h.run_steps(4);
        assert!(matches!(layer(&h).1, Adjustment::PhotoFilter { preserve_luminosity, .. } if preserve_luminosity == preserve));
        let before = history(&h).len();

        let reset = h.get_by_label("Reset to defaults").rect().center();
        click(&mut h, reset);

        let (_, after) = layer(&h);
        let Adjustment::PhotoFilter { color, density, preserve_luminosity } = after else { panic!("not a Photo Filter: {after:?}") };
        let rgb = color.map(|c| (c * 255.0).round() as u8);
        assert_eq!(rgb, [0xec, 0x8a, 0x00], "Warming Filter (85) after Reset");
        assert!((density - 0.25).abs() < 1e-6, "density 25 after Reset: {density}");
        assert_eq!(preserve_luminosity, preserve, "Reset keeps Preserve Luminosity");
        let entries = history(&h);
        assert_eq!(entries.len(), before + 1, "Reset adds one history state: {entries:?}");
        assert_eq!(entries.last().map(String::as_str), Some("Modify Photo Filter Layer"));
    }
}
