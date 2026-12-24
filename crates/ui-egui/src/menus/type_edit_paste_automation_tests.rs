//! Pasting text while editing type works over the automation interface (#18254): `ui.key` ⌘V / Ctrl+V and
//! `ui.menu.invoke edit.paste` insert the clipboard text at the caret, as a real key press does.

use egui::{Event, Key, Modifiers, ViewportCommand};
use egui_kittest::Harness;
use photocraft_doc::{LayerContent, LayerId};
use photocraft_engine::Session;
use serde_json::{Value, json};

use crate::control::{ControlRequest, Reply};
use crate::lifecycle_tests::answered;
use crate::{PhotocraftApp, Services, state::Tool};

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

/// The system clipboard holds text, not an image: an image read finds nothing.
fn services() -> Services {
    Services { clipboard_get_image: Some(Box::new(|| Ok(None))), ..Default::default() }
}

/// The Type tool editing "World", the caret at its end, with the control channel open.
fn editing_world() -> (AppHarness, std::sync::mpsc::Sender<ControlRequest>, LayerId) {
    let (mut h, transport) = crate::lifecycle_tests::app_harness(services(), 1);
    let id = LayerId(h.state_mut().run("type.create", json!({"text": "World", "size": 12, "x": 4, "y": 24})).unwrap()["layer"].as_u64().unwrap());
    h.run_steps(2);
    let ctx = h.ctx.clone();
    crate::type_tool::edit_active(h.state_mut(), &ctx).unwrap();
    h.run_steps(3);
    let edit = h.state_mut().ui.text_edit.as_mut().expect("editing type");
    (edit.anchor, edit.caret) = (5, 5);
    h.run_steps(2);
    (h, transport, id)
}

fn text(h: &AppHarness, id: LayerId) -> String {
    match &h.state().session.active().unwrap().doc.layer(id).unwrap().content {
        LayerContent::Text(t) => t.text.clone(),
        _ => panic!("the type layer changed kind"),
    }
}

fn paste_requests(h: &AppHarness) -> usize {
    h.output().viewport_output.values().map(|out| out.commands.iter().filter(|c| **c == ViewportCommand::RequestPaste).count()).sum()
}

/// Sends `method` over the control channel and runs passes until it is answered and a few after: the reply, and how
/// many times the passes asked the window for the clipboard text.
fn send(h: &mut AppHarness, transport: &std::sync::mpsc::Sender<ControlRequest>, method: &str, params: Value) -> (Value, usize) {
    let (req, reply) = ControlRequest::new(method, params);
    transport.send(req).expect("the channel is open");
    let (mut answer, mut requests) = (None, 0);
    for _ in 0..64 {
        h.step();
        requests += paste_requests(h);
        if answer.is_none() {
            answer = reply.try_recv().ok();
        } else {
            break;
        }
    }
    for _ in 0..4 {
        h.step();
        requests += paste_requests(h);
    }
    (answer.unwrap_or_else(|| panic!("{method} was not answered")), requests)
}

/// The window answers a paste request with the clipboard's text.
fn answer_paste(h: &mut AppHarness) {
    h.event(Event::Paste("Hello".into()));
    h.run_steps(3);
}

fn assert_pasted(h: &AppHarness, id: LayerId, how: &str) {
    assert_eq!(text(h, id), "WorldHello", "{how} inserts the clipboard text at the caret");
    assert!(h.state().ui.text_edit.is_some(), "{how}: editing goes on");
    assert!(!h.state().ui.status.starts_with("Nothing to paste"), "{how}: no image-paste status: {}", h.state().ui.status);
    assert_eq!(h.state().session.active().unwrap().doc.layers.len(), 2, "{how}: no layer was pasted");
}

#[test]
fn ui_key_command_v_pastes_text_while_editing_type() {
    let (mut h, transport, id) = editing_world();
    let (reply, requests) = send(&mut h, &transport, "ui.key", json!({"key": "V", "command": true}));
    assert_eq!(reply["ok"], true, "{reply}");
    assert_eq!(reply["result"]["text"], true, "the reply says the clipboard text goes to the type editor: {reply}");
    assert_eq!(requests, 1, "ui.key ⌘V asks the window for the clipboard text once");
    assert_eq!(text(&h, id), "World", "the V key itself types nothing");
    answer_paste(&mut h);
    assert_pasted(&h, id, "ui.key ⌘V");
}

