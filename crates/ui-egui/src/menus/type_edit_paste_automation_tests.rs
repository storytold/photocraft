//! #18254: while editing type, automation Ctrl+V and Edit › Paste insert clipboard text.

use std::sync::Mutex;

use egui_kittest::Harness;
use photocraft_doc::{LayerContent, LayerId};
use photocraft_engine::Session;
use serde_json::{Value, json};

use crate::control::{ControlRequest, Reply};
use crate::lifecycle_tests::answered;
use crate::{PhotocraftApp, Services, state::Tool};

/// Clipboard text the type-edit paste reader returns for these tests.
static CLIP: Mutex<Option<String>> = Mutex::new(None);

fn install_reader() {
    crate::shortcuts::set_clipboard_text_reader(|| CLIP.lock().ok().and_then(|guard| guard.clone()));
}

fn set_clip(text: &str) {
    install_reader();
    *CLIP.lock().expect("clipboard lock") = Some(text.to_string());
}

fn clear_clip() {
    install_reader();
    *CLIP.lock().expect("clipboard lock") = None;
}

fn layer_text(app: &PhotocraftApp, id: LayerId) -> Option<String> {
    match &app.session.active()?.doc.layer(id)?.content {
        LayerContent::Text(text) => Some(text.text.clone()),
        _ => None,
    }
}

fn begin_editing_world(app: &mut PhotocraftApp, ctx: &egui::Context) -> LayerId {
    app.ui.tool = Tool::Type;
    let layer = LayerId(app.run("type.create", json!({"text": "World", "size": 24, "x": 20, "y": 50})).unwrap()["layer"].as_u64().unwrap());
    crate::menus::invoke(app, ctx, "type.editText", json!({})).unwrap();
    let ed = app.ui.text_edit.as_mut().expect("type edit is open");
    let end = "World".chars().count();
    ed.caret = end;
    ed.anchor = end;
    layer
}

fn assert_text_paste_reply(reply: &Value) {
    assert_ne!(reply.get("pasted"), Some(&json!(false)), "text paste must not report the image miss: {reply}");
    assert_eq!(reply.get("pasted"), Some(&json!(true)), "sync text paste reports pasted: {reply}");
}

#[test]
fn menu_invoke_pastes_clipboard_text_at_the_caret() {
    set_clip("Hello");
    let mut app = PhotocraftApp::new(Session::new(), Services::default());
    let ctx = app.ctx().clone();
    app.run("file.new", json!({"width": 200, "height": 100, "background": "white"})).unwrap();
    app.sync_views();
    let layer = begin_editing_world(&mut app, &ctx);
    let before_status = app.ui.status.clone();

    let (req, _rx) = ControlRequest::new("ui.menu.invoke", json!({"id": "edit.paste"}));
    let Reply::Done(reply) = crate::control::handle(&mut app, &ctx, &req) else {
        panic!("edit.paste should reply immediately");
    };
    assert_eq!(reply["ok"], true, "{reply}");
    assert_text_paste_reply(&reply["result"]);
    assert_eq!(layer_text(&app, layer).as_deref(), Some("WorldHello"));
    assert_ne!(app.ui.status, "Nothing to paste: the clipboard holds no image");
    assert!(app.ui.status == before_status || !app.ui.status.contains("Nothing to paste"), "status={}", app.ui.status);
    clear_clip();
}

#[test]
fn ui_key_ctrl_v_pastes_clipboard_text_at_the_caret() {
    set_clip("Hello");
    let (transport, requests) = std::sync::mpsc::channel();
    let requests = std::cell::Cell::new(Some(requests));
    let mut harness = Harness::builder().with_size(egui::vec2(1200.0, 800.0)).with_step_dt(1.0 / 60.0).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), Session::new(), Services::default());
        app.run("file.new", json!({"width": 200, "height": 100, "background": "white"})).unwrap();
        app.control = Some(craft::automation::ControlChannel::new(requests.take().expect("one channel")));
        app
    });
    harness.run_steps(8);

    let ctx = harness.ctx.clone();
    let layer = begin_editing_world(harness.state_mut(), &ctx);
    harness.run_steps(8);

    let reply = answered(&mut harness, &transport, "ui.key", json!({"key": "V", "command": true}));
    assert_eq!(reply["ok"], true, "{reply}");
    harness.run_steps(8);

    assert_eq!(layer_text(harness.state(), layer).as_deref(), Some("WorldHello"));
    assert_ne!(harness.state().ui.status, "Nothing to paste: the clipboard holds no image");
    clear_clip();
}

#[test]
fn menu_invoke_asks_the_window_when_clipboard_text_is_unavailable() {
    clear_clip();
    let mut app = PhotocraftApp::new(Session::new(), Services::default());
    let ctx = app.ctx().clone();
    app.run("file.new", json!({"width": 200, "height": 100, "background": "white"})).unwrap();
    app.sync_views();
    let layer = begin_editing_world(&mut app, &ctx);

    let (req, _rx) = ControlRequest::new("ui.menu.invoke", json!({"id": "edit.paste"}));
    let Reply::Done(reply) = crate::control::handle(&mut app, &ctx, &req) else {
        panic!("edit.paste should reply immediately");
    };
    assert_eq!(reply["ok"], true, "{reply}");
    assert_ne!(reply["result"].get("pasted"), Some(&json!(false)), "{reply}");
    assert_eq!(layer_text(&app, layer).as_deref(), Some("World"), "no text yet: the window paste is still pending");
    assert_ne!(app.ui.status, "Nothing to paste: the clipboard holds no image");
}
