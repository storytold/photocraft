//! ⇧⌘L/C/R/J/F while text is edited (#28586).

use egui::{Key, Modifiers};
use photocraft_doc::LayerId;
use photocraft_doc::text::TextAlign;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::tools::type_tool::commit_tests::edit_active;

/// Each key aligns every paragraph wherever the caret or selection is, a second press keeps it, and
/// the application's commands on the same keys (Auto Tone, Copy Merged, Lens Correction, Layer Via Cut, Fade) stay out.
#[test]
fn alignment_keys_set_every_paragraph_and_no_application_command_runs() -> Result<(), String> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 320, "height": 200}))?;
    app.sync_views();
    // The line break at the end adds a third, empty paragraph.
    let id = app.run("type.create", json!({"text": "One Two\nFour\n", "x": 100, "y": 50, "size": 24}))?["layer"].as_u64().ok_or("a layer")?;
    edit_active(&mut app);
    let states = app.session.active().ok_or("a document")?.history.entries().len();
    let layers = app.session.active().ok_or("a document")?.doc.layers.len();
    let aligns = |app: &PhotocraftApp| {
        let doc = &app.session.active().expect("a document").doc;
        let text = super::text_layer(doc, LayerId(id)).expect("the type layer stays editable text");
        text.paragraph_runs().iter().map(|run| run.style.align).collect::<Vec<_>>()
    };
    for (key, align, (anchor, caret)) in [
        (Key::C, TextAlign::Center, (2, 2)),
        (Key::R, TextAlign::Right, (10, 10)),
        (Key::J, TextAlign::JustifyLeft, (0, 3)),
        (Key::F, TextAlign::JustifyAll, (0, 13)),
        (Key::L, TextAlign::Left, (13, 13)),
    ] {
        let edit = app.ui.text_edit.as_mut().ok_or("the edit is open")?;
        (edit.anchor, edit.caret) = (anchor, caret);
        for press in 1..=2 {
            testing::key(&mut app, key, Modifiers::COMMAND | Modifiers::SHIFT);
            let found = aligns(&app);
            assert!(!found.is_empty() && found.iter().all(|a| *a == align), "press {press} of {key:?}: {found:?}");
        }
        let edit = app.ui.text_edit.as_ref().ok_or("the key keeps the edit open")?;
        assert_eq!((edit.anchor, edit.caret), (anchor, caret), "{key:?} keeps the selection");
        assert!(!app.dialog_open(), "{key:?} opens no dialog");
    }
    let doc = app.session.active().ok_or("a document")?;
    assert_eq!(doc.history.entries().len(), states + 1, "the keys share the edit's one history state");
    assert_eq!(doc.doc.layers.len(), layers);
    Ok(())
}
