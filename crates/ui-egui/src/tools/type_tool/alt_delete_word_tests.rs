//! Alt+Backspace and Alt+Delete in the active Type editor delete by word (#28594).
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use serde_json::json;

use super::{EditKind, TextEditorHost as _};
use crate::PhotocraftApp;

#[test]
fn alt_backspace_and_alt_delete_delete_a_word_and_stop_at_a_paragraph_break() {
    const TEXT: &str = "ONE TWO THREE\nFOUR FIVE SIX";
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
    let (back, forward) = (Key::Backspace, Key::Delete);
    // The measured cases: the caret before, the key, its presses, and the text with the caret after them.
    for (start, key, presses, expected) in [
        (4, forward, 1, "ONE |THREE\nFOUR FIVE SIX"),
        (5, back, 1, "ONE |WO THREE\nFOUR FIVE SIX"),
        (5, forward, 1, "ONE T|THREE\nFOUR FIVE SIX"),
        (5, forward, 2, "ONE T|\nFOUR FIVE SIX"),
        (6, back, 1, "ONE |O THREE\nFOUR FIVE SIX"),
        (7, back, 1, "ONE | THREE\nFOUR FIVE SIX"),
        (7, forward, 1, "ONE TWO|THREE\nFOUR FIVE SIX"),
        (7, back, 2, "| THREE\nFOUR FIVE SIX"),
        (8, back, 1, "ONE |THREE\nFOUR FIVE SIX"),
        (9, forward, 1, "ONE TWO T|\nFOUR FIVE SIX"),
        (13, forward, 1, "ONE TWO THREE|FOUR FIVE SIX"),
        (14, back, 1, "ONE TWO THREE|FOUR FIVE SIX"),
        (0, back, 1, "|ONE TWO THREE\nFOUR FIVE SIX"),
    ] {
        let end = super::text_layer(&h.state().session.active().unwrap().doc, layer).unwrap().text.chars().count();
        assert!(super::LayerHost::new(h.state_mut(), layer).replace(0..end, TEXT, EditKind::Pasted).is_some());
        let edit = h.state_mut().ui.text_edit.as_mut().expect("the Type editor is active");
        (edit.anchor, edit.caret) = (start, start);
        h.run_steps(2);
        for _ in 0..presses {
            h.key_press_modifiers(Modifiers::ALT, key);
            h.run_steps(2);
        }
        let mut shown = super::text_layer(&h.state().session.active().unwrap().doc, layer).unwrap().text.clone();
        let edit = h.state().ui.text_edit.as_ref().expect("the keys keep the Type editor active");
        assert_eq!(edit.anchor, edit.caret);
        shown.insert(edit.caret, '|');
        assert_eq!(shown, expected, "{key:?} x{presses} at {start}");
    }
}
