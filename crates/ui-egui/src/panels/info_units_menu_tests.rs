//! #17874: choosing a unit from the Info coordinate block changes the ruler preference.

use egui::accesskit::{Role, Toggled};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_engine::prefs::Unit;
use serde_json::json;

use super::{FirstColorReadout, first_color_readout, info_panel, readings};
use crate::PhotocraftApp;

#[test]
fn choosing_an_info_ruler_unit_updates_coordinates_and_canvas_rulers_without_history() -> Result<(), String> {
    let app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(420.0, 500.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| info_panel(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.step();
    assert!(h.query_by_label("Ruler Units").is_none(), "there is no picker without a document");

    let app = h.state_mut();
    app.run("file.new", json!({"width": 400, "height": 300, "resolution": 72}))?;
    app.run("prefs.set", json!({"path": "unitsAndRulers.rulers", "value": "pixels"}))?;
    app.hover_doc = Some([72.5, 144.5]);
    let undo_steps = app.session.active().ok_or("missing test document")?.history.past_len();
    h.step();

    assert_eq!(h.query_all_by_role(Role::ComboBox).count(), 1, "only the coordinates have a menu");
    h.get_by_label("Ruler Units").click();
    h.step();
    let rows: Vec<_> = h
        .query_all_by_role(Role::MenuItemRadio)
        .filter_map(|row| {
            let node = row.accesskit_node();
            Some((node.label()?, node.toggled() == Some(Toggled::True)))
        })
        .collect();
    assert_eq!(
        rows,
        [("Pixels", true), ("Inches", false), ("Centimetres", false), ("Millimetres", false), ("Points", false), ("Picas", false), ("Percent", false),]
            .map(|(label, checked)| (label.to_owned(), checked)),
    );
    h.get_by_label("Inches").click();
    h.step();

    let app = h.state_mut();
    assert_eq!(app.session.prefs().units_and_rulers.rulers, Unit::Inches);
    assert_eq!(app.session.active().ok_or("missing test document")?.history.past_len(), undo_steps);
    let coordinates = readings(app, &[]).position.ok_or("missing Info coordinates")?;
    assert_eq!(coordinates.map(|label| label.as_str().to_owned()), ["1.000", "2.000"]);
    let (horizontal, vertical) = crate::canvas::rulers::texts(app, 0).ok_or("missing canvas rulers")?;
    for ruler in [horizontal, vertical] {
        assert_eq!(ruler.kind, crate::prefs::unit_kind(Unit::Inches));
        assert!((ruler.units.per_doc - 1.0 / 72.0).abs() < 1e-12);
    }
    let color = readings(app, &[]).color;
    assert_eq!(first_color_readout(app, color), Some(FirstColorReadout::Rgb([255, 255, 255])), "the regular Info color remains RGB");

    let app = h.state_mut();
    app.run("select.editInQuickMaskMode", json!({"on": true}))?;
    app.hover_doc = Some([72.5, 144.5]);
    h.step();
    assert_eq!(h.query_all_by_role(Role::ComboBox).count(), 1, "Quick Mask keeps the coordinates menu available");
    let app = h.state_mut();
    let color = readings(app, &[]).color;
    assert_eq!(first_color_readout(app, color), Some(FirstColorReadout::K(255)), "Quick Mask keeps its K readout");
    let quick_mask_history = app.session.active().ok_or("missing Quick Mask document")?.history.past_len();

    h.get_by_label("Ruler Units").click();
    h.step();
    let menu_labels: Vec<_> = h.query_all_by_role(Role::MenuItemRadio).filter_map(|row| row.accesskit_node().label()).collect();
    assert_eq!(menu_labels, ["Pixels", "Inches", "Centimetres", "Millimetres", "Points", "Picas", "Percent"]);
    h.get_by_label("Millimetres").click();
    h.step();

    let app = h.state_mut();
    assert_eq!(app.session.prefs().units_and_rulers.rulers, Unit::Millimeters);
    assert_eq!(app.session.active().ok_or("missing Quick Mask document")?.history.past_len(), quick_mask_history);
    assert_eq!(
        readings(app, &[]).position.map(|position| position.map(|label| label.as_str().to_owned())),
        Some(["25.4".to_owned(), "50.8".to_owned()]),
        "Quick Mask coordinates follow the selected ruler unit",
    );
    let (horizontal, vertical) = crate::canvas::rulers::texts(app, 0).ok_or("missing canvas rulers")?;
    for ruler in [horizontal, vertical] {
        assert_eq!(ruler.kind, crate::prefs::unit_kind(Unit::Millimeters));
        assert!((ruler.units.per_doc - 25.4 / 72.0).abs() < 1e-12);
    }
    let color = readings(app, &[]).color;
    assert_eq!(first_color_readout(app, color), Some(FirstColorReadout::K(255)), "the unit change leaves Quick Mask color intact");
    Ok(())
}
