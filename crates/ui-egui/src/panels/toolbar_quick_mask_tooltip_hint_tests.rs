//! #14012 and #19871: a double click on the Quick Mask button enters Quick Mask and opens Quick Mask Options, and the
//! button's tooltip says so on a second line, in and out of Quick Mask.

use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;

use super::{PhotocraftApp, QUICK_MASK};
use crate::input::shortcut_dispatch::tests::app_harness;

const HINT: &str = "Double click to change Quick Mask Mode options";

fn harness() -> Harness<'static, Box<PhotocraftApp>> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
    app_harness(app)
}

fn in_quick_mask(h: &Harness<'static, Box<PhotocraftApp>>) -> bool {
    h.state().session.active().is_some_and(|st| st.doc.quick_mask.is_some())
}

fn click(h: &mut Harness<'static, Box<PhotocraftApp>>, at: egui::Pos2) {
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() });
        h.run_steps(1);
    }
}

fn button_rect(h: &Harness<'static, Box<PhotocraftApp>>) -> egui::Rect {
    let node = h.query_by_role_and_label(Role::Button, "Edit in Quick Mask Mode").or_else(|| h.query_by_role_and_label(Role::Button, "Exit Quick Mask Mode"));
    node.expect("the Quick Mask button").rect()
}

fn hint_drawn(h: &Harness<'static, Box<PhotocraftApp>>) -> bool {
    fn walk(shape: &egui::Shape, found: &mut bool) {
        match shape {
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| walk(s, found)),
            egui::Shape::PaintChunk(shapes) => shapes.iter().for_each(|c| walk(&c.shape, found)),
            egui::Shape::Text(text) if text.galley.text() == HINT => *found = true,
            _ => {}
        }
    }
    let mut found = false;
    h.output().shapes.iter().for_each(|c| walk(&c.shape, &mut found));
    found
}

fn hover_shows_hint(h: &mut Harness<'static, Box<PhotocraftApp>>) -> bool {
    h.event(egui::Event::PointerGone);
    h.run_steps(3);
    let at = button_rect(h).center();
    h.event(egui::Event::PointerMoved(at));
    h.run_steps(60);
    hint_drawn(h)
}

#[test]
fn the_tooltip_carries_the_double_click_line_in_and_out_of_quick_mask() {
    let mut h = harness();
    assert!(hover_shows_hint(&mut h), "out of Quick Mask");
    h.state_mut().run(QUICK_MASK, json!({"on": true})).unwrap();
    h.run_steps(3);
    assert!(hover_shows_hint(&mut h), "in Quick Mask");
}

#[test]
fn a_double_click_enters_quick_mask_and_opens_its_options() {
    let mut h = harness();
    h.run_steps(3);
    let at = button_rect(&h).center();
    click(&mut h, at);
    click(&mut h, at);
    h.run_steps(10);
    assert!(in_quick_mask(&h), "the double click leaves Quick Mask on");
    assert!(!h.state().framework.dialogs.is_empty(), "Quick Mask Options is open");
    assert_eq!(crate::dialogs::params::captured(h.state(), "channel.options")["channel"], json!("quickMask"));
}

#[test]
fn a_double_click_inside_quick_mask_stays_in_it_and_opens_the_options() {
    let mut h = harness();
    h.state_mut().run(QUICK_MASK, json!({"on": true})).unwrap();
    h.run_steps(3);
    let at = button_rect(&h).center();
    click(&mut h, at);
    click(&mut h, at);
    h.run_steps(10);
    assert!(in_quick_mask(&h));
    assert!(!h.state().framework.dialogs.is_empty());
    assert_eq!(crate::dialogs::params::captured(h.state(), "channel.options")["channel"], json!("quickMask"));
}

#[test]
fn a_single_click_opens_no_dialog() {
    let mut h = harness();
    h.run_steps(3);
    let at = button_rect(&h).center();
    click(&mut h, at);
    h.run_steps(10);
    assert!(in_quick_mask(&h));
    assert!(h.state().framework.dialogs.is_empty());
}

#[test]
fn switching_documents_before_the_double_click_settles_opens_no_dialog() {
    let mut h = harness();
    h.state_mut().run("file.new", json!({"width": 64, "height": 64})).unwrap();
    assert!(h.state_mut().session.set_active(0));
    h.run_steps(3);
    let at = button_rect(&h).center();
    click(&mut h, at);
    // The second press makes it a double click; the other document becomes active before the second release.
    h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: true, modifiers: Default::default() });
    h.run_steps(1);
    assert!(h.state_mut().session.set_active(1));
    h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: false, modifiers: Default::default() });
    h.run_steps(10);
    assert!(h.state().framework.dialogs.is_empty(), "the double click was on another document");
}

#[test]
fn closing_the_document_before_the_double_click_settles_opens_no_dialog() {
    let mut h = harness();
    h.state_mut().run("file.new", json!({"width": 64, "height": 64})).unwrap();
    assert!(h.state_mut().session.set_active(0));
    h.run_steps(3);
    let at = button_rect(&h).center();
    click(&mut h, at);
    h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: true, modifiers: Default::default() });
    h.run_steps(1);
    // The next document takes index 0 and stays the active one at that index.
    h.state_mut().session.close(0);
    h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: false, modifiers: Default::default() });
    h.run_steps(10);
    assert!(h.state().framework.dialogs.is_empty(), "the double click was on a document that is gone");
}
