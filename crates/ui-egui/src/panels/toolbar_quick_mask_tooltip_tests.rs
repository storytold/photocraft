//! #19870: while the active document is in Quick Mask, the Quick Mask button's tooltip and accessible name read
//! "Exit Quick Mask Mode", for Masked Areas and Selected Areas alike; out of Quick Mask they read "Edit in Quick Mask
//! Mode". The shortcut in parentheses follows the key bound to the command.

use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;

use super::{PhotocraftApp, QUICK_MASK};
use crate::input::shortcut_dispatch::tests::app_harness;

const EDIT: &str = "Edit in Quick Mask Mode";
const EXIT: &str = "Exit Quick Mask Mode";

fn leaf_shapes<'a>(shape: &'a egui::Shape, out: &mut Vec<&'a egui::Shape>) {
    match shape {
        egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| leaf_shapes(shape, out)),
        egui::Shape::PaintChunk(shapes) => shapes.iter().for_each(|clipped| leaf_shapes(&clipped.shape, out)),
        shape => out.push(shape),
    }
}

/// The texts drawn this frame outside `rect`.
fn texts_outside(h: &Harness<'_, Box<PhotocraftApp>>, rect: egui::Rect) -> Vec<String> {
    let mut shapes = Vec::new();
    for clipped in &h.output().shapes {
        leaf_shapes(&clipped.shape, &mut shapes);
    }
    shapes
        .iter()
        .filter_map(|shape| match shape {
            egui::Shape::Text(text) if !rect.contains_rect(text.visual_bounding_rect()) => Some(text.galley.text().to_owned()),
            _ => None,
        })
        .collect()
}

/// The Quick Mask button is named `name` (and only that name is on a button), and hovering it draws the tooltip `tip`.
fn shows(h: &mut Harness<'static, Box<PhotocraftApp>>, name: &str, tip: &str) {
    h.event(egui::Event::PointerGone);
    h.run_steps(3);
    let other = if name == EDIT { EXIT } else { EDIT };
    assert!(h.query_by_role_and_label(Role::Button, other).is_none(), "no button is named \"{other}\" when it should be \"{name}\"");
    let rect = h.get_by_role_and_label(Role::Button, name).rect();
    h.event(egui::Event::PointerMoved(rect.center()));
    h.run_steps(60);
    let texts = texts_outside(h, rect);
    assert!(texts.iter().any(|t| t == tip), "hovering the button draws the tooltip \"{tip}\"; drawn: {texts:?}");
    h.event(egui::Event::PointerGone);
    h.run_steps(3);
}

#[test]
fn the_tooltip_says_exit_while_the_active_document_is_in_quick_mask() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    for name in ["First", "Second"] {
        app.run("file.new", json!({"width": 64, "height": 64, "name": name})).unwrap();
    }
    assert!(app.session.set_active(0));
    let mut h = app_harness(app);

    shows(&mut h, EDIT, "Edit in Quick Mask Mode (Q)");
    h.state_mut().run(QUICK_MASK, json!({"on": true})).unwrap();
    h.run_steps(3);
    shows(&mut h, EXIT, "Exit Quick Mask Mode (Q)");

    // Color Indicates does not change the text.
    h.state_mut().run("channel.options", json!({"channel": "quickMask", "indicates": "selected"})).unwrap();
    h.run_steps(3);
    shows(&mut h, EXIT, "Exit Quick Mask Mode (Q)");

    // A document that is not in Quick Mask shows the Edit text again, and back on the first one, Exit.
    assert!(h.state_mut().session.set_active(1));
    h.run_steps(3);
    shows(&mut h, EDIT, "Edit in Quick Mask Mode (Q)");
    assert!(h.state_mut().session.set_active(0));
    h.run_steps(3);
    shows(&mut h, EXIT, "Exit Quick Mask Mode (Q)");

    // The shortcut follows the key bound to the command.
    h.state_mut().run("edit.keyboardShortcuts", json!({"set": {QUICK_MASK: "J"}, "checkMenuKeys": false})).unwrap();
    h.run_steps(3);
    shows(&mut h, EXIT, "Exit Quick Mask Mode (J)");

    // Leaving with the button itself returns it to the Edit text.
    h.get_by_role_and_label(Role::Button, EXIT).click();
    h.run_steps(3);
    assert!(h.state().session.active().is_some_and(|st| st.doc.quick_mask.is_none()), "the button left Quick Mask");
    shows(&mut h, EDIT, "Edit in Quick Mask Mode (J)");
}
