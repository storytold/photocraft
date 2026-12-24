//! Threshold's View previous and Reset buttons after a Properties Reset (#26662).

use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::LayerContent;
use serde_json::json;

use crate::PhotocraftApp;

fn assert_disabled(h: &Harness<'_, Box<PhotocraftApp>>, disabled: bool) {
    for label in ["View previous state", "Reset to defaults"] {
        assert_eq!(h.get_by_role_and_label(Role::Button, label).accesskit_node().is_disabled(), disabled, "{label}");
    }
}

fn properties(command: &str, opening: Option<i32>) -> Harness<'static, Box<PhotocraftApp>> {
    let mut session = photocraft_engine::Session::new();
    session.execute("file.new", json!({"width": 16, "height": 8})).unwrap();
    session.execute(command, json!({})).unwrap();
    let id = session.active().unwrap().active_layer.unwrap();
    if let Some(level) = opening {
        session.execute("layer.setAdjustment", json!({"layer": id.0, "level": level})).unwrap();
    }
    let app = PhotocraftApp::new(session, Default::default());
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(320.0, 900.0)).build_ui_state(
        |ui, app: &mut Box<PhotocraftApp>| {
            if ui.ctx().fonts(|fonts| fonts.families().contains(&egui::FontFamily::Name("medium".into()))) {
                app.frame += 1;
                crate::i18n::with_language(crate::i18n::Lang::EN, || crate::panels::properties::panel(app, ui));
            }
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    h
}

#[test]
fn threshold_reset_disables_both_buttons_until_the_next_level_edit() {
    for opening in [None, Some(90)] {
        let mut h = properties("layer.newAdjustmentLayer.threshold", opening);
        let id = h.state().session.active().unwrap().active_layer.unwrap();
        let original = h.state().adjust_previous.as_ref().unwrap().found.clone();
        assert_disabled(&h, true);

        h.state_mut().run("layer.setAdjustment", json!({"layer": id.0, "level": 170})).unwrap();
        h.run_steps(4);
        assert_disabled(&h, false);
        h.get_by_role_and_label(Role::Button, "Reset to defaults").click();
        h.run_steps(4);
        let layer = h.state().session.active().unwrap().doc.layer(id).unwrap();
        let LayerContent::Adjustment(adj) = &layer.content else { panic!("expected an adjustment layer") };
        assert_eq!(photocraft_engine::adjust_params::to_params(adj)["level"], 128.0);
        assert_disabled(&h, true);

        assert_eq!(h.state().adjust_previous.as_ref().unwrap().found, original, "held preview retains the opening settings");

        // Even a return to the nondefault level the panel first showed is a new edit.
        h.state_mut().run("layer.setAdjustment", json!({"layer": id.0, "level": 90})).unwrap();
        h.run_steps(4);
        assert_disabled(&h, false);
    }
}

#[test]
fn brightness_contrast_keeps_its_buttons_enabled_after_reset() {
    let mut h = properties("layer.newAdjustmentLayer.brightnessContrast", None);
    let id = h.state().session.active().unwrap().active_layer.unwrap();
    h.state_mut().run("layer.setAdjustment", json!({"layer": id.0, "brightness": 40})).unwrap();
    h.run_steps(4);
    assert_disabled(&h, false);
    h.get_by_role_and_label(Role::Button, "Reset to defaults").click();
    h.run_steps(4);
    assert_disabled(&h, false);
}
