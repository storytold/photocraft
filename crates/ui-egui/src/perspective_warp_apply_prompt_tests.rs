//! #31085: the command fired by a tool key waits for the Perspective Warp answer.
use super::*;
use crate::input::shortcut_dispatch::tests::{app_harness, tap};
use egui::{Key, Modifiers, accesskit::Role};
use egui_kittest::{Harness, kittest::Queryable};

fn warp() -> Harness<'static, Box<PhotocraftApp>> {
    let mut app = super::tests::perspective_app();
    crate::tool_memory::select(&mut app, Tool::Move);
    let src = json!([[20, 20], [100, 20], [100, 100], [20, 100]]);
    let mut dst = src.clone();
    dst[1][1] = json!(5);
    control(&mut app, &json!({"planes":[{"src":src, "dst":dst}]})).unwrap();
    control(&mut app, &json!({"mode":"warp"})).unwrap();
    app_harness(app)
}

fn history(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

#[test]
fn cancel_keeps_the_planes_and_enter_applies_once_before_switching_tools() {
    let mut h = warp();
    let before = history(h.state());
    let planes = h.state().distort.perspective.as_ref().unwrap().describe();
    tap(&mut h, Key::B, Modifiers::NONE);
    h.get_by_role_and_label(Role::Button, "Apply");
    assert_eq!(h.state().ui.tool, Tool::Move);
    tap(&mut h, Key::Escape, Modifiers::NONE);
    assert_eq!(h.state().ui.tool, Tool::Move);
    assert_eq!(h.state().distort.perspective.as_ref().unwrap().describe(), planes);
    assert_eq!(history(h.state()), before);
    tap(&mut h, Key::B, Modifiers::NONE);
    tap(&mut h, Key::Enter, Modifiers::NONE);
    assert!(h.state().distort.perspective.is_none());
    assert_eq!(history(h.state()), before + 1);
    assert_eq!(h.state().ui.tool, Tool::Brush);
}

#[test]
fn the_warp_keeps_its_letters_and_discard_switches_without_history() {
    let mut h = warp();
    let before = history(h.state());
    for key in [Key::L, Key::W, Key::H] {
        tap(&mut h, key, Modifiers::NONE);
        assert!(!h.state().dialog_open());
        assert_eq!(h.state().ui.tool, Tool::Move);
    }
    tap(&mut h, Key::B, Modifiers::NONE);
    h.get_by_role_and_label(Role::Button, "Don't Apply").click();
    h.run_steps(4);
    assert!(h.state().distort.perspective.is_none());
    assert_eq!(history(h.state()), before);
    assert_eq!(h.state().ui.tool, Tool::Brush);
}

#[test]
fn an_arrow_asks_only_without_a_focused_corner() {
    let mut h = warp();
    let past = history(h.state());
    tap(&mut h, Key::ArrowRight, Modifiers::NONE);
    h.get_by_role_and_label(Role::Button, "Apply");
    tap(&mut h, Key::Escape, Modifiers::NONE);
    h.get_by_label("Plane 1, corner 1").focus();
    h.run_steps(3);
    let before = h.state().distort.perspective.as_ref().unwrap().describe();
    tap(&mut h, Key::ArrowRight, Modifiers::NONE);
    assert!(!h.state().dialog_open());
    assert_ne!(h.state().distort.perspective.as_ref().unwrap().describe(), before);
    assert_eq!(history(h.state()), past);
}

#[test]
fn the_arrow_that_asks_does_not_also_nudge_the_layer_or_selection() {
    for tool in [Tool::Move, Tool::RectMarquee] {
        for apply in [true, false] {
            let mut h = warp();
            if tool == Tool::RectMarquee {
                h.state_mut().run("select.rect", json!({"x":12,"y":12,"width":72,"height":64})).unwrap();
                crate::tool_memory::select(h.state_mut(), tool);
                h.run_steps(3);
            }
            let doc = h.state().session.active().unwrap().doc.clone();
            let before = history(h.state());
            tap(&mut h, Key::ArrowDown, Modifiers::NONE);
            assert_eq!(history(h.state()), before, "{tool:?} before answering");
            assert!(Arc::ptr_eq(&doc, &h.state().session.active().unwrap().doc));
            h.get_by_role_and_label(Role::Button, if apply { "Apply" } else { "Don't Apply" }).click();
            h.run_steps(4);
            assert!(h.state().distort.perspective.is_none());
            assert_eq!(h.state().ui.tool, tool);
            assert_eq!(history(h.state()), before + usize::from(apply));
            if !apply {
                assert!(Arc::ptr_eq(&doc, &h.state().session.active().unwrap().doc));
            }
        }
    }
}