/// Only a plain ⌘V while typing is a text paste: ⇧⌘V while editing, and ⌘V with nothing being edited, stay keys.
#[test]
fn ui_key_other_v_chords_stay_keys() {
    let (mut h, transport, _id) = editing_world();
    let (reply, _) = send(&mut h, &transport, "ui.key", json!({"key": "V", "command": true, "shift": true}));
    assert!(reply["result"].get("text").is_none(), "⇧⌘V is no text paste: {reply}");
    let (mut h, transport) = crate::lifecycle_tests::app_harness(services(), 1);
    let (reply, requests) = send(&mut h, &transport, "ui.key", json!({"key": "V", "command": true}));
    assert!(reply["result"].get("text").is_none(), "⌘V with nothing being edited is the document's Paste: {reply}");
    assert_eq!(requests, 0, "and asks for no clipboard text");
}

#[test]
fn menu_invoke_edit_paste_pastes_text_while_editing_type() {
    let (mut h, transport, id) = editing_world();
    let (reply, requests) = send(&mut h, &transport, "ui.menu.invoke", json!({"id": "edit.paste"}));
    assert_eq!(reply["ok"], true, "{reply}");
    assert_ne!(reply["result"]["pasted"], false, "a text paste is no failed paste: {reply}");
    assert_eq!(reply["result"]["text"], true, "the reply says the clipboard text goes to the type editor: {reply}");
    assert_eq!(requests, 1, "Paste asks the window for the clipboard text once");
    answer_paste(&mut h);
    assert_pasted(&h, id, "ui.menu.invoke edit.paste");
}

/// The reference: a real ⌘V press reaches the window's input, before the frame's input hooks.
#[test]
fn real_command_v_pastes_text_while_editing_type() {
    let (mut h, _transport, id) = editing_world();
    h.event(Event::Key { key: Key::V, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::COMMAND });
    h.step();
    let requests = paste_requests(&h);
    h.event(Event::Key { key: Key::V, physical_key: None, pressed: false, repeat: false, modifiers: Modifiers::COMMAND });
    h.run_steps(2);
    assert_eq!(requests, 1, "a real ⌘V asks the window for the clipboard text");
    answer_paste(&mut h);
    assert_pasted(&h, id, "a real ⌘V");
}

/// Services whose OS clipboard holds `text` (`None`: nothing readable), as the desktop shell's reader would give it.
fn services_with_text(text: Option<&str>) -> Services {
    let text = text.map(str::to_owned);
    Services { clipboard_get_text: Some(Box::new(move || Ok(text.clone()))), ..Services::default() }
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
    assert_eq!(reply.get("pasted"), Some(&json!(true)), "a text paste reports pasted: {reply}");
}

#[test]
fn menu_invoke_pastes_clipboard_text_at_the_caret() {
    let mut app = PhotocraftApp::new(Session::new(), services_with_text(Some("Hello")));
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
}

#[test]
fn ui_key_ctrl_v_pastes_clipboard_text_at_the_caret() {
    let (transport, requests) = std::sync::mpsc::channel();
    let requests = std::cell::Cell::new(Some(requests));
    let mut harness = Harness::builder().with_size(egui::vec2(1200.0, 800.0)).with_step_dt(1.0 / 60.0).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), Session::new(), services_with_text(Some("Hello")));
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
}

#[test]
fn menu_invoke_asks_the_window_when_clipboard_text_is_unavailable() {
    let mut app = PhotocraftApp::new(Session::new(), services_with_text(None));
    let ctx = app.ctx().clone();
    app.run("file.new", json!({"width": 200, "height": 100, "background": "white"})).unwrap();
    app.sync_views();
    let layer = begin_editing_world(&mut app, &ctx);

    let (req, _rx) = ControlRequest::new("ui.menu.invoke", json!({"id": "edit.paste"}));
    let Reply::Done(reply) = crate::control::handle(&mut app, &ctx, &req) else {
        panic!("edit.paste should reply immediately");
    };
    assert_eq!(reply["ok"], true, "{reply}");
    assert_eq!(reply["result"], json!({"pasted": false, "pending": true}), "the reply says nothing was pasted yet: {reply}");
    assert_eq!(layer_text(&app, layer).as_deref(), Some("World"), "no text yet: the window paste is still pending");
    assert_ne!(app.ui.status, "Nothing to paste: the clipboard holds no image");
}

