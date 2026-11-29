use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use serde_json::json;

use crate::PhotocraftApp;

type ScaleHarness = Harness<'static, Box<PhotocraftApp>>;

fn open_scale() -> ScaleHarness {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
    app.run("image.analysis.setMeasurementScale", json!({"preset": "custom", "pixelLength": 4.0, "logicalLength": 2.0, "units": "inches"})).unwrap();
    let mut h = Harness::builder().with_size(egui::vec2(900.0, 700.0)).with_context(app.ctx().clone()).build_ui_state(
        |ui, app: &mut Box<PhotocraftApp>| {
            if ui.ctx().fonts(|fonts| fonts.families().contains(&egui::FontFamily::Name("medium".into()))) {
                crate::dialogs::run(app, ui);
            }
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    super::open(h.state_mut(), super::Kind::Scale).unwrap();
    h.run_steps(6);
    h
}

fn replace_units(h: &mut ScaleHarness, units: &str) {
    h.get_by_role_and_label(Role::TextInput, "Logical Units").click();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_steps(1);
    if units.is_empty() {
        h.key_press(egui::Key::Backspace);
    } else {
        h.event(egui::Event::Text(units.to_owned()));
    }
    h.run_steps(4);
}

fn readout(h: &ScaleHarness, text: &str) -> bool {
    h.query_all_by_role(Role::Label).any(|node| node.accesskit_node().value().as_deref() == Some(text))
}

#[test]
fn empty_units_disable_ok_and_preserve_the_edited_scale() {
    let mut h = open_scale();
    assert!(readout(&h, "4 pixels = 2.0000 inches"));
    replace_units(&mut h, "millimeters");
    assert!(readout(&h, "4 pixels = 2.0000 millimeters"));
    for blank in ["", "   "] {
        replace_units(&mut h, blank);
        assert!(h.get_by_role_and_label(Role::Button, "OK").accesskit_node().is_disabled(), "blank units must disable OK");
        assert!(readout(&h, "4 pixels = 2.0000 millimeters"));
        h.key_press(egui::Key::Enter);
        h.run_steps(4);
        assert!(h.get_by_role_and_label(Role::Button, "OK").accesskit_node().is_disabled());
    }
    replace_units(&mut h, "cm");
    assert!(!h.get_by_role_and_label(Role::Button, "OK").accesskit_node().is_disabled());
    h.get_by_role_and_label(Role::Button, "OK").click();
    h.run_steps(4);
    let scale = &h.state().session.active().unwrap().doc.measurement.scale;
    assert_eq!((scale.pixel_length, scale.logical_length, scale.units.as_str()), (4.0, 2.0, "cm"));
}
