use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Map, Value, json};

use crate::{PhotocraftApp, Services, filter_dialog};

const REDUCE_NOISE: &str = "filter.noise.reduceNoise";

#[test]
fn reduce_noise_words_and_units_match_in_both_dialogs() {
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
        h.get_by_role_and_label(Role::CheckBox, "Remove JPEG Artifact");
        for label in ["Preserve Details", "Reduce Color Noise", "Sharpen Details", "Strength"] {
            let field = h.get_by_role_and_label(Role::SpinButton, label);
            assert_eq!(field.accesskit_node().value().unwrap_or_default().contains('%'), label != "Strength", "{label}");
        }
    }
}
