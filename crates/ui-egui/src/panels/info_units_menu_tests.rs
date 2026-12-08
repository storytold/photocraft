//! #17874: choosing a unit from the Info coordinate block changes the ruler preference.

use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_engine::prefs::Unit;
use serde_json::json;

use super::{info_panel, readings};
use crate::PhotocraftApp;

#[test]
fn choosing_an_info_ruler_unit_updates_the_preference_and_coordinates_without_history() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 400, "height": 300, "resolution": 72})).unwrap();
    app.run("prefs.set", json!({"path": "unitsAndRulers.rulers", "value": "pixels"})).unwrap();
    app.hover_doc = Some([72.5, 144.5]);
    let undo_steps = app.session.active().unwrap().history.past_len();
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(420.0, 500.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| info_panel(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.step();

    assert_eq!(h.query_all_by_role(egui::accesskit::Role::ComboBox).count(), 1, "only the coordinates have a menu");
    h.get_by_label("Ruler Units").click();
    h.step();
    let names: Vec<_> = h.query_all_by_role(egui::accesskit::Role::MenuItemRadio).filter_map(|row| row.accesskit_node().label()).collect();
    assert_eq!(names, ["Pixels", "Inches", "Centimetres", "Millimetres", "Points", "Picas", "Percent"]);
    h.get_by_label("Inches").click();
    h.step();

    let app = h.state_mut();
    assert_eq!(app.session.prefs().units_and_rulers.rulers, Unit::Inches);
    assert_eq!(app.session.active().unwrap().history.past_len(), undo_steps);
    let coordinates = readings(app, &[]).position.unwrap();
    assert_eq!(coordinates.map(|label| label.as_str().to_owned()), ["1.000", "2.000"]);
}
