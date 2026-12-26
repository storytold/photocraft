//! Properties opens Other with the current board background (#31360).
use crate::PhotocraftApp;
use egui_kittest::kittest::Queryable;
use serde_json::json;

#[test]
fn black_board_starts_the_picker_at_black() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width":400,"height":300})).unwrap();
    app.run("layer.new.artboard", json!({"rect":[0,0,180,160],"background":"black"})).unwrap();
    app.sync_views();
    let mut h = egui_kittest::Harness::builder()
        .with_size(egui::vec2(410.0, 580.0))
        .with_context_setup(|ctx| PhotocraftApp::setup_context(ctx, Default::default()))
        .build_ui_state(
            |ui, app: &mut Box<PhotocraftApp>| {
                let st = app.session.active().unwrap();
                let layer = st.doc.layer(st.active_layer.unwrap()).unwrap().clone();
                super::properties(app, ui, &layer);
            },
            app,
        );
    h.run_steps(4);
    h.get_by_role_and_label(egui::accesskit::Role::ComboBox, "Background").click();
    h.run_steps(4);
    h.get_by_label("Other…").click();
    h.run_steps(3);
    let picker = h.state().framework.dialogs.open_dialogs().last().unwrap().id;
    assert_eq!(crate::color_picker_ui::testing::current(h.state(), picker).unwrap().color.to_hex(), "#000000");
}
