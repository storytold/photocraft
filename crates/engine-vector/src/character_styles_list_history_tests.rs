//! #27593: editing the Character Styles list (New, Duplicate, Rename, Delete, and Style Options of
//! a style no text uses) adds no history state, as in the reference application.

use photocraft_doc::text::CharStyle;
use photocraft_doc::{LayerContent, LayerId, TextLayer};
use serde_json::{Value, json};

use crate::Session;

/// The coalesce key the Type tool gives every command of one text edit.
const TEXT_EDIT: &str = "type-1";

/// A document with the type layer "Hello world" (12 pt), and an unused style "Loose" (20 pt).
fn session() -> (Session, u64, u64) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 300, "height": 120, "background": "transparent"})).unwrap();
    let layer = s.execute("type.create", json!({"x": 10, "y": 50, "text": "Hello world", "size": 12})).unwrap()["layer"].as_u64().unwrap();
    let style = s.execute("type.characterStyle.new", json!({"name": "Loose", "attrs": {"size": 20}, "fromSelection": false})).unwrap()["id"].as_u64().unwrap();
    (s, layer, style)
}

fn states(s: &Session) -> usize {
    s.active().unwrap().history.past_len()
}

fn text(s: &Session, layer: u64) -> TextLayer {
    match &s.active().unwrap().doc.layer(LayerId(layer)).unwrap().content {
        LayerContent::Text(t) => t.clone(),
        other => panic!("not type: {other:?}"),
    }
}

fn first_run(s: &Session, layer: u64) -> CharStyle {
    text(s, layer).char_runs()[0].style.clone()
}

fn names(s: &Session) -> Vec<String> {
    s.active().unwrap().doc.text_styles.character.iter().map(|d| d.name.clone()).collect()
}

