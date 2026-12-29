//! #19870: while the active document is in Quick Mask, the Quick Mask button's tooltip and accessible name read
//! "Exit Quick Mask Mode"; out of Quick Mask they read "Edit in Quick Mask Mode". The shortcut in parentheses follows
//! the key bound to the command. The name per document and per Color Indicates: `toolbar_quick_mask_icon_tests`.

use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;

use super::{PhotocraftApp, QUICK_MASK};
use crate::input::shortcut_dispatch::tests::app_harness;

const EDIT: &str = "Edit in Quick Mask Mode";
const EXIT: &str = "Exit Quick Mask Mode";
/// The tooltip's second line, in and out of Quick Mask (#19871).
const HINT: &str = "Double click to change Quick Mask Mode options";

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
    assert!(texts.iter().any(|t| t == HINT), "and its double click line; drawn: {texts:?}");
    h.event(egui::Event::PointerGone);
    h.run_steps(3);
}

#[test]
fn the_tooltip_says_exit_while_the_active_document_is_in_quick_mask() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
    let mut h = app_harness(app);
    shows(&mut h, EDIT, "Edit in Quick Mask Mode (Q)");

    // The shortcut follows the key bound to the command.
    h.state_mut().run("edit.keyboardShortcuts", json!({"set": {QUICK_MASK: "J"}, "checkMenuKeys": false})).unwrap();
    h.state_mut().run(QUICK_MASK, json!({"on": true})).unwrap();
    h.run_steps(3);
    shows(&mut h, EXIT, "Exit Quick Mask Mode (J)");
}
