//! Filter > Stylize > Diffuse opens where it was last closed, with OK, Cancel or Escape, pulled back inside a smaller
//! window (#29478).

use egui::accesskit::Role;
use egui::{Event, Modifiers, PointerButton, Rect, Vec2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::{Map, json};

use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

const COMMAND: &str = "filter.stylize.diffuse";
const TITLE: &str = "Diffuse";

fn harness() -> H {
    let mut h = Harness::builder().with_size(vec2(1400.0, 1000.0)).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, crate::theme::AppTheme::pro());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), Default::default());
        app.run("file.new", json!({"width": 200, "height": 120})).unwrap();
        app
    });
    h.run_steps(4);
    h
}

fn open(h: &mut H) -> Rect {
    crate::filter_dialog::open(h.state_mut(), COMMAND).unwrap();
    h.run_steps(8);
    dialog(h)
}

fn dialog(h: &H) -> Rect {
    h.get_by_role_and_label(Role::Dialog, TITLE).rect()
}

/// Drags the dialog by its title band by `by` and returns where it ended.
fn drag(h: &mut H, by: Vec2) -> Rect {
    let before = dialog(h);
    let at = before.min + vec2(before.width() / 2.0, 6.0);
    let press = |pressed, pos| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    let events = [Event::PointerMoved(at), press(true, at), Event::PointerMoved(at + by * 0.5), Event::PointerMoved(at + by), press(false, at + by)];
    for event in events {
        h.event(event);
        h.run_steps(2);
    }
    let moved = dialog(h);
    assert!((moved.min - before.min - by).length() < 1.0, "the drag moves the dialog: {before:?} to {moved:?}");
    moved
}

fn close(h: &mut H, button: &str) {
    h.get_by_role_and_label(Role::Button, button).click();
    closed(h);
}

/// Runs frames until the dialog is gone and the filter OK started has ended.
fn closed(h: &mut H) {
    h.run_steps(8);
    for _ in 0..5000 {
        if !h.state().session.has_jobs() {
            break;
        }
        h.run_steps(1);
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    assert!(!h.state().session.has_jobs(), "the filter ended");
    h.run_steps(2);
    assert!(h.query_by_role_and_label(Role::Dialog, TITLE).is_none(), "the dialog closed");
}

#[test]
fn diffuse_opens_where_ok_cancel_or_escape_left_it() {
    let mut h = harness();
    let first = open(&mut h);
    let moved = drag(&mut h, vec2(140.0, 90.0));
    close(&mut h, "OK");
    assert!(open(&mut h).min.distance(moved.min) < 1.0, "after OK");
    assert!(moved.min.distance(first.min) > 1.0);

    let moved = drag(&mut h, vec2(-60.0, 50.0));
    close(&mut h, "Cancel");
    assert!(open(&mut h).min.distance(moved.min) < 1.0, "after Cancel");

    let moved = drag(&mut h, vec2(-90.0, -40.0));
    h.key_press(egui::Key::Escape);
    closed(&mut h);
    assert!(open(&mut h).min.distance(moved.min) < 1.0, "after Escape");
}

#[test]
fn an_unmoved_diffuse_opens_again_in_the_same_place() {
    let mut h = harness();
    let first = open(&mut h);
    close(&mut h, "Cancel");
    assert!(open(&mut h).min.distance(first.min) < 1.0, "it shows again, where it was");
}

#[test]
fn a_remembered_diffuse_place_is_pulled_back_inside_a_smaller_window() {
    let mut h = harness();
    open(&mut h);
    let moved = drag(&mut h, vec2(250.0, 150.0));
    close(&mut h, "Cancel");

    let window = moved.max.to_vec2() - vec2(80.0, 60.0);
    h.set_size(window);
    h.run_steps(4);
    let shown = open(&mut h);
    assert!(shown.min.x >= 0.0 && shown.min.y >= 0.0 && shown.max.x <= window.x + 1.0 && shown.max.y <= window.y + 1.0, "{shown:?} in {window:?}");
    // Pulled back from the remembered place, not opened in the middle: it stays against the edges it crossed.
    assert!(shown.max.x > window.x - 20.0 && shown.max.y > window.y - 20.0, "near the remembered place: {shown:?} in {window:?}");
}

#[test]
fn editing_a_diffuse_smart_filter_keeps_its_own_placement() {
    let mut h = harness();
    let first = open(&mut h);
    drag(&mut h, vec2(140.0, 90.0));
    close(&mut h, "Cancel");

    let app = h.state_mut();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.fill", json!({"contents": "black"})).unwrap();
    app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    app.run(COMMAND, json!({})).unwrap();
    let layer = app.session.active().unwrap().active_layer.unwrap();
    let target = crate::smart_filter_dialog::target(app, layer, 0).unwrap();
    crate::filter_dialog::open_smart_edit(app, COMMAND, &Map::new(), target).unwrap();
    h.run_steps(8);
    let edit = dialog(&h);
    assert!(edit.center().distance(first.center()) < 2.0, "the smart filter's dialog opens where it always did: {edit:?}, first {first:?}");
}
