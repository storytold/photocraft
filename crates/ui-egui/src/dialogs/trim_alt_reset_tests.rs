//! #26688: Holding Alt leaves Trim's Cancel button in place.

use egui::accesskit::Role;
use egui::{Event, Key, Modifiers};
use egui_kittest::kittest::Queryable;
use serde_json::json;

use crate::new_doc_remember_tests::{app, harness};

#[test]
fn trim_alt_cancel_and_escape_close_without_trimming() {
    let mut app = app();
    // Leave a transparent border that confirming Trim would remove.
    app.run("file.new", json!({"width": 48, "height": 32, "background": "transparent"})).unwrap();
    app.run("select.rect", json!({"x": 5, "y": 5, "width": 30, "height": 20})).unwrap();
    app.run("edit.fill", json!({"color": "#000000"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    let mut h = harness(app);
    let before = h.state().session.active().unwrap();
    let (size, steps) = (before.doc.size, before.history.past_len());

    for escape in [true, false] {
        let id = super::open(h.state_mut(), "image.trim").unwrap();
        h.run_steps(4);
        h.get_by_role_and_label(Role::Button, "Cancel");
        if escape {
            h.key_press(Key::Escape);
        } else {
            h.event(Event::ModifiersChanged(Modifiers::ALT));
            h.run_steps(2);
            assert!(h.query_by_label("Reset").is_none());
            h.get_by_role_and_label(Role::Button, "Cancel").click_modifiers(Modifiers::ALT);
        }
        h.run_steps(4);
        assert!(h.state().framework.dialogs.open_dialogs().iter().all(|d| d.id != id));
        let after = h.state().session.active().unwrap();
        assert_eq!(after.doc.size, size);
        assert_eq!(after.history.past_len(), steps);
    }
}

#[test]
fn gaussian_blur_still_offers_reset_with_alt() {
    let mut app = app();
    app.run("file.new", json!({"width": 48, "height": 32, "background": "white"})).unwrap();
    let mut h = harness(app);
    super::open(h.state_mut(), "filter.blur.gaussianBlur").unwrap();
    h.run_steps(4);
    h.event(Event::ModifiersChanged(Modifiers::ALT));
    h.run_steps(2);
    h.get_by_role_and_label(Role::Button, "Reset");
}
