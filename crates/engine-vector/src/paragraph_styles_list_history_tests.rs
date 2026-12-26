//! #31560: New, Duplicate and Rename of a paragraph style add no history state, and deleting one that
//! text uses adds the state the reference application adds.

use photocraft_doc::text::ParagraphStyle;
use photocraft_doc::{LayerContent, LayerId, TextLayer};
use serde_json::json;

use crate::Session;
use crate::actions_cmds::{Action, ActionStep, ActionsExt};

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
    listed_in(&s.active().unwrap().doc, style)
}

fn listed_in(doc: &photocraft_doc::Document, style: u64) -> bool {
    doc.text_styles.para_style(style as u32).is_some()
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

#[test]
fn taking_back_the_delete_of_a_style_in_use_brings_the_style_and_its_text_back() {
    let (mut s, layer, style) = session();
    let (names, doc) = (entries(&s), s.active().unwrap().doc.clone());
    s.execute("type.paragraphStyle.delete", json!({"id": style})).unwrap();
    assert!(s.rollback());
    assert!(listed(&s, style), "the style is listed again");
    assert_eq!(s.active().unwrap().doc.as_ref(), doc.as_ref(), "the document as it was before the delete");
    assert_eq!(text(&s, layer).unwrap().paragraphs[0].style.style_sheet, Some(style as u32));
    assert_eq!(entries(&s), names, "the delete's state is gone");
}

#[test]
fn an_action_that_starts_with_a_list_edit_takes_it_back_with_its_one_state() {
    for command in
        [("type.paragraphStyle.rename", json!({"name": "Renamed"})), ("type.paragraphStyle.duplicate", json!({})), ("type.paragraphStyle.new", json!({}))]
    {
        let (mut s, layer, style) = session();
        s.execute("actions.setHistory", json!({"singleState": true})).unwrap();
        let (cmd, mut params) = command;
        if cmd != "type.paragraphStyle.new" {
            params["id"] = json!(style);
        }
        let steps = [ActionStep::new(cmd, params), ActionStep::new("type.setStyle", json!({"layer": layer, "size": 50}))];
        s.actions_mut().list.push(Action::new("List first", steps.into())).unwrap();
        let (list, rows) = (s.active().unwrap().doc.text_styles.clone(), entries(&s));
        let played = s.execute("actions.play", json!({"action": "List first"})).unwrap();
        assert!(played.get("failed").is_none(), "{played}");
        assert_ne!(s.active().unwrap().doc.text_styles, list, "{cmd} changed the list");
        assert_eq!(entries(&s).len(), rows.len() + 1, "{cmd}: one state for the action");
        assert!(s.undo());
        assert_eq!(s.active().unwrap().doc.text_styles, list, "{cmd}: Undo takes the list edit back with the action");
    }
}

#[test]
fn in_non_linear_history_one_undo_of_the_delete_leaves_the_style_deleted_and_keeps_the_states_kept() {
    let (mut s, layer, style) = session();
    s.execute("history.options", json!({"allowNonLinearHistory": true})).unwrap();
    s.execute("type.setStyle", json!({"layer": layer, "size": 50})).unwrap();
    assert!(s.undo());
    let rows = entries(&s);
    s.execute("type.paragraphStyle.delete", json!({"id": style})).unwrap();
    let deleted = s.active().unwrap().doc.clone();
    assert!(!listed(&s, style));
    assert!(s.undo());
    assert_eq!(s.active().unwrap().doc.as_ref(), deleted.as_ref(), "one Undo leaves the document as it is");
    // The kept state is still in the list, with its style.
    let kept_row = (0..entries(&s).len()).filter_map(|i| s.active().unwrap().history.state(i)).any(|doc| listed_in(&doc, style));
    assert!(kept_row, "the state made before the delete keeps its own list");
    assert!(entries(&s).len() > rows.len());
    assert!(s.redo());
    assert_eq!(s.active().unwrap().doc.as_ref(), deleted.as_ref());
    // Applying a style is named like the delete, so the state the delete was made from has that name too, and the added
    // state is named like it. The delete adds those two and nothing else with that name.
    let names = entries(&s);
    let named = |names: &[String]| names.iter().filter(|name| *name == "Apply named Paragraph Style").count();
    assert_eq!(names.last().map(String::as_str), Some("Apply named Paragraph Style"));
    assert_eq!(named(&names), named(&rows) + 2, "{names:?}");
}

/// The added state is named after the state the delete was made from also when the limit dropped that state.
#[test]
fn in_non_linear_history_the_added_state_keeps_its_name_when_the_limit_drops_the_state_before_the_delete() {
    let (mut s, layer, style) = session();
    s.execute("history.options", json!({"allowNonLinearHistory": true})).unwrap();
    s.execute("prefs.set", json!({"path": "performance.historyStates", "value": 3})).unwrap();
    for size in [30, 40, 50] {
        s.execute("type.setStyle", json!({"layer": layer, "size": size})).unwrap();
    }
    while s.undo() {}
    s.execute("type.paragraphStyle.delete", json!({"id": style})).unwrap();
    let names = entries(&s);
    assert_eq!(names.iter().filter(|name| *name == "Apply named Paragraph Style").count(), 1, "{names:?}");
    assert!(names.len() <= 3, "{names:?}");
}

/// The history limit counts the state the delete adds in non-linear history, and taking the delete back gives the
/// states it dropped back.
#[test]
fn in_non_linear_history_the_added_state_keeps_to_the_state_limit_and_rolls_back_with_the_delete() {
    let (mut s, layer, style) = session();
    s.execute("history.options", json!({"allowNonLinearHistory": true})).unwrap();
    s.execute("prefs.set", json!({"path": "performance.historyStates", "value": 4})).unwrap();
    assert_eq!(s.active().unwrap().history.max_states, 4);
    for size in [30, 40, 50] {
        s.execute("type.setStyle", json!({"layer": layer, "size": size})).unwrap();
    }
    assert!(s.undo());
    let (rows, doc) = (entries(&s), s.active().unwrap().doc.clone());
    s.execute("type.paragraphStyle.delete", json!({"id": style})).unwrap();
    assert!(entries(&s).len() <= 4, "{:?}", entries(&s));
    assert!(s.rollback());
    assert_eq!(entries(&s), rows);
    assert_eq!(s.active().unwrap().doc.as_ref(), doc.as_ref());
}

#[test]
fn a_delete_a_script_joins_to_its_state_leaves_the_state_before_it_alone() {
    for non_linear in [false, true] {
        let (mut s, layer, style) = session();
        let other_layer = s.execute("type.create", json!({"x": 10, "y": 90, "text": "Other", "size": 12})).unwrap()["layer"].as_u64().unwrap();
        let other = s.execute("type.paragraphStyle.new", json!({"name": "Other", "attrs": {"align": "right"}, "fromSelection": false})).unwrap()["id"]
            .as_u64()
            .unwrap();
        s.execute("type.paragraphStyle.apply", json!({"id": other, "layer": other_layer})).unwrap();
        s.execute("history.options", json!({"allowNonLinearHistory": non_linear})).unwrap();
        s.execute("type.setStyle", json!({"layer": layer, "size": 50})).unwrap();
        assert!(s.undo());
        s.execute("type.paragraphStyle.delete", json!({"id": style, "coalesce": "script-1"})).unwrap();
        s.execute("type.paragraphStyle.delete", json!({"id": other, "coalesce": "script-1"})).unwrap();
        assert!(!listed(&s, style) && !listed(&s, other));
        assert!(s.undo());
        assert!(listed(&s, other), "non-linear {non_linear}: the joined delete leaves the state before it with its style");
    }
}

/// Every state keeps the symmetry in force when it was made, the one the delete adds and the current one too.
#[test]
fn in_non_linear_history_the_delete_and_the_state_added_before_it_keep_their_symmetry() {
    let (mut s, _, style) = session();
    s.execute("history.options", json!({"allowNonLinearHistory": true})).unwrap();
    s.execute("paint.setSymmetry", json!({"mode": "vertical", "history": true})).unwrap();
    s.execute("paint.setSymmetry", json!({"mode": "horizontal", "center": [50, 40], "history": true})).unwrap();
    assert!(s.undo());
    let vertical = s.active().unwrap().symmetry.clone();
    s.execute("type.paragraphStyle.delete", json!({"id": style})).unwrap();
    assert!(s.undo() && s.undo());
    assert!(s.redo() && s.redo());
    assert_eq!(s.active().unwrap().symmetry, vertical);
}

#[test]
fn taking_back_the_delete_in_non_linear_history_leaves_the_list_as_it_was() {
    let (mut s, layer, style) = session();
    s.execute("history.options", json!({"allowNonLinearHistory": true})).unwrap();
    s.execute("type.setStyle", json!({"layer": layer, "size": 50})).unwrap();
    assert!(s.undo());
    let (rows, doc) = (entries(&s), s.active().unwrap().doc.clone());
    s.execute("type.paragraphStyle.delete", json!({"id": style})).unwrap();
    assert!(s.rollback());
    assert_eq!(s.active().unwrap().doc.as_ref(), doc.as_ref());
    assert_eq!(entries(&s), rows);
    assert!(s.active().unwrap().history.can_redo());
}

#[test]
fn taking_back_the_delete_gives_every_state_that_shared_the_document_its_own_back() {
    let (mut s, _, style) = session();
    // A Color Sampler step is a state of its own that leaves the document, which an earlier state also holds, as it is.
    s.edit_color_samplers("Add Color Sampler", vec![[1.0, 1.0]], None).unwrap();
    s.execute("type.paragraphStyle.delete", json!({"id": style})).unwrap();
    assert!(s.rollback());
    assert!(listed(&s, style));
    assert!(s.undo());
    assert!(listed(&s, style), "the state the rollback left behind still has the style");
}

/// Styles loaded between the delete and its rollback stay in every state, the ones the rollback restores too.
#[test]
fn a_style_load_between_a_delete_and_its_rollback_stays_in_the_states_it_gives_back() {
    let (mut s, _, style) = session();
    s.execute("type.characterStyle.new", json!({"name": "Seed", "attrs": {"size": 20}, "fromSelection": false})).unwrap();
    s.edit_color_samplers("Add Color Sampler", vec![[1.0, 1.0]], None).unwrap();
    s.execute("type.paragraphStyle.delete", json!({"id": style})).unwrap();
    let mut loaded = s.active().unwrap().doc.text_styles.character[0].clone();
    loaded.name = "Loaded".into();
    crate::type_extra_cmds::add_styles_outside_history(&mut s, "Load", &photocraft_doc::TextStyles { character: vec![loaded], ..Default::default() }).unwrap();
    let has_loaded = |s: &Session| s.active().unwrap().doc.text_styles.character.iter().any(|c| c.name == "Loaded");
    assert!(has_loaded(&s));
    assert!(s.rollback());
    assert!(listed(&s, style) && has_loaded(&s));
    assert!(s.undo());
    assert!(listed(&s, style), "the state before the delete has its style");
    assert!(has_loaded(&s), "the load is no step, so no Undo takes it back");
}

#[test]
fn a_new_style_in_a_text_edit_is_part_of_the_edits_state() {
    let (mut s, layer, _) = session();
    let (before, list) = (entries(&s).len(), s.active().unwrap().doc.text_styles.clone());
    s.execute("type.paragraphStyle.new", json!({"layer": layer, "range": [0, 3], "coalesce": "type-1"})).unwrap();
    let typed = json!({"layer": layer, "replace": {"start": 0, "end": 0, "text": "a"}, "coalesce": "type-1"});
    s.execute("type.edit", typed).unwrap();
    assert_eq!(entries(&s).len(), before + 1, "one state for the whole edit");
    assert!(s.undo());
    assert_eq!(s.active().unwrap().doc.text_styles, list, "the style went with the edit");
}