/// The commands that only change the list, for style `id`; Delete is last, as it takes `id` away.
fn list_edits(id: u64) -> [(&'static str, Value); 5] {
    [
        ("type.characterStyle.new", json!({})),
        ("type.characterStyle.duplicate", json!({"id": id})),
        ("type.characterStyle.rename", json!({"id": id, "name": "Renamed"})),
        ("type.characterStyle.set", json!({"id": id, "attrs": {"size": 33}})),
        ("type.characterStyle.delete", json!({"id": id})),
    ]
}

/// Whether every style a run of `layer` refers to is in the document's list.
fn references_are_listed(s: &Session, layer: u64) -> bool {
    let styles = &s.active().unwrap().doc.text_styles;
    text(s, layer).char_runs().iter().all(|r| r.style.style_sheet.is_none_or(|id| styles.char_style(id).is_some()))
}

#[test]
fn editing_the_style_list_adds_no_history_state() {
    let (mut s, _, style) = session();
    let before = states(&s);
    for (cmd, params) in list_edits(style) {
        let list = s.active().unwrap().doc.text_styles.clone();
        s.execute(cmd, params).unwrap();
        assert_ne!(s.active().unwrap().doc.text_styles, list, "{cmd} changed the list");
        assert_eq!(states(&s), before, "{cmd} added a history state");
    }
    assert_eq!(names(&s), ["Loose copy", "Character Style 1"], "the duplicate and the new style are left");
}

#[test]
fn changing_a_style_text_uses_adds_one_state_and_undo_restores_style_and_text() {
    let (mut s, layer, style) = session();
    s.execute("type.characterStyle.apply", json!({"id": style, "layer": layer})).unwrap();
    let before = states(&s);
    s.execute("type.characterStyle.set", json!({"id": style, "attrs": {"size": 40}})).unwrap();
    assert_eq!(states(&s), before + 1);
    assert_eq!(first_run(&s, layer).size_pt, 40.0);
    assert!(s.undo());
    assert_eq!(first_run(&s, layer).size_pt, 20.0);
    assert_eq!(s.active().unwrap().doc.text_styles.char_style(style as u32).unwrap().attrs["size_pt"], json!(20.0));
}

#[test]
fn deleting_a_style_text_uses_adds_no_state_and_the_text_keeps_its_look() {
    let (mut s, layer, style) = session();
    s.execute("type.characterStyle.apply", json!({"id": style, "layer": layer})).unwrap();
    let (before, run) = (states(&s), first_run(&s, layer));
    assert_eq!((run.size_pt, run.style_sheet), (20.0, Some(style as u32)));
    let pixels = |s: &Session| {
        let surface = s.active().unwrap().doc.layer(LayerId(layer)).unwrap().surface().unwrap().clone();
        (surface.content_bounds(), surface.read_region(surface.content_bounds()))
    };
    let shown = pixels(&s);
    let r = s.execute("type.characterStyle.delete", json!({"id": style})).unwrap();
    assert_eq!(r["layers"], 1, "the text let go of the style");
    assert_eq!(states(&s), before, "no history state");
    assert_eq!(first_run(&s, layer), CharStyle { style_sheet: None, ..run });
    assert!(pixels(&s) == shown, "the same pixels");
}

/// Text in a font that isn't installed shows the pixels of its file; drawn again it would show
/// another font. Its type data is still written anew, without the deleted style.
#[test]
fn deleting_a_style_keeps_the_pixels_of_text_in_a_font_that_is_not_installed() {
    let (mut s, layer, style) = session();
    let old_data = std::sync::Arc::new(vec![1, 2, 3]);
    s.edit("From a file", |doc, _| {
        let fmt = doc.pixel_format();
        let Some(LayerContent::Text(t)) = doc.layer_mut(LayerId(layer)).map(|l| &mut l.content) else { panic!("a type layer") };
        let font = CharStyle { font_family: "No Such Font 27593".into(), size_pt: 20.0, style_sheet: Some(style as u32), ..Default::default() };
        t.runs = vec![photocraft_doc::text::TextRun { len: t.text.len(), style: font }];
        t.sync_summary();
        let mut pixels = photocraft_raster::Surface::new(fmt);
        pixels.fill_rect(photocraft_geom::Rect::new(10, 20, 90, 60), &photocraft_raster::from_rgba(&fmt, [0.4, 0.2, 0.6, 1.0]));
        (t.cache, t.cache_from_file, t.psd_raw) = (Some(pixels), Some(true), Some(old_data.clone()));
        Ok(())
    })
    .unwrap();
    let before = text(&s, layer);
    s.execute("type.characterStyle.delete", json!({"id": style})).unwrap();
    let after = text(&s, layer);
    assert_eq!(after.runs[0].style, CharStyle { style_sheet: None, ..before.runs[0].style.clone() });
    assert!(after.cache == before.cache, "the same pixels");
    assert_eq!(after.cache_from_file, Some(true), "still the pixels of the file");
    assert!(after.psd_raw.is_some_and(|data| data != old_data), "the type data is new");
}

#[test]
fn every_list_edit_marks_a_saved_document_as_changed() {
    let (mut s, _, style) = session();
    for (cmd, params) in list_edits(style) {
        let st = s.active_mut().unwrap();
        st.saved_revision = st.revision;
        assert!(!s.active().unwrap().is_dirty());
        s.execute(cmd, params).unwrap();
        assert!(s.active().unwrap().is_dirty(), "{cmd}: closing the document must ask to save");
    }
}

#[test]
fn redo_states_survive_every_list_edit() {
    let (mut s, layer, style) = session();
    s.execute("type.setStyle", json!({"layer": layer, "size": 50})).unwrap();
    assert!(s.undo());
    for (cmd, params) in list_edits(style) {
        s.execute(cmd, params).unwrap();
        assert!(s.active().unwrap().history.can_redo(), "{cmd} dropped the redo state");
    }
    assert!(s.redo());
    assert_eq!(first_run(&s, layer).size_pt, 50.0);
}

/// Any command accepts a coalesce key. Only the key of a text edit makes a list edit part of a state.
#[test]
fn a_list_edit_with_a_key_of_a_script_adds_no_state_and_keeps_redo() {
    let (mut s, layer, style) = session();
    s.execute("type.setStyle", json!({"layer": layer, "size": 50})).unwrap();
    assert!(s.undo());
    let before = states(&s);
    for (cmd, mut params) in list_edits(style) {
        params["coalesce"] = json!("batch");
        s.execute(cmd, params).unwrap();
        assert_eq!(states(&s), before, "{cmd} added a history state");
        assert!(s.active().unwrap().history.can_redo(), "{cmd} dropped the redo state");
    }
}

#[test]
fn undo_and_redo_around_a_delete_never_leave_text_with_a_missing_style() {
    let (mut s, layer, style) = session();
    s.execute("type.characterStyle.apply", json!({"id": style, "layer": layer})).unwrap();
    s.execute("type.setStyle", json!({"layer": layer, "tracking": 100})).unwrap();
    let steps = states(&s);
    // Deleted at the latest state and, after stepping back over the later step, at an earlier one.
    for back in [0, 1] {
        for _ in 0..back {
            assert!(s.undo());
        }
        if s.active().unwrap().doc.text_styles.char_style(style as u32).is_some() {
            s.execute("type.characterStyle.delete", json!({"id": style})).unwrap();
        }
        while s.undo() {
            // The first states are from before the type layer.
            if s.active().unwrap().doc.layer(LayerId(layer)).is_some() {
                assert!(references_are_listed(&s, layer), "back to state {}", states(&s));
            }
        }
        while s.redo() {
            if s.active().unwrap().doc.layer(LayerId(layer)).is_some() {
                assert!(references_are_listed(&s, layer), "forward to state {}", states(&s));
            }
        }
        assert_eq!(states(&s), steps, "every state is still there");
    }
}

#[test]
fn a_new_style_applied_to_text_adds_one_state() {
    let (mut s, layer, _) = session();
    let before = states(&s);
    let r = s.execute("type.characterStyle.new", json!({"layer": layer, "attrs": {"size": 30}, "apply": true})).unwrap();
    assert_eq!(states(&s), before + 1);
    assert_eq!(first_run(&s, layer).style_sheet, r["id"].as_u64().map(|id| id as u32));
    assert!(s.undo());
    assert_eq!((first_run(&s, layer).size_pt, first_run(&s, layer).style_sheet), (12.0, None));
}

#[test]
fn a_new_style_in_a_text_edit_is_part_of_the_edits_state() {
    // After something was typed, and as the first thing the edit does.
    for typed_before in [true, false] {
        let (mut s, layer, _) = session();
        let (before, list) = (states(&s), names(&s));
        let typed = json!({"layer": layer, "replace": {"start": 0, "end": 0, "text": "a"}, "coalesce": TEXT_EDIT});
        if typed_before {
            s.execute("type.edit", typed.clone()).unwrap();
        }
        s.execute("type.characterStyle.new", json!({"layer": layer, "range": [0, 3], "coalesce": TEXT_EDIT})).unwrap();
        s.execute("type.edit", typed).unwrap();
        assert_eq!(states(&s), before + 1, "one state for the whole edit");
        assert!(s.undo());
        assert_eq!(text(&s, layer).text, "Hello world");
        assert_eq!(names(&s), list, "the style went with the edit");
    }
}

/// The panel runs these without the edit's key. Typing after one still joins the edit's state, so
/// Cancel, which takes that one state back, restores the text from before the edit.
#[test]
fn a_list_edit_in_a_text_edit_leaves_the_edit_one_state_to_cancel() {
    let edits = list_edits(0).map(|(cmd, _)| cmd);
    for cmd in edits.into_iter().filter(|cmd| *cmd != "type.characterStyle.new") {
        let (mut s, layer, style) = session();
        let before = states(&s);
        let replace = |start: u64, text: &str| json!({"layer": layer, "replace": {"start": start, "end": start, "text": text}, "coalesce": TEXT_EDIT});
        s.execute("type.edit", replace(0, "a")).unwrap();
        let params = list_edits(style).into_iter().find(|(c, _)| *c == cmd).unwrap().1;
        s.execute(cmd, params).unwrap();
        assert_eq!(s.active().unwrap().coalesce.as_deref(), Some(TEXT_EDIT), "{cmd}: the edit's state is still open");
        s.execute("type.edit", replace(1, "b")).unwrap();
        assert_eq!(states(&s), before + 1, "{cmd}: one state for the whole edit");
        assert_eq!(text(&s, layer).text, "abHello world");
        assert!(s.undo());
        assert_eq!(text(&s, layer).text, "Hello world", "{cmd}");
    }
}

/// Undo Typing restores a whole document, so it must not reach back over a list edit: that would
/// bring the old list back while the journal (an Actions recording) still holds the edit.
#[test]
fn undo_typing_does_not_cross_a_list_edit() {
    for cmd in ["type.characterStyle.rename", "type.characterStyle.delete"] {
        let (mut s, layer, style) = session();
        let replace = |start: u64, text: &str| json!({"layer": layer, "replace": {"start": start, "end": start, "text": text}, "coalesce": TEXT_EDIT});
        s.execute("type.edit", replace(0, "a")).unwrap();
        s.execute("type.edit", replace(1, "b")).unwrap();
        let steps = |s: &Session| s.active().unwrap().type_steps.available(TEXT_EDIT, s.active().unwrap().coalesce.as_deref());
        assert_eq!(steps(&s).0, 1, "{cmd}: a step before the list edit (the first change starts the state)");
        let params = list_edits(style).into_iter().find(|(c, _)| *c == cmd).unwrap().1;
        s.execute(cmd, params).unwrap();
        let list = names(&s);
        assert_eq!(steps(&s), (0, 0), "{cmd}: nothing to step back to");
        let r = s.execute("type.editStep", json!({"session": TEXT_EDIT, "direction": "back"})).unwrap();
        assert_eq!(r["stepped"], json!(false), "{cmd}");
        assert_eq!(names(&s), list, "{cmd}: the list edit stays");
        assert!(s.journal.iter().any(|(id, _)| id == cmd), "{cmd}: the journal keeps the edit as the document does");
        // Typing on starts the steps again.
        s.execute("type.edit", replace(2, "c")).unwrap();
        assert_eq!(steps(&s).0, 1, "{cmd}");
        assert_eq!(s.active().unwrap().coalesce.as_deref(), Some(TEXT_EDIT), "{cmd}");
    }
}

/// Not measured for a paragraph style no text uses, so both keep their state (#31560 is about the rest of the list).
#[test]
fn changing_or_deleting_an_unused_paragraph_style_still_adds_a_state() {
    let (mut s, _, _) = session();
    let id = s.execute("type.paragraphStyle.new", json!({"fromSelection": false, "attrs": {"align": "center"}})).unwrap()["id"].as_u64().unwrap();
    for (cmd, params) in [("type.paragraphStyle.set", json!({"id": id, "attrs": {"size": 33}})), ("type.paragraphStyle.delete", json!({"id": id}))] {
        let before = states(&s);
        s.execute(cmd, params).unwrap();
        assert_eq!(states(&s), before + 1, "{cmd}");
    }
}
