//! Alt+Backspace and Alt+Delete in the active Type editor delete by word (#28594).
use egui::{Key, Modifiers};
use serde_json::json;

use super::{EditKind, TextEditorHost as _};
use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::tools::type_tool::commit_tests::edit_active;

#[test]
fn alt_backspace_and_alt_delete_delete_a_word_and_stop_at_a_paragraph_break() {
    const TEXT: &str = "ONE TWO THREE\nFOUR FIVE SIX";
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 640, "height": 360})).unwrap();
    app.sync_views();
    app.run("type.create", json!({"text": TEXT, "x": 50, "y": 100, "size": 48})).unwrap();
    edit_active(&mut app);
    let layer = photocraft_doc::LayerId(app.ui.text_edit.as_ref().unwrap().layer);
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
        let end = super::text_layer(&app.session.active().unwrap().doc, layer).unwrap().text.chars().count();
        assert!(super::LayerHost::new(&mut app, layer).replace(0..end, TEXT, EditKind::Pasted).is_some());
        let edit = app.ui.text_edit.as_mut().expect("the Type editor is active");
        (edit.anchor, edit.caret) = (start, start);
        for _ in 0..presses {
            testing::key(&mut app, key, Modifiers::ALT);
        }
        let mut shown = super::text_layer(&app.session.active().unwrap().doc, layer).unwrap().text.clone();
        let edit = app.ui.text_edit.as_ref().expect("the keys keep the Type editor active");
        assert_eq!(edit.anchor, edit.caret);
        shown.insert(edit.caret, '|');
        assert_eq!(shown, expected, "{key:?} x{presses} at {start}");
    }
}
