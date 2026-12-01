//! Rotate All Windows follows absolute tool angles and Reset View, with local Escape and typed angles (#18739).

use craft::behavior::dock::{Arrangement, DocumentGroup};
use egui::{Key, Modifiers, Rect, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use super::{testing, tools};
use crate::PhotocraftApp;
use crate::state::Tool;

fn app_docs() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    for (width, height) in [(3000, 2000), (2000, 1500)] {
        app.run("file.new", json!({"width": width, "height": height})).unwrap();
    }
    app.sync_views();
    let ids = app.session.documents().iter().map(|document| document.doc.id).collect::<Vec<_>>();
    app.ui.document_windows.docked = ids
        .iter()
        .enumerate()
        .map(|(index, id)| {
            let mut group = DocumentGroup::new(index as u64, vec![*id]);
            group.shown = Some(*id);
            group
        })
        .collect();
    app.ui.document_windows.arrangement = Some(Arrangement::TwoUpVertical);
    app.ui.tool = Tool::RotateView;
    for (view, rotation) in app.ui.views.iter_mut().zip([-40.0, 0.0]) {
        view.rotation = rotation;
    }
    testing::frame(&mut app);
    app
}

fn call(app: &mut PhotocraftApp, method: &str, params: Value) -> Value {
    let ctx = app.ctx().clone();
    let (request, _reply) = crate::control::ControlRequest::new(method, params);
    match crate::control::handle(app, &ctx, &request) {
        crate::control::Reply::Done(value) => value,
        _ => panic!("{method} must reply immediately"),
    }
}

fn set_all(app: &mut PhotocraftApp, enabled: bool) {
    let reply = call(app, "ui.set", json!({"rotateAllWindows": enabled}));
    assert_eq!(reply["ok"], true, "{reply}");
    testing::frame(app);
}

fn angles(app: &PhotocraftApp) -> Vec<f32> {
    app.ui.views.iter().map(|view| view.rotation).collect()
}

fn assert_angles(app: &PhotocraftApp, expected: [f32; 2]) {
    for (actual, expected) in angles(app).into_iter().zip(expected) {
        assert!((actual - expected).abs() < 0.01, "expected {expected}, got {actual}");
    }
}

fn rotate_by(app: &mut PhotocraftApp, delta: f32) {
    let view = testing::view(app).expect("the active canvas");
    let center = view.rect.center();
    let radius = view.rect.width().min(view.rect.height()) * 0.25;
    let from = view.to_doc(center + vec2(radius, 0.0));
    let target = center + vec2(delta.to_radians().cos(), delta.to_radians().sin()) * radius;
    testing::press(app, [from.x, from.y], Modifiers::NONE);
    let point = testing::view(app).unwrap().to_doc(target);
    testing::move_to(app, [point.x, point.y], Modifiers::NONE);
    let point = testing::view(app).unwrap().to_doc(target);
    testing::release(app, [point.x, point.y], Modifiers::NONE);
}

fn reset_row(app: &mut PhotocraftApp) {
    let ctx = testing::ctx(app);
    assert_eq!(crate::shortcut_dispatch::fire_bridged(&ctx, "view.resetView"), Some(true));
    for _ in 0..3 {
        testing::frame(app);
    }
}

#[test]
fn rotation_drag_uses_one_absolute_angle_and_escape_and_reset_have_their_measured_scope() {
    let mut app = app_docs();
    let documents = app.session.documents().iter().map(|state| state.doc.clone()).collect::<Vec<_>>();
    let history = app.session.documents().iter().map(|state| state.history.past_len()).collect::<Vec<_>>();
    set_all(&mut app, true);
    rotate_by(&mut app, -30.0);
    assert_angles(&app, [-30.0, -30.0]);
    testing::key(&mut app, Key::Escape, Modifiers::NONE);
    assert_angles(&app, [-30.0, 0.0]);
    reset_row(&mut app);
    assert_angles(&app, [0.0, 0.0]);
    for ((state, before), history) in app.session.documents().iter().zip(documents).zip(history) {
        assert!(std::sync::Arc::ptr_eq(&state.doc, &before));
        assert_eq!(state.history.past_len(), history);
    }
}