#[test]
fn ui_key_ctrl_v_leaves_the_paste_to_another_focused_text_field() {
    let mut app = PhotocraftApp::new(Session::new(), services_with_text(Some("Hello")));
    let ctx = app.ctx().clone();
    app.run("file.new", json!({"width": 200, "height": 100, "background": "white"})).unwrap();
    app.sync_views();
    let layer = begin_editing_world(&mut app, &ctx);
    // The type edit stays open while another text field, such as the task bar's Size, holds the keyboard.
    let field = egui::Id::unique("other-text-field");
    ctx.memory_mut(|m| m.request_focus(field));
    egui::text_edit::TextEditState::default().store(&ctx, field);
    assert!(ctx.text_edit_focused());

    let (req, _rx) = ControlRequest::new("ui.key", json!({"key": "V", "command": true}));
    let _ = crate::control::handle(&mut app, &ctx, &req);
    assert_eq!(layer_text(&app, layer).as_deref(), Some("World"), "the type layer is not written while another field has focus");
}

/// An app editing "World" with "Hello" on the clipboard, and the layer being edited.
fn editing() -> (Box<PhotocraftApp>, egui::Context, LayerId) {
    let mut app = PhotocraftApp::new(Session::new(), services_with_text(Some("Hello")));
    let ctx = app.ctx().clone();
    app.run("file.new", json!({"width": 200, "height": 100, "background": "white"})).unwrap();
    app.sync_views();
    let layer = begin_editing_world(&mut app, &ctx);
    (app, ctx, layer)
}

fn key(app: &mut PhotocraftApp, ctx: &egui::Context, params: Value) {
    let (req, _rx) = ControlRequest::new("ui.key", params);
    let _ = crate::control::handle(app, ctx, &req);
}

/// The flags may be grouped under `modifiers`, as `ui.key` takes them.
#[test]
fn ui_key_with_grouped_modifiers_pastes_too() {
    let (mut app, ctx, layer) = editing();
    key(&mut app, &ctx, json!({"key": "V", "modifiers": {"command": true}}));
    assert_eq!(layer_text(&app, layer).as_deref(), Some("WorldHello"));
}

/// A modifier flag of the wrong type is `ui.key`'s error, not a paste.
#[test]
fn ui_key_with_a_flag_that_is_not_a_boolean_pastes_nothing() {
    for params in [
        json!({"key": "V", "command": true, "shift": "yes"}),
        json!({"key": "V", "modifiers": {"command": true, "alt": 1}}),
        json!({"key": "V", "command": true, "hold": "no"}),
    ] {
        let (mut app, ctx, layer) = editing();
        key(&mut app, &ctx, params.clone());
        assert_eq!(layer_text(&app, layer).as_deref(), Some("World"), "{params}");
    }
}

/// A modal dialog over the edit takes the key, as it takes a real one.
#[test]
fn ui_key_paste_leaves_the_type_alone_under_a_modal_dialog() {
    let (mut app, ctx, layer) = editing();
    crate::menus::invoke(&mut app, &ctx, "help.about", json!({})).unwrap();
    assert!(app.dialog_open() && app.ui.text_edit.is_some(), "About is open over the type edit");
    key(&mut app, &ctx, json!({"key": "V", "command": true}));
    assert_eq!(layer_text(&app, layer).as_deref(), Some("World"));
}

/// A request queued before the paste selected another layer: the paste does not write into the edited one.
#[test]
fn a_paste_after_another_layer_was_selected_writes_nothing() {
    for menu in [false, true] {
        let (mut app, ctx, layer) = editing();
        let other = app.session.active().unwrap().doc.layers.iter().map(|l| l.id).find(|id| *id != layer).unwrap();
        app.session.execute("layer.select", json!({"layer": other.0})).unwrap();
        if menu {
            let (req, _rx) = ControlRequest::new("ui.menu.invoke", json!({"id": "edit.paste"}));
            let _ = crate::control::handle(&mut app, &ctx, &req);
        } else {
            key(&mut app, &ctx, json!({"key": "V", "command": true}));
        }
        assert_eq!(layer_text(&app, layer).as_deref(), Some("World"), "menu: {menu}");
    }
}
