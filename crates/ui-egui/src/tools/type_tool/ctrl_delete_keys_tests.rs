//! Ctrl+Backspace and Ctrl+Delete in the active Type editor (#28593).
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use serde_json::json;

use crate::PhotocraftApp;

#[test]
fn control_backspace_deletes_forward_and_control_delete_does_nothing_at_a_bare_caret() {
    const TEXT: &str = "ONE TWO\nSIX";
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 640, "height": 360})).unwrap();
    app.sync_views();
    let ctx = app.ctx().clone();
    let mut h = Harness::builder().with_size(egui::vec2(1440.0, 900.0)).with_context(ctx.clone()).with_max_steps(64).build_eframe(move |_cc| app);
    h.run_steps(4);
    h.state_mut().run("type.create", json!({"text": TEXT, "x": 50, "y": 100, "size": 48})).unwrap();
    crate::type_tool::edit_active(h.state_mut(), &ctx).unwrap();
    h.run_steps(2);
    let layer = photocraft_doc::LayerId(h.state().ui.text_edit.as_ref().unwrap().layer);
    // Each row goes on with the text the one before left.
    for (key, (anchor, caret), expected, caret_after) in [
        (Key::Delete, (5, 5), TEXT, 5),
        (Key::Backspace, (11, 11), TEXT, 11),
        (Key::Backspace, (5, 5), "ONE TO\nSIX", 5),
        (Key::Backspace, (6, 6), "ONE TOSIX", 6),
        (Key::Backspace, (1, 4), "OTOSIX", 1),
    ] {
        let edit = h.state_mut().ui.text_edit.as_mut().expect("the Type editor is active");
        (edit.anchor, edit.caret) = (anchor, caret);
        let revision = h.state().session.active().unwrap().revision;
        let before = super::text_layer(&h.state().session.active().unwrap().doc, layer).unwrap().text.clone();
        h.key_press_modifiers(Modifiers::CTRL | Modifiers::COMMAND, key);
        h.run_steps(2);
        let st = h.state().session.active().unwrap();
        assert_eq!(super::text_layer(&st.doc, layer).unwrap().text, expected, "{key:?} at {anchor}..{caret}");
        assert_eq!(st.revision == revision, before == expected, "only a change of the text is an edit: {key:?} at {anchor}..{caret}");
        let edit = h.state().ui.text_edit.as_ref().expect("the keys keep the Type editor active");
        assert_eq!((edit.anchor, edit.caret), (caret_after, caret_after), "{key:?} at {anchor}..{caret}");
    }
}
