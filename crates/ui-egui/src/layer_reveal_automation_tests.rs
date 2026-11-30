use egui_kittest::Harness;
use photocraft_doc::LayerContent;
use photocraft_engine::Session;
use serde_json::json;

use crate::control::{ControlRequest, Reply};
use crate::layers_panel_nodes::{layer_id, row_drawn};
use crate::{PhotocraftApp, state::Tool};

#[test]
fn automation_reveals_the_new_active_layer_in_a_closed_group() {
    let mut session = Session::new();
    session.execute("file.new", json!({"width": 64, "height": 48})).unwrap();
    session.execute("layer.new.layer", json!({"name": "Child"})).unwrap();
    session.execute("layer.groupLayers", json!({})).unwrap();
    let group = session.active().unwrap().active_layer.unwrap();
    session.execute("layer.setExpanded", json!({"layer": group.0, "expanded": false})).unwrap();
    // Put the group below the visible rows, so revealing it must also scroll the panel.
    for index in 0..40 {
        session.execute("layer.new.layer", json!({"name": format!("Top {index}")})).unwrap();
    }

    let mut harness = Harness::builder().with_size(egui::vec2(1440.0, 900.0)).with_step_dt(1.0 / 60.0).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), session, crate::Services::default());
        app.ui.tool = Tool::Move;
        app.ui.tool_options.move_expand_group_on_click = false;
        app
    });
    let ctx = harness.ctx.clone();
    let (req, _rx) = ControlRequest::new("ui.set", json!({"dock": {"collapsed": ["color", "properties", "history", "navigator"]}}));
    crate::control::handle(harness.state_mut(), &ctx, &req);
    harness.run_steps(8);

    let group_open = |app: &PhotocraftApp| {
        let doc = &app.session.active().unwrap().doc;
        matches!(&doc.layer(group).unwrap().content, LayerContent::Group(group) if group.expanded)
    };
    let select = |app: &mut PhotocraftApp, name: &str| {
        let (req, _rx) = ControlRequest::new("engine.execute", json!({"command": "layer.select", "params": {"name": name}}));
        assert!(matches!(crate::control::handle(app, &ctx, &req), Reply::Done(reply) if reply["ok"] == true));
    };

    assert!(!group_open(harness.state()));
    assert!(!row_drawn(&harness, "Child"));
    let child = layer_id(harness.state(), "Child");
    select(harness.state_mut(), "Child");
    assert_eq!(harness.state().session.active().unwrap().active_layer, Some(child));
    harness.run_steps(8);
    assert!(group_open(harness.state()), "automation opens the group even when canvas picks keep it closed");
    assert!(row_drawn(&harness, "Child"), "the selected row is scrolled into view");

    harness.state_mut().session.execute("layer.setExpanded", json!({"layer": group.0, "expanded": false})).unwrap();
    harness.run_steps(3);
    assert!(!row_drawn(&harness, "Child"));
    select(harness.state_mut(), "Child");
    harness.run_steps(8);
    assert!(!group_open(harness.state()), "selecting the already-active layer leaves its closed group alone");
    assert!(!row_drawn(&harness, "Child"));
}
