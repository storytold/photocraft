//! #32267: Filter > Stylize > Trace Contour shows Edge as two radio buttons, Lower above Upper.

use craft::ui::dialog::DialogId;
use egui::accesskit::{Role, Toggled};
use egui::{Key, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::new_layer_ui::testing::{fields, set, top};

type H = Harness<'static, Box<PhotocraftApp>>;

const COMMAND: &str = "filter.stylize.traceContour";
const EDGES: [&str; 2] = ["Lower", "Upper"];

fn harness() -> H {
    let mut h = Harness::builder().with_size(vec2(1600.0, 900.0)).with_step_dt(1.0 / 60.0).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.background_jobs = false;
        app.run("file.new", json!({"width": 64, "height": 32, "background": "white"})).unwrap();
        app
    });
    h.run_steps(3);
    h
}

fn open(h: &mut H) -> DialogId {
    crate::dialogs::filter_dialog::open(h.state_mut(), COMMAND).unwrap();
    let id = top(h.state());
    h.run_steps(4);
    id
}

fn selected(h: &H) -> Vec<&'static str> {
    EDGES.into_iter().filter(|edge| h.get_by_role_and_label(Role::RadioButton, edge).accesskit_node().toggled() == Some(Toggled::True)).collect()
}

fn edge(h: &H, id: DialogId) -> Option<String> {
    fields(h.state(), id).text("edge").map(str::to_owned)
}

fn click(h: &mut H, role: Role, label: &str) {
    h.get_by_role_and_label(role, label).click();
    h.run_steps(3);
}

fn previewed_edge(h: &H) -> Option<String> {
    h.state().filter_preview.as_ref().filter(|preview| preview.result.is_some()).and_then(|preview| preview.key.params["edge"].as_str().map(str::to_owned))
}

#[test]
fn edge_is_a_radio_group_lower_above_upper_remembered_after_ok_only() {
    let mut h = harness();
    let id = open(&mut h);
    let tops: Vec<f32> = EDGES.iter().map(|label| h.get_by_role_and_label(Role::RadioButton, label).rect().top()).collect();
    assert!(tops[0] < tops[1], "Lower above Upper: {tops:?}");
    h.get_by_role_and_label(Role::RadioGroup, "Edge");
    assert_eq!(selected(&h), ["Upper"]);

    click(&mut h, Role::RadioButton, "Lower");
    assert_eq!(edge(&h, id).as_deref(), Some("lower"));
    assert_eq!(previewed_edge(&h).as_deref(), Some("lower"), "a click updates the preview");
    click(&mut h, Role::Button, "OK");

    let id = open(&mut h);
    assert_eq!(selected(&h), ["Lower"], "remembered after OK");
    set(h.state_mut(), id, "edge", json!("upper")).unwrap();
    h.run_steps(3);
    assert_eq!(selected(&h), ["Upper"], "a value set from outside selects its button");

    // Keyboard alone: focus a button, move with arrow keys, and select with Space.
    h.get_by_role_and_label(Role::RadioButton, "Upper").focus();
    h.run_steps(2);
    h.key_press(Key::ArrowUp);
    h.run_steps(2);
    h.key_press(Key::Space);
    h.run_steps(3);
    assert_eq!(selected(&h), ["Lower"], "arrow and Space choose an edge");
    assert_eq!(edge(&h, id).as_deref(), Some("lower"));
    assert_eq!(previewed_edge(&h).as_deref(), Some("lower"), "a key choice updates the preview");
    click(&mut h, Role::RadioButton, "Upper");
    assert_eq!(selected(&h), ["Upper"]);
    click(&mut h, Role::Button, "Cancel");

    open(&mut h);
    assert_eq!(selected(&h), ["Lower"], "not remembered after Cancel");
}

#[test]
fn a_smart_filter_opens_with_its_own_edge() {
    let mut h = harness();
    let app = h.state_mut();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.fill", json!({"color": "#bf8040"})).unwrap();
    app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    app.run(COMMAND, json!({"level": 100, "edge": "lower"})).unwrap();
    let state = app.session.active().unwrap();
    let layer = state.active_layer.unwrap();
    let photocraft_doc::LayerContent::Smart(smart) = state.doc.layer(layer).unwrap().content.clone() else { panic!("not a smart object") };
    let ctx = app.ctx().clone();
    crate::smart_ui::open_editor(app, &ctx, layer.0, &smart, 0);
    h.run_steps(4);
    assert_eq!(selected(&h), ["Lower"]);
}
