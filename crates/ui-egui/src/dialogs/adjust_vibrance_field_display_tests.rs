use craft::behavior::dock::Action;
use egui::{accesskit::Role, vec2};
use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};
use serde_json::json;

use crate::PhotocraftApp;

const RANGE_HELP: &str = "Minimum: -100, Maximum: 100";

#[test]
fn vibrance_properties_show_signed_unitless_values_and_describe_both_controls() {
    for (values, displayed) in [([21, -13], ["+21", "-13"]), ([0, 7], ["0", "+7"])] {
        let mut harness = Harness::builder().with_size(vec2(1440.0, 900.0)).with_max_steps(64).build_eframe(move |cc| {
            PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
            let mut session = photocraft_engine::Session::new();
            session.execute("file.new", json!({"width": 96, "height": 64})).unwrap();
            session.execute("layer.newAdjustmentLayer.vibrance", json!({"vibrance": values[0], "saturation": values[1]})).unwrap();
            let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), session, crate::Services::default());
            app.use_en_us_number_region();
            crate::panel_docking::apply(&mut app, vec![Action::resize_group("properties".to_owned(), Some(560.0))]).unwrap();
            app
        });
        let ctx = harness.ctx.clone();
        let (request, _) = crate::control::ControlRequest::new("ui.set", json!({"dock": {"collapsed": ["color"]}}));
        crate::control::handle(harness.state_mut(), &ctx, &request);
        harness.run_steps(8);

        for ((label, expected), value) in ["Vibrance", "Saturation"].into_iter().zip(displayed).zip(values) {
            let field = harness.get_by_role_and_label(Role::SpinButton, label);
            assert_eq!(field.accesskit_node().value().as_deref(), Some(expected), "{label} text");
            assert_eq!(field.accesskit_node().numeric_value(), Some(f64::from(value)), "{label} numeric value");
            assert_eq!(field.accesskit_node().description().as_deref(), Some(RANGE_HELP), "{label} field help");
            let slider = harness.get_by_role_and_label(Role::Slider, label);
            assert_eq!(slider.accesskit_node().description().as_deref(), Some(RANGE_HELP), "{label} track help");
        }
    }
}
