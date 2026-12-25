//! #31076: Enter in Edit › Perspective Warp goes on from Layout to Warp and keeps the planes; in Warp it commits. The
//! check mark and the control channel commit in both modes.

use craft::imaging::ui::warp::perspective::{Plane, PlaneMode};
use egui::accesskit::Role;
use egui::{Event, Key, Modifiers, PointerButton};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::Document;
use serde_json::json;
use std::sync::Arc;

use crate::PhotocraftApp;
use crate::canvas::testing::to_screen;
use crate::shortcut_dispatch::tests::tap;

type H = Harness<'static, Box<PhotocraftApp>>;

/// The whole app with an opaque block on a layer, Perspective Warp started from the menu bar.
fn session() -> H {
    let mut h = Harness::builder().with_size(egui::vec2(1400.0, 900.0)).with_step_dt(1.0 / 60.0).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
        app.run("layer.new.layer", json!({"name": "Paint"})).unwrap();
        app.run("select.rect", json!({"x": 50, "y": 50, "width": 300, "height": 200})).unwrap();
        app.run("edit.fill", json!({"color": "#c03020"})).unwrap();
        app.run("select.deselect", json!({})).unwrap();
        app
    });
    h.run_steps(6);
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "edit.perspectiveWarp", json!({})).unwrap();
    h.run_steps(6);
    assert!(open(&h));
    h
}

fn open(h: &H) -> bool {
    h.state().distort.perspective.is_some()
}

fn shown(h: &H) -> (PlaneMode, Vec<Plane>) {
    let warp = &h.state().distort.perspective.as_ref().expect("Perspective Warp is open").warp;
    (warp.mode(), warp.planes().to_vec())
}

fn document(h: &H) -> (Arc<Document>, usize) {
    let st = h.state().session.active().unwrap();
    (st.doc.clone(), st.history.past_len())
}

fn press(pos: egui::Pos2, pressed: bool) -> Event {
    Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE }
}

/// Presses at `from`, moves to `to` and lets go.
fn drag(h: &mut H, from: [f64; 2], to: [f64; 2]) {
    let (from, to) = (to_screen(h.state(), from), to_screen(h.state(), to));
    for event in [Event::PointerMoved(from), press(from, true), Event::PointerMoved(from + (to - from) * 0.5), Event::PointerMoved(to), press(to, false)] {
        h.event(event);
        h.run_steps(2);
    }
}

/// Draws one plane in Layout and clicks its first corner, which gives the corner the keyboard.
fn plane_with_the_keyboard(h: &mut H) {
    drag(h, [100.0, 100.0], [300.0, 200.0]);
    assert_eq!(shown(h).1.len(), 1, "one plane is drawn");
    drag(h, [100.0, 100.0], [100.0, 100.0]);
    assert_eq!(shown(h).0, PlaneMode::Layout);
}

#[test]
fn enter_in_layout_goes_on_to_warp_and_keeps_the_planes() {
    let mut h = session();
    plane_with_the_keyboard(&mut h);
    let ((_, planes), (doc, past)) = (shown(&h), document(&h));
    tap(&mut h, Key::Enter, Modifiers::NONE);
    assert_eq!(shown(&h), (PlaneMode::Warp, planes));
    let after = document(&h);
    assert!(Arc::ptr_eq(&doc, &after.0) && after.1 == past, "the document is as it was");
}

/// The keys of the whole job: Enter for Warp, a corner moved, Enter to commit.
#[test]
fn enter_in_warp_commits_one_step() {
    let mut h = session();
    plane_with_the_keyboard(&mut h);
    let past = document(&h).1;
    tap(&mut h, Key::Enter, Modifiers::NONE);
    drag(&mut h, [100.0, 100.0], [80.0, 70.0]);
    assert_ne!(shown(&h).1[0].source, shown(&h).1[0].target, "the corner moved");
    tap(&mut h, Key::Enter, Modifiers::NONE);
    assert!(!open(&h));
    let st = h.state().session.active().unwrap();
    assert_eq!(st.history.past_len(), past + 1);
    assert_eq!(st.history.undo_label(), Some("Perspective Warp"));
}

/// A held Enter repeats: it must not run on through Warp and close the session. A new press commits.
#[test]
fn a_held_enter_goes_no_further_than_warp() {
    for physical_key in [None, Some(Key::Enter), Some(Key::NumpadEnter)] {
        let mut h = session();
        plane_with_the_keyboard(&mut h);
        let planes = shown(&h).1;
        let key = |pressed, repeat| Event::Key { key: Key::Enter, physical_key, pressed, repeat, modifiers: Modifiers::NONE };
        for event in [key(true, false), key(true, true), key(true, true), key(false, false)] {
            h.event(event);
            h.run_steps(2);
            assert!(open(&h), "{physical_key:?}: the session is still open");
        }
        assert_eq!(shown(&h), (PlaneMode::Warp, planes));
        h.event(key(true, false));
        h.run_steps(2);
        assert!(!open(&h), "{physical_key:?}: a new press ends it");
    }
}

/// Enter while a corner is dragged in Layout keeps the session, where it used to close it.
#[test]
fn enter_in_a_running_drag_keeps_the_planes() {
    let mut h = session();
    plane_with_the_keyboard(&mut h);
    let (from, to) = (to_screen(h.state(), [100.0, 100.0]), to_screen(h.state(), [80.0, 70.0]));
    for event in [Event::PointerMoved(from), press(from, true), Event::PointerMoved(from + (to - from) * 0.5), Event::PointerMoved(to)] {
        h.event(event);
        h.run_steps(2);
    }
    tap(&mut h, Key::Enter, Modifiers::NONE);
    assert_eq!(shown(&h).1.len(), 1);
    h.event(press(to, false));
    h.run_steps(2);
    assert_eq!((shown(&h).0, shown(&h).1.len()), (PlaneMode::Layout, 1));
}

#[test]
fn the_check_mark_and_the_control_channel_commit_in_layout_too() {
    for control in [false, true] {
        let mut h = session();
        plane_with_the_keyboard(&mut h);
        let past = document(&h).1;
        if control {
            crate::perspective_ui::control(h.state_mut(), &json!({"commit": true})).unwrap();
        } else {
            h.query_all_by_role(Role::Button)
                .find(|n| n.accesskit_node().label().as_deref() == Some("Commit Perspective Warp"))
                .expect("the check mark")
                .click();
            h.run_steps(4);
        }
        assert!(!open(&h), "through the control channel: {control}");
        assert_eq!(document(&h).1, past);
    }
}
