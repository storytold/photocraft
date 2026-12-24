//! #7520 / #18178: the options bar's Select and Mask… button stays enabled with or without a
//! selection (the Select menu still follows `select.refineEdge`).
use crate::PhotocraftApp;
use crate::state::Tool;
use egui::vec2;
use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};
use serde_json::json;

fn harness() -> Harness<'static, Box<PhotocraftApp>> {
    // The whole app: the button's label and enabled state come from the options bar.
    let mut h = Harness::builder().with_size(vec2(1440.0, 900.0)).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
        app.sync_views();
        app.ui.tool = Tool::RectMarquee;
        app
    });
    h.run_steps(8);
    h
}

fn button<'a>(h: &'a Harness<'static, Box<PhotocraftApp>>) -> egui_kittest::Node<'a> {
    h.get_by_role_and_label(egui::accesskit::Role::Button, "Select and Mask…")
}

#[test]
fn select_and_mask_stays_enabled_with_or_without_a_selection() {
    let mut h = harness();
    assert!(!button(&h).accesskit_node().is_disabled(), "the button is live with no selection");
    h.state_mut().run("select.all", json!({})).unwrap();
    h.run_steps(4);
    assert!(!button(&h).accesskit_node().is_disabled(), "the button is live with a selection");
}
