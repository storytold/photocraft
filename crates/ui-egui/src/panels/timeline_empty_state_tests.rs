use super::*;
use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};
#[test]
fn transport_stays_put_when_creating_a_timeline() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width":64,"height":64})).unwrap();
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(1000., 500.)).build_ui_state(|ui, app| body(app, ui), app);
    h.run_steps(4);
    let words = TransportWords::default();
    let labels = [words.play_stop.as_str(), "Stop", words.step_back.as_str(), words.step_forward.as_str(), "Delete Timeline", "Playhead"];
    let positions = labels.map(|name| {
        let node = h.get_by_label(name);
        assert!(node.accesskit_node().is_disabled(), "{name}");
        node.rect().center()
    });
    h.get_by_label("Create Video Timeline").click();
    h.run_steps(4);
    assert!(h.state().session.active().unwrap().doc.timeline.is_some());
    for (name, at) in labels.into_iter().zip(positions) {
        let node = h.get_by_label(name);
        assert!(!node.accesskit_node().is_disabled(), "{name}");
        assert!(node.rect().center().distance(at) < 1.0, "{name}");
    }
}
