//! Ctrl+Backspace and Ctrl+Delete in the active Type editor (#28593).
use egui::{Key, Modifiers};
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::tools::type_tool::commit_tests::edit_active;

#[test]
fn control_backspace_deletes_forward_and_control_delete_does_nothing_at_a_bare_caret() {
    const TEXT: &str = "ONE TWO\nSIX";
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 640, "height": 360})).unwrap();
    app.sync_views();
    app.run("type.create", json!({"text": TEXT, "x": 50, "y": 100, "size": 48})).unwrap();
    edit_active(&mut app);
    let layer = photocraft_doc::LayerId(app.ui.text_edit.as_ref().unwrap().layer);
    // Each row goes on with the text the one before left.
    for (key, (anchor, caret), expected, caret_after) in [
        (Key::Delete, (5, 5), TEXT, 5),
        (Key::Backspace, (11, 11), TEXT, 11),
        (Key::Backspace, (5, 5), "ONE TO\nSIX", 5),
        (Key::Backspace, (6, 6), "ONE TOSIX", 6),
        (Key::Backspace, (1, 4), "OTOSIX", 1),
    ] {
        let edit = app.ui.text_edit.as_mut().expect("the Type editor is active");
        (edit.anchor, edit.caret) = (anchor, caret);
        let revision = app.session.active().unwrap().revision;
        let before = super::text_layer(&app.session.active().unwrap().doc, layer).unwrap().text.clone();
        testing::key(&mut app, key, Modifiers::CTRL | Modifiers::COMMAND);
        let st = app.session.active().unwrap();
        assert_eq!(super::text_layer(&st.doc, layer).unwrap().text, expected, "{key:?} at {anchor}..{caret}");
        assert_eq!(st.revision == revision, before == expected, "only a change of the text is an edit: {key:?} at {anchor}..{caret}");
        let edit = app.ui.text_edit.as_ref().expect("the keys keep the Type editor active");
        assert_eq!((edit.anchor, edit.caret), (caret_after, caret_after), "{key:?} at {anchor}..{caret}");
    }
}
