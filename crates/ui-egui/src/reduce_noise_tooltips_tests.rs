use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Map, Value, json};

use crate::{PhotocraftApp, Services, filter_dialog};

const REDUCE_NOISE: &str = "filter.noise.reduceNoise";

#[test]
fn reduce_noise_hints_reach_both_controls() {
    for smart in [false, true] {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
        app.use_en_us_number_region_in_raw_ui();
        app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
        if smart {
            filter_dialog::open_smart_edit(&mut app, REDUCE_NOISE, &Map::new(), Value::Null).unwrap();
        } else {
            filter_dialog::open(&mut app, REDUCE_NOISE).unwrap();
        }
        let mut h = Harness::builder()
            .with_context(app.ctx().clone())
            .with_size(egui::vec2(1200.0, 900.0))
            .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
        PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
        h.run_steps(4);
        for (role, label, phrase) in [(Role::SpinButton, "Strength", "smooth grain"), (Role::CheckBox, "Remove JPEG Artifact", "block edges")] {
            // The label capitalization changes separately in #31746. Check the hint with either spelling.
            let node = if role == Role::CheckBox {
                h.query_by_role_and_label(role, label).unwrap_or_else(|| h.get_by_role_and_label(role, "Remove Jpeg Artifact"))
            } else {
                h.get_by_role_and_label(role, label)
            };
            let description = node.accesskit_node().description().unwrap_or_default();
            assert!(description.contains(phrase), "{label} exposes {description:?}");
        }
    }
}
