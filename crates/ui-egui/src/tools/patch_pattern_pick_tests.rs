//! A Patch tool choice changes the source, not the active Pattern Fill layer (#31079).

use egui_kittest::kittest::Queryable;
use serde_json::json;

use crate::PhotocraftApp;

#[test]
fn picking_a_patch_pattern_leaves_the_active_fill_layer_alone() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 40, "height": 40})).unwrap();
    app.run("pattern.presets.select", json!({"pattern":"Bricks"})).unwrap();
    app.run("pattern.presets.apply", json!({})).unwrap();
    app.run("select.rect", json!({"x": 4, "y": 4, "width": 12, "height": 12})).unwrap();
    let fill_id = |app: &PhotocraftApp| {
        let state = app.session.active().unwrap();
        let layer = state.doc.layer(state.active_layer.unwrap()).unwrap();
        let photocraft_doc::LayerContent::Fill(photocraft_doc::Fill::Pattern { id, .. }) = &layer.content else { panic!("expected a pattern fill") };
        id.clone()
    };
    let original = fill_id(&app);
    let before = app.session.active().unwrap().history.current_id();
    app.ui.tool = crate::state::Tool::Patch;
    crate::theme::install_fonts(app.ctx());
    crate::theme::apply(app.ctx(), &crate::theme::AppTheme::pro());
    let mut h = egui_kittest::Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(2400.0, 600.0))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::panels::options_bar(app, ui), app);
    h.run_steps(4);
    h.get_by_label("Patterns").click();
    h.run_steps(4);
    h.get_by_label_contains("Dots").click();
    h.run_steps(4);
    assert_eq!(fill_id(h.state()), original);
    let session = &h.state().session;
    assert_eq!(photocraft_engine::presets::patterns::current(session).unwrap().display_name(), "Dots");
    assert_eq!(session.active().unwrap().history.current_id(), before);
}
