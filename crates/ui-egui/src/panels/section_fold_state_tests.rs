use crate::PhotocraftApp;
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

#[test]
fn switching_inspectors_keeps_only_the_disclosures_shared() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 32, "height": 32})).unwrap();
    let first = app.run("layer.new.layer", json!({})).unwrap()["layer"].clone();
    let second = app.run("layer.new.layer", json!({})).unwrap()["layer"].clone();
    let mut h = egui_kittest::Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(520., 600.)).build_ui_state(
        |ui, state: &mut (Box<PhotocraftApp>, bool)| {
            let (app, visible) = state;
            if !*visible {
                return;
            }
            let id = app.session.active().unwrap().active_layer.unwrap();
            ui.push_id(id.0, |ui| {
                super::components_transform_section(app, ui, [0., 0., 20., 20.]);
                super::align_and_distribute(app, ui);
            });
        },
        (app, true),
    );
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    for (layer, open) in [(second.clone(), true), (first, false), (second, true)] {
        h.state_mut().0.run("layer.select", json!({"layer":layer})).unwrap();
        h.state_mut().1 = false;
        h.run_steps(3);
        h.state_mut().1 = true;
        h.run_steps(4);
        for label in ["Transform", "Align and Distribute"] {
            let button = h.get_by_role_and_label(Role::Button, label);
            assert_eq!(button.accesskit_node().data().is_expanded(), Some(open));
            button.click();
            h.run_steps(5);
        }
    }
}

#[test]
fn returning_to_a_cached_layer_picks_up_the_transform_disclosure() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 32, "height": 32})).unwrap();
    let first = app.run("layer.new.layer", json!({})).unwrap()["layer"].clone();
    let second = app.run("layer.new.layer", json!({})).unwrap()["layer"].clone();
    let mut h = egui_kittest::Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(520., 600.)).with_step_dt(1.0 / 60.0).build_ui_state(
        |ui, app: &mut Box<PhotocraftApp>| {
            let state = app.session.active().unwrap();
            let layer = state.doc.layer(state.active_layer.unwrap()).unwrap().clone();
            ui.push_id(layer.id.0, |ui| super::transform_section(app, ui, &layer, [0., 0., 20., 20.], false, false));
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    let outside = egui::pos2(500., 580.);
    h.hover_at(outside);
    h.run_steps(5);
    assert_eq!(h.get_by_role_and_label(Role::Button, "Transform").accesskit_node().data().is_expanded(), Some(true));
    h.state_mut().run("layer.select", json!({"layer": first})).unwrap();
    h.run_steps(3);
    h.get_by_role_and_label(Role::Button, "Transform").click();
    h.run_steps(4);
    h.hover_at(outside);
    h.run_steps(2);
    assert_eq!(h.get_by_role_and_label(Role::Button, "Transform").accesskit_node().data().is_expanded(), Some(false));
    h.state_mut().run("layer.select", json!({"layer": second})).unwrap();
    h.run_steps(2);
    assert_eq!(h.get_by_role_and_label(Role::Button, "Transform").accesskit_node().data().is_expanded(), Some(false));
}
