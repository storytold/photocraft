//! #17905: plain paging leaves a point-type session's caret and selection where they were.

use egui::{Key, Modifiers};
use photocraft_doc::LayerContent;
use serde_json::json;

use super::super::commit_tests::{edit_active, type_keys};
use crate::{PhotocraftApp, canvas::testing, state::Tool};

const TEXT: &str = "ABCDEFGH\nIJKLMNOP";

fn app(paragraph: bool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 400, "height": 200})).unwrap();
    let mut params = json!({"text": TEXT, "size": 48, "x": 20, "y": 80});
    if paragraph {
        params["box"] = json!([20, 20, 350, 1000]);
    }
    app.run("type.create", params).unwrap();
    app.sync_views();
    app.ui.tool = Tool::Type;
    edit_active(&mut app);
    app
}

fn select(app: &mut PhotocraftApp, anchor: usize, caret: usize) {
    let edit = app.ui.text_edit.as_mut().unwrap();
    edit.anchor = anchor;
    edit.caret = caret;
    testing::frame(app);
}

fn selection(app: &PhotocraftApp) -> (usize, usize) {
    let edit = app.ui.text_edit.as_ref().unwrap();
    (edit.anchor, edit.caret)
}

fn text(app: &PhotocraftApp) -> &str {
    let edit = app.ui.text_edit.as_ref().unwrap();
    let layer = app.session.active().unwrap().doc.layer(photocraft_doc::LayerId(edit.layer)).unwrap();
    let LayerContent::Text(text) = &layer.content else { panic!("type layer") };
    &text.text
}

#[test]
fn plain_pages_preserve_caret_forward_and_reverse_selections_and_text() {
    for key in [Key::PageUp, Key::PageDown] {
        for (anchor, caret) in [(4, 4), (2, 6), (6, 2)] {
            let mut app = app(false);
            select(&mut app, anchor, caret);
            let history = app.session.active().unwrap().history.entries();
            testing::key(&mut app, key, Modifiers::NONE);
            assert_eq!(selection(&app), (anchor, caret));
            assert_eq!(text(&app), TEXT);
            assert_eq!(app.session.active().unwrap().history.entries(), history, "paging creates no edit");
        }
    }
}

#[test]
fn typing_after_either_plain_page_still_inserts_after_d() {
    for key in [Key::PageUp, Key::PageDown] {
        let mut app = app(false);
        select(&mut app, 4, 4);
        testing::key(&mut app, key, Modifiers::NONE);
        type_keys(&mut app, "#");
        assert_eq!(text(&app), "ABCD#EFGH\nIJKLMNOP");
    }
}

#[test]
fn shift_pages_and_document_shortcuts_keep_their_navigation() {
    let (start, end) = if craft::keymap::Platform::current().is_mac() { (Key::ArrowUp, Key::ArrowDown) } else { (Key::Home, Key::End) };
    for (key, modifiers, caret, anchor) in [
        (Key::PageUp, Modifiers::SHIFT, 0, 4),
        (Key::PageDown, Modifiers::SHIFT, TEXT.chars().count(), 4),
        (start, Modifiers::COMMAND, 0, 0),
        (end, Modifiers::COMMAND, TEXT.chars().count(), TEXT.chars().count()),
    ] {
        let mut app = app(false);
        select(&mut app, 4, 4);
        testing::key(&mut app, key, modifiers);
        assert_eq!(selection(&app), (anchor, caret));
        assert_eq!(text(&app), TEXT);
    }
}

#[test]
fn paragraph_type_keeps_its_unmeasured_plain_paging() {
    for (key, caret) in [(Key::PageUp, 0), (Key::PageDown, TEXT.chars().count())] {
        let mut app = app(true);
        select(&mut app, 4, 4);
        testing::key(&mut app, key, Modifiers::NONE);
        assert_eq!(selection(&app), (caret, caret));
        assert_eq!(text(&app), TEXT);
    }
}
