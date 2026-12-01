use egui::{Key, Modifiers};
use serde_json::json;

use crate::control::{ControlRequest, Reply};
use crate::input::shortcut_dispatch::tests::{app_harness, tap};
use crate::panels::QUICK_MASK;
use crate::{PhotocraftApp, Services};

fn assert_menu_has_no_quick_mask_shortcut(app: &mut PhotocraftApp) {
    let ctx = app.ctx().clone();
    let (request, _reply) = ControlRequest::new("ui.menu.list", json!({}));
    let Reply::Done(reply) = crate::control::handle(app, &ctx, &request) else { panic!("expected a menu list") };
    let row = reply["result"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == QUICK_MASK && row["path"] == json!(["Select"]))
        .expect("Quick Mask stays in the Select menu");
    assert!(row["shortcut"].is_null(), "the Select menu does not show a Quick Mask shortcut: {row}");
}

fn quick_mask(app: &PhotocraftApp) -> bool {
    app.session.active().unwrap().doc.quick_mask.is_some()
}

#[test]
fn quick_mask_menu_omits_the_hint_while_q_still_toggles_after_a_shortcut_reset() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
    let mut h = app_harness(app);
    assert_menu_has_no_quick_mask_shortcut(h.state_mut());

    tap(&mut h, Key::Q, Modifiers::NONE);
    assert!(quick_mask(h.state()), "Q is bound by default");
    tap(&mut h, Key::Q, Modifiers::NONE);
    assert!(!quick_mask(h.state()));

    h.state_mut().run("edit.keyboardShortcuts", json!({"set": {(QUICK_MASK): ""}})).unwrap();
    h.run_steps(2);
    tap(&mut h, Key::Q, Modifiers::NONE);
    assert!(!quick_mask(h.state()), "the user can remove Q");

    h.state_mut().run("edit.keyboardShortcuts", json!({"reset": true})).unwrap();
    h.run_steps(2);
    tap(&mut h, Key::Q, Modifiers::NONE);
    assert!(quick_mask(h.state()), "reset restores Q");
    assert_menu_has_no_quick_mask_shortcut(h.state_mut());
}