#[test]
fn disabling_rotate_all_keeps_drags_and_both_reset_entry_points_per_document() {
    let mut app = app_docs();
    assert!(!app.ui.tool_options.rotate_all_windows);
    rotate_by(&mut app, -30.0);
    assert_angles(&app, [-40.0, -30.0]);
    reset_row(&mut app);
    assert_angles(&app, [-40.0, 0.0]);
    app.ui.views[1].rotation = 25.0;
    app.run("view.resetView", json!({})).unwrap();
    testing::frame(&mut app);
    assert_angles(&app, [-40.0, 0.0]);
    set_all(&mut app, true);
    app.ui.views[1].rotation = 25.0;
    app.run("view.resetView", json!({})).unwrap();
    testing::frame(&mut app);
    assert_angles(&app, [0.0, 0.0]);
    assert!(app.session.documents().iter().all(|state| state.history.past_len() == 0));
}

#[test]
fn the_option_is_automatable_validated_and_defaulted_for_older_settings() {
    let mut app = app_docs();
    let inspected = call(&mut app, "ui.inspect", json!({}));
    assert_eq!(inspected["result"]["toolOptions"]["rotate_all_windows"], false);
    set_all(&mut app, true);
    let inspected = call(&mut app, "ui.inspect", json!({}));
    assert_eq!(inspected["result"]["toolOptions"]["rotate_all_windows"], true);
    let before = angles(&app);
    let invalid = call(&mut app, "ui.set", json!({"rotateAllWindows": "yes", "rotation": 17.0}));
    assert_eq!(invalid["ok"], false);
    assert_eq!(angles(&app), before, "a rejected patch applies none of its fields");
    assert!(app.ui.tool_options.rotate_all_windows);
    let mut saved = serde_json::to_value(&app.ui.tool_options).unwrap();
    saved.as_object_mut().unwrap().remove("rotate_all_windows");
    app.ui.tool_options = serde_json::from_value(saved).unwrap();
    assert!(!app.ui.tool_options.rotate_all_windows, "settings written before this option default to off");
}

#[test]
fn the_options_bar_checkbox_is_accessible_and_a_typed_angle_stays_local() {
    let mut harness = Harness::builder().with_size(vec2(1440.0, 900.0)).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        for _ in 0..2 {
            app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
        }
        app.sync_views();
        app.ui.views[0].rotation = -40.0;
        app.ui.tool = Tool::RotateView;
        app
    });
    harness.run_steps(8);
    let checkbox = harness.get_by_role_and_label(egui::accesskit::Role::CheckBox, "Rotate All Windows");
    let reset = harness.get_by_role_and_label(egui::accesskit::Role::Button, "Reset View");
    assert!(checkbox.rect().left() > reset.rect().right());
    assert!(!harness.state().ui.tool_options.rotate_all_windows);
    checkbox.click();
    harness.run_steps(4);
    assert!(harness.state().ui.tool_options.rotate_all_windows);
    let angle = harness
        .query_all_by_label("Angle")
        .chain(harness.query_all_by_label("Rotation Angle"))
        .find(|node| node.accesskit_node().value().is_some())
        .expect("the rotation angle field");
    angle.click();
    harness.run_steps(2);
    harness.key_press_modifiers(Modifiers::COMMAND, Key::A);
    let angle = harness
        .query_all_by_label("Angle")
        .chain(harness.query_all_by_label("Rotation Angle"))
        .find(|node| node.accesskit_node().value().is_some())
        .expect("the focused rotation field");
    angle.type_text("17");
    harness.key_press(Key::Enter);
    harness.run_steps(4);
    assert_angles(harness.state(), [-40.0, 17.0]);
    assert!(harness.state().session.documents().iter().all(|state| state.history.past_len() == 0));
}

#[test]
fn floating_document_cases_keep_their_existing_view_state() {
    let mut app = app_docs();
    app.ui.tool_options.rotate_all_windows = true;
    let id = app.session.documents()[0].doc.id;
    let mut group = DocumentGroup::new(7, vec![id]);
    group.shown = Some(id);
    app.ui.document_windows.floating.push((group, Rect::from_min_size(egui::Pos2::ZERO, vec2(300.0, 200.0))));
    tools::follow_rotation(&mut app, -30.0);
    assert_angles(&app, [-40.0, -30.0]);
    app.session.set_active(0);
    tools::follow_rotation(&mut app, 15.0);
    assert_angles(&app, [-40.0, -30.0]);
}
