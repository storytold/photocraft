//! Pasting text while editing type works over the automation interface (#18254): `ui.key` ⌘V / Ctrl+V and
//! `ui.menu.invoke edit.paste` insert the clipboard text at the caret, as a real key press does.

use egui::{Event, Key, Modifiers, ViewportCommand};
use egui_kittest::Harness;
use photocraft_doc::{LayerContent, LayerId};
use serde_json::{Value, json};

use crate::{ControlRequest, PhotocraftApp, Services};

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
