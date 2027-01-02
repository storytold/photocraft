//! #28582: the ⇧⌘ character toggles and ⌥⇧⌘H (Hyphenate) join the type edit's one "Edit Type Layer"
//! history state, also when a toggle opens it.

use egui::{Key, Modifiers};
use photocraft_doc::TextLayer;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::tools::type_tool::commit_tests::edit_active;

fn text(app: &PhotocraftApp, id: u64) -> TextLayer {
    match &app.session.active().unwrap().doc.layer(photocraft_doc::LayerId(id)).unwrap().content {
        photocraft_doc::LayerContent::Text(t) => t.clone(),
        _ => panic!("not text"),
    }
}

/// Text, character runs and paragraph runs as one value, compared whole.
fn whole(app: &PhotocraftApp, id: u64) -> String {
    let t = text(app, id);
    format!("{:?}", (t.text, t.runs, t.paragraphs))
}

#[test]
fn toggles_and_typing_end_in_one_named_state_and_undo_steps_inside_the_session() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 100})).unwrap();
    app.sync_views();
    let id = app.run("type.create", json!({"x": 20, "y": 80, "text": "Hello world", "size": 20})).unwrap()["layer"].as_u64().unwrap();
    let entries = |app: &PhotocraftApp| app.session.active().unwrap().history.entries();
    let (before, base) = (whole(&app, id), entries(&app).len());
    edit_active(&mut app);
    let ed = app.ui.text_edit.as_mut().expect("the session starts");
    (ed.anchor, ed.caret) = (0, 5);

    let shift = Modifiers::COMMAND | Modifiers::SHIFT;
    for key in [Key::B, Key::I, Key::K, Key::U, Key::Slash] {
        testing::key(&mut app, key, shift);
    }
    let toggled = whole(&app, id);
    testing::key(&mut app, Key::H, shift | Modifiers::ALT);
    assert_ne!(whole(&app, id), toggled, "Hyphenate changed the paragraph");
    assert_eq!(entries(&app)[base..], ["Edit Type Layer"], "toggles alone share one state");

    testing::key(&mut app, Key::Z, Modifiers::COMMAND);
    assert_eq!(whole(&app, id), toggled, "Undo in the open edit takes back the last press only");
    assert!(app.ui.text_edit.is_some(), "the edit stays open");

    crate::tools::type_tool::host::type_text(&mut app, "X");
    super::commit(&mut app);
    assert_eq!(text(&app, id).text, "X world");
    assert_eq!(entries(&app)[base..], ["Edit Type Layer"], "the whole session is one state");
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(whole(&app, id), before, "one Undo takes the whole session back");
}
