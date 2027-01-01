//! Type › Convert to Paragraph Text / Convert to Point Text while the Type tool is editing: both are
//! greyed, and so refuse to run from the menu, while the other Type entries stay enabled (#18339).
//! The whole module is native-only: its app fixture does not build for wasm32, and gating the
//! module (not each item) leaves no unused import or constant in a wasm32 test build.
#![cfg(not(target_arch = "wasm32"))]

use serde_json::json;

use super::*;

/// The two commands the editing session greys.
const CONVERT: [&str; 2] = ["type.convertToParagraphText", "type.convertToPointText"];

/// The Type entries that stay enabled while editing, measured on the reference application.
const STAYS: [&str; 4] = ["type.createWorkPath", "type.convertToShape", "type.rasterizeTypeLayer", "type.warpText"];

/// An app with one point type layer, the Type tool picked, and no editing session open.
fn app_with_point_type() -> (Box<PhotocraftApp>, u64) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 100})).unwrap();
    let layer =
        app.run("type.create", json!({"text": "Hello", "size": 24, "x": 10, "y": 60})).unwrap()["layer"].as_u64().expect("type.create returns the new layer");
    app.ui.tool = crate::state::Tool::Type;
    (app, layer)
}

/// The editing session the Type tool holds while the caret is in `layer`, with "Hel" selected.
fn editing(layer: u64) -> crate::state::TextEdit {
    crate::state::TextEdit {
        layer,
        document: None,
        caret: 3,
        anchor: 0,
        session: "convert-greyed".into(),
        created: false,
        mask: false,
        mask_start_mode: None,
        vertical_mask: false,
    }
}

#[test]
fn both_convert_commands_are_greyed_while_a_type_layer_is_edited_and_enabled_again_after() {
    let (mut app, layer) = app_with_point_type();

    // Point text: Convert to Paragraph Text is the live one, and it is enabled before the edit opens.
    assert!(is_enabled(&app, "type.convertToParagraphText"), "point text offers Convert to Paragraph Text with no edit open");

    app.ui.text_edit = Some(editing(layer));
    for id in CONVERT {
        assert!(!is_enabled(&app, id), "{id} is greyed while the type layer is being edited");
    }
    for id in STAYS {
        assert!(is_enabled(&app, id), "{id} stays enabled while editing");
    }

    // Committing or cancelling the edit closes the session; the commands are judged by layer kind
    // again, exactly as before it opened.
    app.ui.text_edit = None;
    assert!(is_enabled(&app, "type.convertToParagraphText"), "the edit closed: Convert to Paragraph Text is enabled again");
}

/// eliets2 on #18709: the point-text fixture already greys Convert to Point Text by layer kind, so
/// that half of the rule is checked on paragraph text, where Convert to Point Text is the live one.
#[test]
fn convert_to_point_text_is_greyed_while_paragraph_text_is_edited() {
    let (mut app, layer) = app_with_point_type();
    app.run("type.convertToParagraphText", json!({})).unwrap();
    assert!(is_enabled(&app, "type.convertToPointText"), "paragraph text offers Convert to Point Text with no edit open");

    app.ui.text_edit = Some(editing(layer));
    assert!(!is_enabled(&app, "type.convertToPointText"), "Convert to Point Text is greyed while the paragraph text is edited");

    app.ui.text_edit = None;
    assert!(is_enabled(&app, "type.convertToPointText"), "the edit closed: Convert to Point Text is enabled again");
}

/// eliets2 on #18710: an edit left open in one document does not grey the commands in another
/// document, where nothing is being edited.
#[test]
fn an_edit_open_in_another_document_greys_nothing_here() {
    let (mut app, layer) = app_with_point_type();
    let first = app.session.active().map(|st| st.doc.id.0).expect("a document");
    app.ui.text_edit = Some(crate::state::TextEdit { document: Some(first), ..editing(layer) });
    assert!(!is_enabled(&app, "type.convertToParagraphText"), "greyed in the document being edited");

    // A second document with its own point type layer, active now; the edit stays in the first.
    app.run("file.new", json!({"width": 200, "height": 100})).unwrap();
    app.run("type.create", json!({"text": "World", "size": 24, "x": 10, "y": 60})).unwrap();
    assert_ne!(app.session.active().map(|st| st.doc.id.0), Some(first), "the new document is active");
    assert!(is_enabled(&app, "type.convertToParagraphText"), "no edit in this document: Convert to Paragraph Text is enabled");
}

/// The rule reads the editing session, not the tool: the caret can be in a type layer while another
/// document is active, and an edit left open must not grey the commands in a document that has none.
#[test]
fn the_greying_follows_the_editing_session_and_not_the_picked_tool() {
    let (mut app, layer) = app_with_point_type();

    // The Type tool alone, with no session, greys nothing.
    assert!(is_enabled(&app, "type.convertToParagraphText"), "the Type tool without an editing session greys nothing");

    // A session on another tool still greys them: leaving the Type tool does not close the edit by
    // itself (the frame commits it), so the state that matters is the session.
    app.ui.text_edit = Some(editing(layer));
    app.ui.tool = crate::state::Tool::Move;
    for id in CONVERT {
        assert!(!is_enabled(&app, id), "{id} is greyed by the open session, whichever tool is picked");
    }
}
