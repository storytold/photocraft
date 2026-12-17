//! The paragraph list keys of `type.setStyle` and `type.edit` (#6725): a value that is no list or no marker is refused,
//! not applied as "no list", and a list set along with an edit is the edit's one history step.

use photocraft_doc::text::{ListKind, ParagraphList};
use photocraft_doc::{LayerContent, LayerId};
use photocraft_engine::Session;
use serde_json::json;

fn list_of(s: &Session, id: LayerId) -> Vec<Option<ParagraphList>> {
    let LayerContent::Text(t) = &s.active().unwrap().doc.layer(id).unwrap().content else { panic!("not type") };
    t.paragraph_runs().iter().map(|r| r.style.list).collect()
}

fn fixture() -> (Session, LayerId) {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 200, "height": 100, "background": "white"})).unwrap();
    let id = s.execute("type.create", json!({"text": "x", "x": 10, "y": 50, "size": 20, "font": "Inter"})).unwrap()["layer"].as_u64().unwrap();
    (s, LayerId(id))
}

#[test]
fn unknown_list_values_and_line_breaking_bullets_are_refused_and_change_nothing() {
    let (mut s, id) = fixture();
    s.execute("type.setStyle", json!({"layer": id.0, "list": "numbered"})).unwrap();
    let numbered = Some(ParagraphList { kind: ListKind::Numbered, tier: 0 });
    assert_eq!(list_of(&s, id), vec![numbered]);
    for bad in [
        json!({"list": "Numbered"}),
        json!({"list": 1}),
        json!({"list": "bullet", "listBullet": "\n"}),
        json!({"list": "bullet", "listBullet": "\t-"}),
        json!({"list": "bullet", "listBullet": " "}),
        json!({"listBullet": 5}),
    ] {
        let mut params = bad.clone();
        params["layer"] = json!(id.0);
        assert!(s.execute("type.setStyle", params).is_err(), "{bad} is refused");
        assert_eq!(list_of(&s, id), vec![numbered], "{bad}: the list stays");
    }
    s.execute("type.setStyle", json!({"layer": id.0, "list": "bullet", "listBullet": "*"})).unwrap();
    assert_eq!(list_of(&s, id), vec![Some(ParagraphList { kind: ListKind::Bullet('*'), tier: 0 })]);
    s.execute("type.setStyle", json!({"layer": id.0, "list": "none"})).unwrap();
    assert_eq!(list_of(&s, id), vec![None]);
}

#[test]
fn an_edit_sets_the_list_of_its_paragraph_in_its_own_step() {
    let (mut s, id) = fixture();
    s.execute("type.edit", json!({"layer": id.0, "replace": {"start": 0, "end": 0, "text": "1. "}})).unwrap();
    let steps = s.active().unwrap().history.past_len();
    s.execute("type.edit", json!({"layer": id.0, "replace": {"start": 0, "end": 3, "text": ""}, "paragraph": {"list": "numbered"}})).unwrap();
    assert_eq!(list_of(&s, id), vec![Some(ParagraphList { kind: ListKind::Numbered, tier: 0 })]);
    assert_eq!(s.active().unwrap().history.past_len(), steps + 1, "the removal and the list are one step");
    assert!(s.undo());
    assert_eq!(list_of(&s, id), vec![None], "undoing it puts back the characters without the list");
    let bad = json!({"layer": id.0, "replace": {"start": 0, "end": 0, "text": "y"}, "paragraph": {"list": "nope"}});
    assert!(s.execute("type.edit", bad).is_err(), "an unknown list is refused with the edit");
}

/// Removing all of the last paragraph's text along with setting its list keeps that paragraph's own formatting, and
/// the paragraph before it stays as it was.
#[test]
fn an_edit_that_empties_the_last_paragraph_keeps_its_formatting() {
    use photocraft_doc::text::TextAlign;
    for (trigger, list, kind) in [
        ("1. ", "numbered", ListKind::Numbered),
        ("a) ", "lettered", ListKind::Lettered),
        ("* ", "bullet", ListKind::Bullet('*')),
        ("- ", "bullet", ListKind::Bullet('-')),
    ] {
        let mut s = Session::new();
        s.execute("file.new", json!({"width": 200, "height": 100, "background": "white"})).unwrap();
        let text = format!("P\n{trigger}");
        let id = s.execute("type.create", json!({"text": text, "x": 10, "y": 50, "size": 20, "font": "Inter"})).unwrap()["layer"].as_u64().unwrap();
        let end = text.chars().count();
        s.execute("type.setStyle", json!({"layer": id, "range": [2, end], "align": "center", "startIndent": 20})).unwrap();
        let bullet = trigger.chars().next().unwrap().to_string();
        s.execute("type.edit", json!({"layer": id, "replace": {"start": 2, "end": end, "text": ""}, "paragraph": {"list": list, "listBullet": bullet}}))
            .unwrap();
        let LayerContent::Text(t) = &s.active().unwrap().doc.layer(LayerId(id)).unwrap().content else { panic!("not type") };
        let runs = t.paragraph_runs();
        let (first, last) = (&runs[0].style, &runs[runs.len() - 1].style);
        assert_eq!(t.text, "P\n", "{trigger:?}: the trigger is gone");
        assert_eq!(last.list, Some(ParagraphList { kind, tier: 0 }), "{trigger:?}: the emptied paragraph is the list item");
        assert_eq!((last.align, last.start_indent_pt), (TextAlign::Center, 20.0), "{trigger:?}: the item keeps its own alignment and indent");
        assert_eq!((first.list, first.align, first.start_indent_pt), (None, TextAlign::Left, 0.0), "{trigger:?}: the paragraph before is unchanged");
    }
}
