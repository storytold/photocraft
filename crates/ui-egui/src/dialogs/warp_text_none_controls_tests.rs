//! #32425: with Style None, Warp Text's other rows are greyed and their number fields empty.

use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use super::open;
use crate::PhotocraftApp;

type Harness = egui_kittest::Harness<'static, Box<PhotocraftApp>>;

fn pick_style(h: &mut Harness, name: &str) {
    h.get_by_role_and_label(Role::ComboBox, "Style").click();
    h.run_steps(3);
    h.get_by_role_and_label(Role::ListBoxOption, name).click();
    h.run_steps(3);
}

/// Whether Orientation is greyed, then for each number row whether its field is greyed and the number it shows.
fn rows(h: &Harness) -> (bool, [(bool, Option<f64>); 3]) {
    let number = |name| {
        let field = h.get_by_role_and_label(Role::SpinButton, name);
        let node = field.accesskit_node();
        (node.is_disabled(), node.numeric_value())
    };
    let orientation = h.get_by_role_and_label(Role::ComboBox, "Orientation").accesskit_node().is_disabled();
    (orientation, [number("Bend"), number("Horizontal Distortion"), number("Vertical Distortion")])
}

/// An app with a text layer without a warp, whose dialogs the harness shows.
fn unwarped_text() -> Harness {
    let app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(900.0, 1000.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.state_mut().run("file.new", json!({"width": 400, "height": 200})).unwrap();
    h.state_mut().run("type.create", json!({"text": "Warp", "x": 20, "y": 120, "size": 60})).unwrap();
    h
}

#[test]
fn style_none_greys_and_empties_the_other_rows_until_a_style_is_picked() {
    let mut h = unwarped_text();
    open(h.state_mut(), "type.warpText").unwrap();
    h.run_steps(3);

    let greyed = (true, [(true, None); 3]);
    assert_eq!(rows(&h), greyed, "opened on text without a warp");
    pick_style(&mut h, "Arc");
    assert_eq!(rows(&h), (false, [(false, Some(50.0)), (false, Some(0.0)), (false, Some(0.0))]), "a style brings the rows back");
    pick_style(&mut h, "None");
    assert_eq!(rows(&h), greyed, "back to None");
}

/// Style is set before the step's other values, which None would refuse. A step without a style runs as Arc.
#[test]
fn a_recorded_steps_bend_shows_on_text_without_a_warp() {
    for style in [json!({"style": "arc"}), json!({"style": "warpArc"}), json!({})] {
        let mut h = unwarped_text();
        let mut step = json!({"bend": 30.0, "horizontalDistortion": 10.0, "verticalDistortion": -20.0});
        step.as_object_mut().unwrap().extend(style.as_object().unwrap().clone());
        crate::panels::actions::open_recorded_editor(h.state_mut(), "type.warpText", &step).unwrap();
        h.run_steps(3);
        assert_eq!(rows(&h), (false, [(false, Some(30.0)), (false, Some(10.0)), (false, Some(-20.0))]), "{style}");
    }
}
