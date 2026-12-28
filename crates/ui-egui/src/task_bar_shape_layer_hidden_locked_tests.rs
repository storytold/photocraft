//! The shape layer's contextual task bar on a hidden and on a locked layer (#29097), through the real canvas.

use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::LayerId;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::app::framework::BuildApp as _;
use crate::state::Tool;

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

/// A 400 x 300 document with a selected 120 x 80 rectangle shape layer at 100,100 and the Move tool.
fn harness() -> AppHarness {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.run("shape.create", json!({"kind": "rect", "rect": [100, 100, 120, 80], "fill": "#ff0000"})).unwrap();
    app.sync_views();
    app.ui.extras.rulers = false;
    app.ui.tool = Tool::Move;
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(1000.0, 700.0)).build_app(
        |ui, app: &mut PhotocraftApp| {
            egui::CentralPanel::default().show(ui, |ui| crate::canvas::testing::document_area(app, ui));
        },
        app,
    );
    h.run_steps(4);
    let v = &mut h.state_mut().ui.views[0];
    v.zoom = 1.0;
    v.center = [200.0, 150.0];
    v.clear_pending();
    h.run_steps(4);
    h
}

fn run(h: &mut AppHarness, command: &str, params: Value) {
    h.state_mut().run(command, params).unwrap();
    h.run_steps(4);
}

/// `ui.inspect`'s `taskBar`, through the control channel.
fn task_bar(h: &mut AppHarness) -> Value {
    let ctx = h.ctx.clone();
    let (request, _reply) = crate::control::ControlRequest::new("ui.inspect", json!({}));
    let crate::control::Reply::Done(reply) = crate::control::handle(h.state_mut(), &ctx, &request) else { panic!("ui.inspect replies at once") };
    reply["result"]["taskBar"].clone()
}

#[test]
fn a_hidden_shape_layer_keeps_the_whole_bar_in_place() {
    let mut h = harness();
    let shown = task_bar(&mut h);
    assert_eq!(shown["visible"], json!(true));
    run(&mut h, "layer.setProps", json!({"visible": false}));
    assert_eq!(task_bar(&mut h), shown, "hiding the layer neither hides nor moves the bar");
    for label in ["Stroke width", "Corner radius", "Duplicate layer"] {
        assert!(!h.get_by_label(label).accesskit_node().is_disabled(), "{label} stays live");
    }
}

#[test]
fn a_shape_layer_with_lock_all_or_lock_position_has_no_bar() {
    for lock in ["all", "position"] {
        let mut h = harness();
        run(&mut h, "layer.lockLayers", json!({lock: true}));
        assert_eq!(task_bar(&mut h)["visible"], json!(false), "Lock {lock}: no bar");
        assert!(h.query_by_label("Duplicate layer").is_none(), "Lock {lock}: nothing of it is drawn");
        run(&mut h, "layer.lockLayers", json!({lock: false}));
        assert_eq!(task_bar(&mut h)["visible"], json!(true), "unlocked: the bar is back");
    }
}

#[test]
fn a_lock_on_the_group_around_the_shape_takes_the_bar_away() {
    for lock in ["all", "position"] {
        let mut h = harness();
        let shape = h.state().session.active().unwrap().active_layer.unwrap();
        let group = LayerId(h.state_mut().run("layer.groupLayers", json!({})).unwrap()["layer"].as_u64().unwrap());
        run(&mut h, "layer.select", json!({"layer": shape.0}));
        assert_eq!(task_bar(&mut h)["visible"], json!(true), "a shape in an unlocked group has its bar");
        for on in [true, false] {
            h.state_mut()
                .session
                .edit("lock group", |doc, _| {
                    assert!(doc.layer_mut(group).unwrap().locks.set(lock, on));
                    Ok(())
                })
                .unwrap();
            h.run_steps(4);
            assert_eq!(task_bar(&mut h)["visible"], json!(!on), "Lock {lock} on the group: {on}");
        }
    }
}
