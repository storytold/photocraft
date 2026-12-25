//! #28596: while text is edited, Ctrl+Shift+Backspace and Ctrl+Shift+Delete change neither the text nor its colour and
//! add no history state. Keys go through full app frames (`raw_input_hook` included), so the fill shortcut can fire.

use egui::{Key, Modifiers};
use photocraft_doc::LayerId;
use serde_json::json;

use crate::PhotocraftApp;
use crate::control::{ControlRequest, Reply, handle};
use crate::shortcut_dispatch::tests::{app_harness, tap};
use crate::shortcut_dispatch::{set_dry_run, take_log};

const CTRL_SHIFT: Modifiers = Modifiers { ctrl: true, command: true, shift: true, ..Modifiers::NONE };

#[test]
fn ctrl_shift_backspace_and_delete_change_nothing_while_text_is_edited() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 640, "height": 360})).unwrap();
    app.run("tools.setColors", json!({"foreground": "#ff0000", "background": "#00ff00"})).unwrap();
    app.sync_views();
    let ctx = app.ctx().clone();
    let mut h = app_harness(app);
    h.state_mut().run("type.create", json!({"text": "ONE TWO THREE", "x": 50, "y": 100, "size": 48, "color": "#000000"})).unwrap();
    crate::type_tool::edit_active(h.state_mut(), &ctx).unwrap();
    h.run_steps(2);
    let layer = LayerId(h.state().ui.text_edit.as_ref().unwrap().layer);
    let state = |app: &PhotocraftApp| {
        let st = app.session.active().unwrap();
        (super::text_layer(&st.doc, layer).unwrap().clone(), st.history.entries(), st.revision)
    };
    let before = state(h.state());
    // A bare caret, then "TW" selected.
    for (anchor, caret) in [(5, 5), (4, 6)] {
        let edit = h.state_mut().ui.text_edit.as_mut().unwrap();
        (edit.anchor, edit.caret) = (anchor, caret);
        for key in [Key::Backspace, Key::Delete] {
            tap(&mut h, key, CTRL_SHIFT);
            assert!(state(h.state()) == before, "{key:?} at {anchor}..{caret}");
            let (request, _) = ControlRequest::new("ui.key", json!({"key": key.name(), "command": true, "shift": true}));
            let Reply::Done(reply) = handle(h.state_mut(), &ctx, &request) else { panic!("ui.key {key:?}: expected an immediate reply") };
            assert_eq!(reply, json!({"ok": true, "result": {"ignored": true}}), "ui.key {key:?} at {anchor}..{caret}");
            h.run_steps(3);
            assert!(state(h.state()) == before, "ui.key {key:?} at {anchor}..{caret}");
        }
        // The Delete chord as egui-winit reports it on Windows. A Cut with Shift held would run Ctrl+Shift+X's command.
        if cfg!(target_os = "windows") {
            h.event(egui::Event::ModifiersChanged(CTRL_SHIFT));
            h.event(egui::Event::Cut);
            h.event(egui::Event::ModifiersChanged(Modifiers::NONE));
            set_dry_run(&ctx, true);
            h.run_steps(3);
            let ran = take_log(&ctx);
            set_dry_run(&ctx, false);
            assert!(ran.is_empty(), "Cut at {anchor}..{caret}: {ran:?}");
            assert!(state(h.state()) == before, "Cut at {anchor}..{caret}");
        }
        let edit = h.state().ui.text_edit.as_ref().expect("still editing");
        assert_eq!((edit.anchor, edit.caret), (anchor, caret));
    }
}

/// A document window's input plugin has no app state: it drops the chords of the window that last noted an open type edit,
/// whichever control has the keyboard there, and leaves the other windows' keys.
#[test]
fn document_window_drops_the_chords_while_its_pass_noted_a_text_edit() {
    use egui::Plugin;
    let ctx = egui::Context::default();
    let window = egui::ViewportId::from_hash_of("document window");
    let chords = |viewport| {
        let key = |key| egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: CTRL_SHIFT };
        egui::RawInput { viewport_id: viewport, events: vec![key(Key::Backspace), key(Key::Delete), key(Key::A)], ..Default::default() }
    };
    let kept = |viewport| {
        let mut input = chords(viewport);
        super::WindowKeypadEnter.input_hook(&ctx, &mut input);
        input.events.len()
    };
    assert_eq!(kept(window), 3, "no text edit noted");
    super::editing::record_text_edit_open(&ctx, window, true);
    assert_eq!(kept(window), 1, "a text edit is open");
    assert_eq!(kept(egui::ViewportId::from_hash_of("other window")), 3, "another window");
    super::editing::record_text_edit_open(&ctx, window, false);
    assert_eq!(kept(window), 3, "the edit ended or a dialog opened");
}
