//! #31560: New, Duplicate and Rename of a paragraph style add no history state, and deleting one that
//! text uses adds the state the reference application adds.

use photocraft_doc::text::ParagraphStyle;
use photocraft_doc::{LayerContent, LayerId, TextLayer};
use serde_json::json;

use crate::Session;

/// The coalesce key the Type tool gives every command of one text edit.
const TEXT_EDIT: &str = "type-1";

/// A document with the type layer "Hello world" in the centered paragraph style "Head".
fn session() -> (Session, u64, u64) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 300, "height": 120, "background": "transparent"})).unwrap();
    let layer = s.execute("type.create", json!({"x": 10, "y": 50, "text": "Hello world", "size": 12})).unwrap()["layer"].as_u64().unwrap();
    let head = json!({"name": "Head", "attrs": {"align": "center", "size": 20}, "fromSelection": false});
    let style = s.execute("type.paragraphStyle.new", head).unwrap()["id"].as_u64().unwrap();
    s.execute("type.paragraphStyle.apply", json!({"id": style, "layer": layer})).unwrap();
    (s, layer, style)
}

fn entries(s: &Session) -> Vec<String> {
    s.active().unwrap().history.entries()
}

fn text(s: &Session, layer: u64) -> Option<TextLayer> {
    match &s.active().unwrap().doc.layer(LayerId(layer))?.content {
        LayerContent::Text(t) => Some(t.clone()),
        other => panic!("not type: {other:?}"),
    }
}

fn listed(s: &Session, style: u64) -> bool {
    s.active().unwrap().doc.text_styles.para_style(style as u32).is_some()
}

#[test]
fn new_duplicate_and_rename_change_the_document_without_a_state_and_keep_redo() {
    let (mut s, layer, style) = session();
    s.execute("type.setStyle", json!({"layer": layer, "size": 50})).unwrap();
    assert!(s.undo());
    let before = entries(&s);
    for (cmd, params) in [
        ("type.paragraphStyle.new", json!({"layer": layer})),
        ("type.paragraphStyle.duplicate", json!({"id": style})),
        ("type.paragraphStyle.rename", json!({"id": style, "name": "Renamed"})),
    ] {
        let st = s.active_mut().unwrap();
        st.saved_revision = st.revision;
        let list = st.doc.text_styles.clone();
        s.execute(cmd, params).unwrap();
        let st = s.active().unwrap();
        assert_ne!(st.doc.text_styles, list, "{cmd} changed the list");
        assert_eq!(entries(&s), before, "{cmd} added a history state");
        assert!(st.is_dirty(), "{cmd}: closing the document must ask to save");
        assert!(st.history.can_redo(), "{cmd} dropped the redo state");
    }
    // With `apply` it changes text, which is a step.
    s.execute("type.paragraphStyle.new", json!({"layer": layer, "attrs": {"align": "right"}, "apply": true})).unwrap();
    assert_eq!(entries(&s).len(), before.len() + 1);
}

#[test]
fn deleting_a_style_in_use_adds_one_state_and_undo_does_not_bring_it_back() {
    let (mut s, layer, style) = session();
    // Text in a font that isn't installed shows the pixels of its file: drawn again it would look different.
    s.edit("From a file", |doc, _| {
        let fmt = doc.pixel_format();
        let Some(LayerContent::Text(t)) = doc.layer_mut(LayerId(layer)).map(|l| &mut l.content) else { panic!("a type layer") };
        t.runs.iter_mut().for_each(|r| r.style.font_family = "No Such Font 31560".into());
        let mut pixels = photocraft_raster::Surface::new(fmt);
        pixels.fill_rect(photocraft_geom::Rect::new(10, 20, 90, 60), &photocraft_raster::from_rgba(&fmt, [0.4, 0.2, 0.6, 1.0]));
        (t.cache, t.cache_from_file) = (Some(pixels), Some(true));
        Ok(())
    })
    .unwrap();
    let (mut names, shown) = (entries(&s), text(&s, layer).unwrap());
    assert_eq!(shown.paragraphs[0].style.style_sheet, Some(style as u32));
    let same_look = |s: &Session| {
        let now = text(s, layer).unwrap();
        assert_eq!(now.paragraphs[0].style, ParagraphStyle { style_sheet: None, ..shown.paragraphs[0].style.clone() });
        assert_eq!(now.runs, shown.runs);
        assert!(now.cache == shown.cache, "the same pixels");
        assert!(!listed(s, style));
    };

    s.execute("type.paragraphStyle.delete", json!({"id": style})).unwrap();
    names.push("Apply named Paragraph Style".into());
    assert_eq!(entries(&s), names);
    same_look(&s);
    assert!(s.undo());
    same_look(&s);

    // Every other state, back and forward, has the styles its text refers to.
    let whole = |s: &Session| text(s, layer).is_none_or(|t| t.paragraphs.iter().all(|r| r.style.style_sheet.is_none_or(|id| listed(s, id.into()))));
    while s.undo() {
        assert!(whole(&s), "back");
    }
    while s.redo() {
        assert!(whole(&s), "forward");
    }
    same_look(&s);
}

/// The panel's Delete carries no key. The edit's key stays on the state it adds, which is how the Type tool's Cancel
/// finds the edit's states.
#[test]
fn a_text_edit_goes_on_through_new_and_delete() {
    let (mut s, layer, style) = session();
    let before = entries(&s).len();
    let typed = |at: u64| json!({"layer": layer, "replace": {"start": at, "end": at, "text": "a"}, "coalesce": TEXT_EDIT});
    s.execute("type.edit", typed(0)).unwrap();
    s.execute("type.paragraphStyle.new", json!({"name": "In edit", "layer": layer, "range": [0, 3], "coalesce": TEXT_EDIT})).unwrap();
    s.execute("type.edit", typed(1)).unwrap();
    assert_eq!(entries(&s).len(), before + 1, "New is part of the edit's state");
    s.execute("type.paragraphStyle.delete", json!({"id": style})).unwrap();
    assert_eq!(s.active().unwrap().coalesce.as_deref(), Some(TEXT_EDIT));
    s.execute("type.edit", typed(2)).unwrap();
    assert_eq!(entries(&s).len(), before + 2);
    assert!(s.undo() && s.undo());
    assert_eq!(text(&s, layer).unwrap().text, "Hello world");
    assert!(listed(&s, style));
    assert!(!s.active().unwrap().doc.text_styles.paragraph.iter().any(|d| d.name == "In edit"), "the new style went with the edit");
}
