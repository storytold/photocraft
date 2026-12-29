//! #27587: Duplicate Style in the Character Styles panel: the copy's name, its place in the list, and "None".

use super::*;

/// A document whose type layer uses "Heading", the first of three character styles. Returns the layer and Heading's id.
fn session() -> (Session, LayerId, u64) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 200, "height": 100, "background": "transparent"})).unwrap();
    let layer = s.execute("type.create", json!({"x": 10, "y": 50, "text": "Hello", "size": 12})).unwrap()["layer"].as_u64().unwrap();
    let mut heading = None;
    for (name, size) in [("Heading", 30), ("Body", 10), ("Note", 8)] {
        let params = json!({"name": name, "attrs": {"size": size, "underline": true}, "fromSelection": false});
        let id = s.execute("type.characterStyle.new", params).unwrap()["id"].as_u64().unwrap();
        heading.get_or_insert(id);
    }
    let heading = heading.unwrap();
    s.execute("type.characterStyle.apply", json!({"id": heading, "layer": layer})).unwrap();
    (s, LayerId(layer), heading)
}

fn duplicate_character(s: &mut Session, id: u64) -> CharacterStyleDef {
    let made = s.execute("type.characterStyle.duplicate", json!({"id": id})).unwrap();
    let last = s.active().unwrap().doc.text_styles.character.last().unwrap().clone();
    assert_eq!((made["id"].as_u64(), made["name"].as_str()), (Some(u64::from(last.id)), Some(last.name.as_str())), "the copy is the last row");
    last
}

fn names(s: &Session) -> Vec<String> {
    s.active().unwrap().doc.text_styles.character.iter().map(|d| d.name.clone()).collect()
}

#[test]
fn copies_continue_the_last_copys_name_at_the_end_of_the_list() {
    let (mut s, layer, heading) = session();
    let text = text_of(&s.active().unwrap().doc, layer).unwrap().clone();
    for _ in 0..3 {
        let copy = duplicate_character(&mut s, heading);
        let source = s.active().unwrap().doc.text_styles.char_style(heading as u32).unwrap();
        assert!(!source.attrs.is_empty());
        assert_eq!(copy.attrs, source.attrs);
    }
    assert_eq!(names(&s), ["Heading", "Body", "Note", "Heading  Copy 1", "Heading  Copy 1  Copy 2", "Heading  Copy 1  Copy 2  Copy 3"]);
    let after = text_of(&s.active().unwrap().doc, layer).unwrap();
    assert_eq!((&after.runs, &after.paragraphs), (&text.runs, &text.paragraphs), "the text keeps its style");
}

#[test]
fn none_gives_a_style_that_sets_nothing() {
    let (mut s, _, _) = session();
    let copy = duplicate_character(&mut s, 0);
    assert_eq!(copy.name, "None  Copy 1");
    assert!(copy.attrs.is_empty(), "{:?}", copy.attrs);
    // The other commands still refuse "None".
    for command in ["delete", "rename", "set"] {
        assert!(s.execute(&format!("type.characterStyle.{command}"), json!({"id": 0, "name": "X"})).is_err(), "{command}");
    }
}

/// A stored style that claims id 0 (a hand-made file) does not change what "None" duplicates.
#[test]
fn a_stored_style_with_id_0_does_not_stand_in_for_none() {
    let (mut s, _, _) = session();
    let doc = std::sync::Arc::make_mut(s.active_mut().unwrap().doc_mut());
    let attrs = doc.text_styles.character[0].attrs.clone();
    doc.text_styles.character.insert(0, CharacterStyleDef { id: 0, name: "Loose".into(), attrs });
    let copy = duplicate_character(&mut s, 0);
    assert_eq!(copy.name, "None  Copy 1");
    assert!(copy.attrs.is_empty(), "{:?}", copy.attrs);
}

/// Copies of copies, and copies made after one was renamed or deleted, never share a name.
#[test]
fn names_stay_unique_after_copies_are_duplicated_renamed_and_deleted() {
    let (mut s, _, heading) = session();
    let first = u64::from(duplicate_character(&mut s, heading).id);
    let second = u64::from(duplicate_character(&mut s, heading).id);
    duplicate_character(&mut s, first);
    duplicate_character(&mut s, second);
    s.execute("type.characterStyle.delete", json!({"id": first})).unwrap();
    duplicate_character(&mut s, heading);
    s.execute("type.characterStyle.rename", json!({"id": second, "name": "Lead"})).unwrap();
    duplicate_character(&mut s, heading);
    duplicate_character(&mut s, heading);
    let all = names(&s);
    assert_eq!(all.iter().collect::<HashSet<_>>().len(), all.len(), "{all:?}");
}

#[test]
fn an_unknown_id_is_refused_and_changes_nothing() {
    let (mut s, _, _) = session();
    let before = names(&s);
    assert!(s.execute("type.characterStyle.duplicate", json!({"id": 99})).is_err());
    assert_eq!(names(&s), before);
}

/// The copy's name follows its source's. It is numbered and put last (#31495).
#[test]
fn a_paragraph_style_copy_still_follows_its_source() {
    let (mut s, _, _) = session();
    let mut first = None;
    for name in ["Title", "Quote"] {
        let id = s.execute("type.paragraphStyle.new", json!({"name": name, "fromSelection": false})).unwrap()["id"].clone();
        first.get_or_insert(id);
    }
    s.execute("type.paragraphStyle.duplicate", json!({"id": first})).unwrap();
    let names: Vec<String> = s.active().unwrap().doc.text_styles.paragraph.iter().map(|d| d.name.clone()).collect();
    assert_eq!(names, ["Title", "Quote", "Title  Copy 1"]);
}
