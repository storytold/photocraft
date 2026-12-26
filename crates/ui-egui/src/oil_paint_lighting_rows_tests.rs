//! Oil Paint keeps the lighting parameters while their controls are disabled (#31308).

use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;

#[test]
fn toggling_lighting_disables_and_restores_angle_and_shine() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 48,"height": 48})).unwrap();
    crate::filter_dialog::open(&mut app, "filter.stylize.oilPaint").unwrap();
    let mut h = egui_kittest::Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(1300.0, 1000.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    for disabled in [true, false] {
        h.get_by_label("Lighting").click();
        h.run_steps(4);
        for (name, value) in [("Angle in degrees", -60.0), ("Shine", 1.0)] {
            let field = h.get_by_role_and_label(Role::SpinButton, name);
            assert_eq!(field.accesskit_node().is_disabled(), disabled, "{name}");
            assert_eq!(field.accesskit_node().numeric_value(), Some(value), "{name}");
        }
        for label in ["Angle", "Shine"] {
            assert_eq!(h.get_by_role_and_label(Role::Slider, label).accesskit_node().is_disabled(), disabled);
        }
    }
}
