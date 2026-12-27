//! Asset Tags uses the real File Info page, navigation and control adapter.

use std::sync::Arc;

use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::app::framework::BuildApp as _;

type H = Harness<'static, Box<PhotocraftApp>>;

fn harness() -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
    app.sync_views();
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(1200.0, 900.0))
        .with_step_dt(1.0 / 30.0)
        .with_max_steps(64)
        .build_app(|ui, app| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "file.fileInfo", json!({})).unwrap();
    h.run_steps(5);
    h
}

fn call(h: &mut H, method: &str, params: Value) -> Value {
    let ctx = h.ctx.clone();
    let (request, _rx) = crate::control::ControlRequest::new(method, params);
    match crate::control::handle(h.state_mut(), &ctx, &request) {
        crate::control::Reply::Done(reply) => reply,
        _ => panic!("{method} should complete immediately"),
    }
}

fn set(h: &mut H, field: &str, value: Value) {
    let result = call(h, "ui.dialog.set", json!({"dialog":"top", "field":field, "value":value}));
    assert_eq!(result["ok"], true, "{result}");
    h.run_steps(3);
}

fn assert_asset_list(h: &H) {
    let list = h.get_by_role_and_label(Role::List, "Asset Tags");
    let row = h.get_by_role_and_label(Role::ListItem, "—");
    assert!(list.rect().contains_rect(row.rect()));
    // The stock headerless list reserves missing rows at the measured row height and adds
    // symmetric control padding. Derive the inset from the actual first row and allow a
    // point of rounding in the reported accessibility rectangles.
    let inset = row.rect().top() - list.rect().top();
    let expected = 6.0 * row.rect().height() + 2.0 * inset;
    assert!((list.rect().height() - expected).abs() <= 1.0, "Asset Tags reserves six rows: list={:?}, row={:?}, expected={expected}", list.rect(), row.rect());
    assert!(h.query_by_role_and_label(Role::TextInput, "Asset Tags").is_none());
}

#[test]
fn asset_tags_category_renders_a_read_only_empty_list_without_document_or_history_edits() {
    let mut h = harness();
    let state = h.state().session.active().unwrap();
    let before = state.doc.clone();
    let history = state.history.entries();
    h.get_by_role_and_label(Role::ListItem, "Asset Tags").click();
    h.run_steps(5);
    assert_asset_list(&h);
    h.get_by_role_and_label(Role::ListItem, "—").click();
    h.key_press(egui::Key::Delete);
    h.event(egui::Event::Text("not a tag edit".into()));
    h.run_steps(3);
    assert_asset_list(&h);
    let state = h.state().session.active().unwrap();
    assert!(Arc::ptr_eq(&before, &state.doc));
    assert_eq!(state.history.entries(), history);
    h.get_by_role_and_label(Role::Button, "Cancel").click();
    h.run_steps(5);
    assert!(h.state().framework.dialogs.is_empty());
    assert!(Arc::ptr_eq(&before, &h.state().session.active().unwrap().doc));
}

#[test]
fn asset_tags_control_navigation_keeps_basic_draft_and_refuses_edits_without_packet_mutation() {
    let mut h = harness();
    let before = h.state().session.active().unwrap().doc.clone();
    let history = h.state().session.active().unwrap().history.entries();
    set(&mut h, "category", json!("basic"));
    set(&mut h, "title", json!("Uncommitted title"));
    set(&mut h, "category", json!("assetTags"));
    assert_asset_list(&h);
    for field in ["assetTags", "title"] {
        let reply = call(&mut h, "ui.dialog.set", json!({"dialog":"top", "field":field, "value":"replacement"}));
        assert_eq!(reply["ok"], false, "{reply}");
    }
    set(&mut h, "category", json!("basic"));
    let inspected = call(&mut h, "ui.inspect", json!({}));
    let dialog = inspected["result"]["dialogs"].as_array().unwrap().iter().find(|dialog| dialog["key"] == "file.fileInfo").unwrap();
    assert_eq!(dialog["fields"]["title"], "Uncommitted title");
    h.get_by_role_and_label(Role::Button, "Cancel").click();
    h.run_steps(5);
    let state = h.state().session.active().unwrap();
    assert!(Arc::ptr_eq(&before, &state.doc));
    assert_eq!(state.history.entries(), history);
}
