use super::*;
use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};

/// In the whole window, as the dock replays a panel body that is not asked to run: the wheel must still reach it.
#[test]
fn the_shortest_dock_scrolls_to_the_create_button() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width":64,"height":64})).unwrap();
    crate::panel_docking::show_panel(&mut app, "timeline", Some(true)).unwrap();
    let mut h = crate::shortcut_dispatch::tests::app_harness(app);
    h.run_steps(8);
    let create = "Create Video Timeline";
    let tab = |h: &Harness<'static, Box<PhotocraftApp>>| h.get_by_role_and_label(egui::accesskit::Role::Tab, "Timeline").rect();

    // Drag the divider above the Timeline to the foot of the window.
    let x = h.get_by_label(create).rect().center().x;
    let to = egui::pos2(x, h.ctx.content_rect().bottom() - 1.0);
    h.drag_at(egui::pos2(x, tab(&h).top() - 2.0));
    h.run_steps(2);
    h.hover_at(to);
    h.run_steps(2);
    h.drop_at(to);
    h.run_steps(8);
    assert!(h.get_by_label(create).rect().height() < 1.0, "the dock is too short to show the button");

    h.hover_at(egui::pos2(x, tab(&h).bottom() + 25.0));
    h.run_steps(2);
    h.event(egui::Event::MouseWheel {
        source: egui::MouseWheelSource::Unknown,
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0., -5000.),
        phase: egui::TouchPhase::Move,
        modifiers: egui::Modifiers::NONE,
    });
    h.run_steps(30);
    assert!(h.get_by_label(create).rect().height() > 1.0, "the button scrolled into view");
    h.get_by_label(create).click();
    h.run_steps(4);
    assert!(h.state().session.active().unwrap().doc.timeline.is_some());
}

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
    // The numbers of a timeline that does not exist are not read out.
    let readouts = ["Frame 1 / 150", "0.00s", "30 fps"];
    for readout in readouts {
        assert!(h.query_by_label(readout).is_none(), "{readout}");
    }
    let span = |h: &Harness<'static, Box<PhotocraftApp>>| h.get_by_label("Playhead").accesskit_node().max_numeric_value();
    let empty_span = span(&h);
    h.get_by_label("Create Video Timeline").click();
    h.run_steps(4);
    assert!(h.state().session.active().unwrap().doc.timeline.is_some());
    for readout in readouts {
        assert!(h.query_by_label(readout).is_some(), "{readout}");
    }
    assert!(empty_span < span(&h), "the empty scrubber spans no frames: {empty_span:?}");
    for (name, at) in labels.into_iter().zip(positions) {
        let node = h.get_by_label(name);
        assert!(!node.accesskit_node().is_disabled(), "{name}");
        assert!(node.rect().center().distance(at) < 1.0, "{name}");
    }
}
