//! #28596: while text is edited, Ctrl+Shift+Backspace and Ctrl+Shift+Delete change neither the text nor its colour and
//! add no history state. Keys go through full app frames (`raw_input_hook` included), so the fill shortcut can fire.

use egui::{Key, Modifiers};
use photocraft_doc::LayerId;
use serde_json::json;

use crate::PhotocraftApp;
use crate::control::{ControlRequest, handle};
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
            handle(h.state_mut(), &ctx, &request);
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
