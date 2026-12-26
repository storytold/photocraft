//! A smart object's Quick Actions choice outlives its inspector (#31378).

use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;

#[test]
fn smart_objects_share_the_disclosure_but_pixels_keep_their_own() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 32, "height": 32})).unwrap();
    let pixel = app.run("layer.new.layer", json!({})).unwrap()["layer"].clone();
    let mut add_smart = || {
        app.run("layer.new.layer", json!({})).unwrap();
        app.run("edit.fill", json!({"contents": "color", "color": "#336699"})).unwrap();
        app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
        app.session.active().unwrap().active_layer.unwrap().0
    };
    let first = add_smart();
    let second = add_smart();
    let mut h = egui_kittest::Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(520.0, 520.0)).build_ui_state(
        |ui, app: &mut Box<PhotocraftApp>| {
            let state = app.session.active().unwrap();
            let layer = state.doc.layer(state.active_layer.unwrap()).unwrap();
            ui.push_id(layer.id.0, |ui| super::quick_actions_section(app, ui, &layer.content));
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    for (layer, open, toggle) in [(json!(second), true, true), (pixel, true, false), (json!(first), false, true), (json!(second), true, false)] {
        h.state_mut().run("layer.select", json!({"layer":layer})).unwrap();
        h.run_steps(4);
        let header = h.get_by_role_and_label(Role::Button, "Quick Actions");
        assert_eq!(header.accesskit_node().data().is_expanded(), Some(open));
        if toggle {
            header.click();
            h.run_steps(6);
        }
    }
}
