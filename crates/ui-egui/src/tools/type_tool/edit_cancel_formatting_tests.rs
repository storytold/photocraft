//! #28583: Cancel (⌘., Ctrl+. off the Mac) takes back everything a text edit of an existing layer
//! did, its typing and its formatting keys in any order, and nothing from before the edit.

use egui::{Key, Modifiers};
use photocraft_doc::{LayerContent, LayerId};
use serde_json::json;

use super::super::commit_tests::{edit_active, type_keys};
use crate::PhotocraftApp;
use crate::canvas::testing::key;
use crate::state::Tool;

/// The layer's text, character runs and paragraph runs, and the document's history.
fn snapshot(app: &PhotocraftApp, id: LayerId) -> (String, Vec<String>) {
    let st = app.session.active().unwrap();
    let LayerContent::Text(t) = &st.doc.layer(id).unwrap().content else { panic!("not text") };
    (format!("{:?}", (&t.text, &t.runs, &t.paragraphs)), st.history.entries())
}

fn select_all(app: &mut PhotocraftApp, n: usize) {
    let ed = app.ui.text_edit.as_mut().expect("the edit is open");
    (ed.anchor, ed.caret) = (0, n);
}

#[test]
fn cancel_takes_back_typing_and_formatting_keys_in_any_order() {
    let style = Modifiers::COMMAND | Modifiers::SHIFT;
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 200})).unwrap();
    app.sync_views();
    app.ui.tool = Tool::Type;
    let id = LayerId(app.run("type.create", json!({"text": "One two", "x": 40, "y": 100, "size": 24})).unwrap()["layer"].as_u64().unwrap());
    // An earlier edit with a formatting key, committed: Cancel must not reach it.
    edit_active(&mut app);
    key(&mut app, Key::U, style);
    super::commit(&mut app);
    let before = snapshot(&app, id);

    edit_active(&mut app);
    key(&mut app, Key::B, style);
    key(&mut app, Key::H, style | Modifiers::ALT);
    type_keys(&mut app, "abc");
    select_all(&mut app, 3);
    key(&mut app, Key::I, style);
    let edited = snapshot(&app, id);
    assert!(["abc", "faux_bold: true", "faux_italic: true"].iter().all(|s| edited.0.contains(s)), "the keys reached the text: {}", edited.0);

    key(&mut app, Key::Period, Modifiers::COMMAND);
    assert!(app.ui.text_edit.is_none(), "the edit ended");
    assert_eq!(snapshot(&app, id), before);
}
