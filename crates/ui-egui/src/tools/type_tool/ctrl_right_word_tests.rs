//! Ctrl+Right in the active Type editor moves to the next word's start.
use egui::{Key, Modifiers};
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::tools::type_tool::commit_tests::edit_active;

#[test]
fn control_right_and_shift_right_reach_the_next_word_start() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 640, "height": 360})).unwrap();
    app.sync_views();
    app.run("type.create", json!({"text": "ONE TWO THREE\nFOUR FIVE SIX", "x": 50, "y": 100, "size": 48})).unwrap();
    edit_active(&mut app);
    let control = Modifiers::CTRL | Modifiers::COMMAND;
    for (start, key, extend, expected) in [
        (5, Key::ArrowRight, false, (8, 8)),
        (8, Key::ArrowRight, false, (13, 13)),
        (5, Key::ArrowRight, true, (5, 8)),
        (5, Key::ArrowLeft, false, (4, 4)),
        (4, Key::ArrowLeft, false, (0, 0)),
        (5, Key::ArrowLeft, true, (5, 4)),
    ] {
        let edit = app.ui.text_edit.as_mut().expect("the Type editor is active");
        (edit.anchor, edit.caret) = (start, start);
        let modifiers = if extend { control | Modifiers::SHIFT } else { control };
        testing::key(&mut app, key, modifiers);
        let edit = app.ui.text_edit.as_ref().expect("navigation keeps the Type editor active");
        assert_eq!((edit.anchor, edit.caret), expected, "{key:?} at {start}, extend {extend}");
    }
}

#[test]
fn word_start_prefers_only_single_spaces_between_plain_words() {
    use super::next_word_start;

    assert_eq!(next_word_start("CAFÉ ÉTÉ", 2), Some(5));
    assert_eq!(next_word_start("ONE TWO  THREE", 5), None);
    assert_eq!(next_word_start("ONE T-WO THREE", 6), None);
    assert_eq!(next_word_start("ONE TWO\nTHREE", 5), None);
}
