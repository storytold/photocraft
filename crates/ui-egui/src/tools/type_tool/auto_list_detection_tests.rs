//! Preferences ▸ Type ▸ Automatic detection of Bulleted and Numbered lists while typing (#17396), typed through the
//! canvas editor one key at a time: on, "1. ", "a) ", "* " and "- " at a paragraph start become the paragraph's list
//! marker instead of text, and Enter carries the list on; off, the same keys stay text.

use photocraft_doc::LayerId;
use photocraft_doc::text::{ListStyle, Numbering};
use serde_json::json;

use super::paragraph_list_at;
use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::type_tool::commit_tests::{type_keys, type_new};

/// The app with the preference set to `on` and the Type tool in hand.
fn new_app(on: bool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("prefs.set", json!({"path": "type.autoListDetection", "value": on})).unwrap();
    app.ui.tool = crate::state::Tool::Type;
    app
}

/// A new, empty type layer being edited, in a document of its own.
fn new_layer(app: &mut PhotocraftApp) -> LayerId {
    if app.ui.text_edit.is_some() {
        super::commit(app);
    }
    app.run("file.new", json!({"width": 400, "height": 200})).unwrap();
    app.sync_views();
    type_new(app, "")
}

/// Types `s` key by key, as a person does: each character on its own, a line break as Enter.
fn type_chars(app: &mut PhotocraftApp, s: &str) {
    for c in s.chars() {
        if c == '\n' {
            testing::key(app, egui::Key::Enter, egui::Modifiers::NONE);
        } else {
            type_keys(app, &c.to_string());
        }
    }
}

/// The layer's text and the list style of each of its paragraphs.
fn paragraphs(app: &PhotocraftApp, id: LayerId) -> (String, Vec<Option<ListStyle>>) {
    let t = super::text_layer(&app.session.active().unwrap().doc, id).expect("a type layer");
    let lists = photocraft_text::layout::split_paragraphs(&t.text).into_iter().map(|p| paragraph_list_at(t, p.start)).collect();
    (t.text.clone(), lists)
}

/// How many glyphs the layer draws, and how many characters take the caret.
fn drawn(app: &mut PhotocraftApp, id: LayerId) -> (usize, usize) {
    let (l, _, _) = super::super::layout(app, id).expect("the layer lays out");
    (l.glyphs.len(), l.clusters.len())
}

#[test]
fn list_triggers_become_markers_and_enter_continues_the_list() {
    let mut app = new_app(true);
    for (typed, text, list) in [
        ("1. a\nb", "a\nb", ListStyle::numbered(Numbering::Decimal, ".")),
        ("a) x\ny", "x\ny", ListStyle::numbered(Numbering::LowerAlpha, ")")),
        ("* x\nz", "x\nz", ListStyle::bullet("*")),
        ("- x\nz", "x\nz", ListStyle::bullet("-")),
    ] {
        let id = new_layer(&mut app);
        type_chars(&mut app, typed);
        let item = Some(list);
        assert_eq!(
            paragraphs(&app, id),
            (text.to_string(), vec![item.clone(), item]),
            "{typed:?}: the marker is not text, and the next paragraph is an item too"
        );
        let (glyphs, carets) = drawn(&mut app, id);
        assert!(glyphs > carets, "{typed:?}: the markers are drawn without caret stops ({glyphs} glyphs, {carets} caret stops)");
    }
}

/// An input method can commit "1. " as one text event: it becomes a list item as typed keys do. Text ending in a
/// space that is no trigger from the paragraph start stays text.
#[test]
fn a_trigger_typed_in_one_text_event_becomes_a_list_item() {
    let mut app = new_app(true);
    let id = new_layer(&mut app);
    type_keys(&mut app, "1. ");
    assert_eq!(paragraphs(&app, id), (String::new(), vec![Some(ListStyle::numbered(Numbering::Decimal, "."))]));
    let id = new_layer(&mut app);
    type_keys(&mut app, "x 1. ");
    assert_eq!(paragraphs(&app, id), ("x 1. ".to_string(), vec![None]), "a trigger after other text stays text");
}

#[test]
fn list_triggers_stay_text_with_the_preference_off() {
    let mut app = new_app(false);
    for typed in ["1. a\nb", "a) x\ny", "* x\ny", "- x\ny"] {
        let id = new_layer(&mut app);
        type_chars(&mut app, typed);
        assert_eq!(paragraphs(&app, id), (typed.to_string(), vec![None, None]), "{typed:?}: no list, the characters stay");
    }
}

#[test]
fn a_style_chosen_at_the_caret_before_the_trigger_applies_to_the_item_text() {
    let mut app = new_app(true);
    let id = new_layer(&mut app);
    type_chars(&mut app, "1.");
    assert!(super::super::insertion_style::step_baseline_shift(&mut app, 5.0), "a pending baseline shift at the caret");
    type_chars(&mut app, " x");
    assert_eq!(paragraphs(&app, id), ("x".to_string(), vec![Some(ListStyle::numbered(Numbering::Decimal, "."))]));
    let t = super::text_layer(&app.session.active().unwrap().doc, id).expect("a type layer");
    assert!(t.char_runs().iter().all(|r| r.len == 0 || r.style.baseline_shift_pt > 4.0), "the item's text keeps the chosen shift");
}

#[test]
fn one_step_back_in_the_session_undoes_the_conversion_to_the_typed_characters() {
    let mut app = new_app(true);
    let id = new_layer(&mut app);
    type_chars(&mut app, "1. ");
    assert_eq!(paragraphs(&app, id), (String::new(), vec![Some(ListStyle::numbered(Numbering::Decimal, "."))]));
    let session = app.ui.text_edit.as_ref().expect("editing").session.clone();
    app.run("type.editStep", json!({"session": session, "direction": "back"})).unwrap();
    assert_eq!(paragraphs(&app, id), ("1. ".to_string(), vec![None]), "the list and its characters swap in one step");
}
