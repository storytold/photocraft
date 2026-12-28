//! #27923: Save Default Type Styles keeps the document's named character and paragraph styles, and Load
//! Default Type Styles adds them to a document's style lists. Neither touches a layer or the history.

use serde_json::{Value, json};

use photocraft_doc::text_styles::{CharacterStyleDef, ParagraphStyleDef};
use photocraft_doc::{Document, LayerContent, LayerId, TextStyles};

use crate::Session;

const SAVE: &str = "type.saveDefaultTypeStyles";
const LOAD: &str = "type.loadDefaultTypeStyles";

fn new_doc(s: &mut Session) {
    s.execute("file.new", json!({"width": 300, "height": 200})).unwrap();
}

fn add_type(s: &mut Session, params: Value) -> LayerId {
    LayerId(s.execute("type.create", params).unwrap()["layer"].as_u64().unwrap())
}

fn char_def(id: u32, name: &str, size: f32) -> CharacterStyleDef {
    CharacterStyleDef { id, name: name.into(), attrs: json!({"size_pt": size, "underline": true}).as_object().unwrap().clone(), ..Default::default() }
}

fn para_def(id: u32, name: &str) -> ParagraphStyleDef {
    ParagraphStyleDef {
        id,
        name: name.into(),
        para_attrs: json!({"align": "Center"}).as_object().unwrap().clone(),
        char_attrs: json!({"size_pt": 48.0}).as_object().unwrap().clone(),
    }
}

fn set_styles(s: &mut Session, character: Vec<CharacterStyleDef>, paragraph: Vec<ParagraphStyleDef>) {
    s.edit("styles", |doc, _| {
        doc.text_styles = TextStyles { character, paragraph, ..Default::default() };
        Ok(())
    })
    .unwrap();
}

fn doc(s: &Session) -> &Document {
    &s.active().unwrap().doc
}

/// The document without its style lists: what Load must leave alone.
fn apart_from_styles(s: &Session) -> Document {
    Document { text_styles: TextStyles::default(), ..doc(s).clone() }
}

fn history(s: &Session) -> Vec<String> {
    s.active().unwrap().history.entries().into_iter().map(|e| format!("{e:?}")).collect()
}

/// A session whose saved set holds "Big" and "Head", saved while a pixel layer was active.
fn saved() -> Session {
    let mut s = crate::session();
    new_doc(&mut s);
    add_type(&mut s, json!({"text": "Src", "x": 40, "y": 90, "size": 48, "align": "center"}));
    set_styles(&mut s, vec![char_def(1, "Big", 40.0)], vec![para_def(1, "Head")]);
    s.execute("layer.new.layer", json!({})).unwrap();
    let before = history(&s);
    let r = s.execute(SAVE, json!({})).unwrap();
    assert_eq!((&r["characterStyles"], &r["paragraphStyles"]), (&json!(1), &json!(1)), "{r}");
    assert_eq!(history(&s), before);
    s
}

#[test]
fn load_adds_the_saved_styles_and_changes_no_layer_and_no_history() {
    let mut s = saved();
    new_doc(&mut s);
    let a = add_type(&mut s, json!({"text": "Abc", "x": 50, "y": 100, "size": 12}));
    let b = add_type(&mut s, json!({"text": "Def", "x": 50, "y": 150, "size": 20}));
    // The document's own styles keep their place and ids; one is in use.
    set_styles(&mut s, vec![char_def(7, "Own", 12.0)], Vec::new());
    s.edit("use", |doc, _| {
        let LayerContent::Text(t) = &mut doc.layer_mut(a).unwrap().content else { panic!("type") };
        t.runs[0].style.style_sheet = Some(7);
        Ok(())
    })
    .unwrap();
    s.select_layer(a).unwrap();
    s.execute("layer.select", json!({"layer": b.0, "mode": "add"})).unwrap();
    let (layers, steps) = (apart_from_styles(&s), history(&s));
    let r = s.execute(LOAD, json!({})).unwrap();
    assert_eq!(r["loaded"], true, "{r}");
    assert_eq!(apart_from_styles(&s), layers, "both selected type layers keep their look and style link");
    assert_eq!(history(&s), steps);
    let styles = &doc(&s).text_styles;
    let names: Vec<_> = styles.character.iter().map(|d| d.name.as_str()).collect();
    assert_eq!(names, ["Own", "Big"]);
    assert_ne!(styles.character[1].id, 7, "a fresh id");
    assert_eq!(styles.character[1].attrs, char_def(1, "Big", 40.0).attrs);
    assert_eq!(styles.paragraph, [para_def(1, "Head")]);
}

#[test]
fn load_works_with_a_pixel_layer_active_and_needs_a_type_layer_in_the_document() {
    let mut s = saved();
    new_doc(&mut s);
    let before = doc(&s).clone();
    let r = s.execute(LOAD, json!({})).unwrap();
    assert_eq!((&r["loaded"], &r["reason"]), (&json!(false), &json!("noTypeLayer")), "{r}");
    assert_eq!(*doc(&s), before);
    add_type(&mut s, json!({"text": "Abc", "x": 50, "y": 100}));
    s.execute("layer.new.layer", json!({})).unwrap();
    assert_eq!(s.execute(LOAD, json!({})).unwrap()["loaded"], true);
    assert_eq!(doc(&s).text_styles.character.len(), 1);
}

#[test]
fn load_keeps_a_style_whose_name_the_document_has_and_says_so() {
    let mut s = saved();
    new_doc(&mut s);
    add_type(&mut s, json!({"text": "Abc", "x": 50, "y": 100}));
    set_styles(&mut s, vec![char_def(1, "Big", 20.0)], Vec::new());
    let r = s.execute(LOAD, json!({"character": "skip", "paragraph": "skip"})).unwrap();
    assert_eq!(r["loaded"], true, "the paragraph style is new: {r}");
    assert_eq!(r["skipped"], json!({"character": ["Big"], "paragraph": []}));
    assert_eq!(doc(&s).text_styles.character, [char_def(1, "Big", 20.0)]);
    // Again: nothing is new, and the document is not touched.
    let revision = s.active().unwrap().revision;
    let r = s.execute(LOAD, json!({"character": "skip", "paragraph": "skip"})).unwrap();
    assert_eq!((&r["loaded"], &r["reason"]), (&json!(false), &json!("allNamesExist")), "{r}");
    assert_eq!(s.active().unwrap().revision, revision);
}

#[test]
fn save_replaces_the_earlier_set_and_nothing_saved_loads_nothing() {
    let mut s = crate::session();
    new_doc(&mut s);
    add_type(&mut s, json!({"text": "Abc", "x": 50, "y": 100, "size": 60}));
    let before = doc(&s).clone();
    let r = s.execute(LOAD, json!({})).unwrap();
    assert_eq!((&r["loaded"], &r["reason"]), (&json!(false), &json!("noSavedStyles")), "{r}");
    assert_eq!(*doc(&s), before);

    let mut s = saved();
    new_doc(&mut s);
    add_type(&mut s, json!({"text": "Abc", "x": 50, "y": 100, "size": 60}));
    // No named styles here: the save leaves an empty set.
    s.execute(SAVE, json!({})).unwrap();
    assert_eq!(s.execute(LOAD, json!({})).unwrap()["reason"], "noSavedStyles");
}

/// New type starts plain, whatever the layer that was active at the save looked like.
#[test]
fn a_save_does_not_change_new_type() {
    let create = json!({"text": "Abc", "x": 50, "y": 100});
    let style = |s: &Session, id: LayerId| match &doc(s).layer(id).unwrap().content {
        LayerContent::Text(t) => (t.char_runs(), t.paragraph_runs()),
        c => panic!("not type: {}", c.kind_name()),
    };
    let mut plain = crate::session();
    new_doc(&mut plain);
    let id = add_type(&mut plain, create.clone());
    let expected = style(&plain, id);
    let mut s = saved();
    let id = add_type(&mut s, create);
    assert_eq!(style(&s, id), expected);
}

/// Load during a coalesced text edit: the edit goes on as the one state it was.
#[test]
fn load_does_not_split_a_text_edit_in_progress() {
    let mut s = saved();
    new_doc(&mut s);
    let id = add_type(&mut s, json!({"text": "Abc", "x": 50, "y": 100}));
    let typed = |s: &mut Session, text: &str| {
        s.execute("type.edit", json!({"layer": id.0, "start": 3, "end": 3, "text": text, "coalesce": "edit-1"})).unwrap();
    };
    typed(&mut s, "d");
    let steps = history(&s).len();
    s.execute(LOAD, json!({})).unwrap();
    typed(&mut s, "e");
    assert_eq!(history(&s).len(), steps);
    assert_eq!(doc(&s).text_styles.character.len(), 1);
}

/// The load is no step, so Undo, Redo and an undone Clear History take back only their own steps.
#[test]
fn no_history_step_takes_the_loaded_styles_back() {
    let mut s = saved();
    new_doc(&mut s);
    let id = add_type(&mut s, json!({"text": "Abc", "x": 50, "y": 100}));
    for text in ["One", "Two"] {
        s.execute("type.edit", json!({"layer": id.0, "text": text})).unwrap();
    }
    assert!(s.undo(), "a state to redo");
    assert_eq!(s.execute(LOAD, json!({})).unwrap()["loaded"], true);
    let loaded = doc(&s).text_styles.clone();
    let text = |s: &Session| match &doc(s).layer(id).unwrap().content {
        LayerContent::Text(t) => t.text.clone(),
        c => panic!("not type: {}", c.kind_name()),
    };
    assert!(s.redo());
    assert_eq!((text(&s).as_str(), &doc(&s).text_styles), ("Two", &loaded));
    assert!(s.undo() && s.undo());
    assert_eq!((text(&s).as_str(), &doc(&s).text_styles), ("Abc", &loaded));

    let mut s = saved();
    new_doc(&mut s);
    let id = add_type(&mut s, json!({"text": "Abc", "x": 50, "y": 100}));
    s.execute("type.edit", json!({"layer": id.0, "text": "One"})).unwrap();
    assert!(s.active_mut().unwrap().history.clear_states());
    s.execute(LOAD, json!({})).unwrap();
    assert!(s.undo() && s.undo(), "the cleared list comes back, then its last step is undone");
    assert_eq!(doc(&s).text_styles, loaded);
}

/// A style the load skipped is not put into the older states that lack it; the one it added is in all of them.
#[test]
fn only_the_styles_the_load_added_go_into_the_stored_states() {
    let mut s = saved();
    new_doc(&mut s);
    add_type(&mut s, json!({"text": "Abc", "x": 50, "y": 100}));
    set_styles(&mut s, vec![char_def(1, "Big", 20.0)], Vec::new());
    let r = s.execute(LOAD, json!({"character": "skip"})).unwrap();
    assert_eq!(r["skipped"], json!({"character": ["Big"], "paragraph": []}), "{r}");
    assert!(s.undo(), "the state before the document's own style");
    let styles = &doc(&s).text_styles;
    assert!(styles.character.is_empty(), "the skipped saved style is not added: {:?}", styles.character);
    assert_eq!(styles.paragraph.iter().map(|d| d.name.as_str()).collect::<Vec<_>>(), ["Head"]);
    assert!(s.redo());
    assert_eq!(doc(&s).text_styles.character, [char_def(1, "Big", 20.0)], "the document's own style, not the saved one");
}

/// An action's one state takes back to the document before its first step: that document has the loaded styles too.
#[test]
fn undoing_an_action_keeps_the_styles_loaded_in_it() {
    use crate::actions_cmds::{Action, ActionStep, ActionsExt};
    let mut s = saved();
    new_doc(&mut s);
    let id = add_type(&mut s, json!({"text": "Abc", "x": 50, "y": 100}));
    let text = |s: &Session| match &doc(s).layer(id).unwrap().content {
        LayerContent::Text(t) => t.text.clone(),
        c => panic!("not type: {}", c.kind_name()),
    };
    let steps = vec![ActionStep::new("type.edit", json!({"layer": id.0, "text": "One"})), ActionStep::new(LOAD, json!({}))];
    s.actions_mut().list.push(Action::new("Load", steps)).unwrap();
    s.execute("actions.play", json!({"action": 0})).unwrap();
    assert_eq!(text(&s), "One");
    assert_eq!(doc(&s).text_styles.character.len(), 1);
    assert!(s.undo(), "the action's one state");
    assert_eq!(text(&s), "Abc");
    assert_eq!((doc(&s).text_styles.character.len(), doc(&s).text_styles.paragraph.len()), (1, 1), "the loaded styles stay");
    assert!(s.redo());
    assert_eq!((text(&s).as_str(), doc(&s).text_styles.character.len()), ("One", 1));
}

/// An action that ends with the document it started from, apart from the loaded styles, does not make the unsaved
/// styles count as saved: closing still asks to save.
#[test]
fn an_action_that_loads_styles_leaves_a_saved_document_modified() {
    use crate::actions_cmds::{Action, ActionStep, ActionsExt};
    let mut s = saved();
    new_doc(&mut s);
    let id = add_type(&mut s, json!({"text": "Abc", "x": 50, "y": 100}));
    let st = s.active_mut().unwrap();
    st.saved_revision = st.revision;
    assert!(!st.is_dirty());
    let steps = vec![
        ActionStep::new("type.edit", json!({"layer": id.0, "text": "One"})),
        ActionStep::new("type.edit", json!({"layer": id.0, "text": "Abc"})),
        ActionStep::new(LOAD, json!({})),
    ];
    s.actions_mut().list.push(Action::new("Load", steps)).unwrap();
    s.execute("actions.play", json!({"action": 0})).unwrap();
    assert_eq!(doc(&s).text_styles.character.len(), 1);
    assert!(s.active().unwrap().is_dirty(), "the loaded styles are not on disk");
}

/// A state without a free style id refuses the whole load.
#[test]
fn a_load_that_cannot_reach_every_state_changes_nothing() {
    let mut s = saved();
    new_doc(&mut s);
    add_type(&mut s, json!({"text": "Abc", "x": 50, "y": 100}));
    set_styles(&mut s, vec![char_def(u32::MAX, "Last", 12.0)], Vec::new());
    set_styles(&mut s, Vec::new(), Vec::new());
    let before = doc(&s).clone();
    assert!(s.execute(LOAD, json!({})).is_err());
    assert_eq!(*doc(&s), before);
}

/// Undo and Redo inside the edit step through the typing and leave the loaded styles in place.
#[test]
fn stepping_back_past_the_load_in_a_text_edit_keeps_the_loaded_styles() {
    let mut s = saved();
    new_doc(&mut s);
    let key = "type-1";
    let id = add_type(&mut s, json!({"text": "", "x": 50, "y": 100, "coalesce": key}));
    let typed = |s: &mut Session, at: usize, text: &str| {
        s.execute("type.edit", json!({"layer": id.0, "replace": {"start": at, "end": at, "text": text}, "coalesce": key})).unwrap();
    };
    let step = |s: &mut Session, direction: &str| s.execute("type.editStep", json!({"session": key, "direction": direction})).unwrap()["stepped"] == true;
    let names = |s: &Session| (doc(s).text_styles.character[0].name.clone(), doc(s).text_styles.paragraph[0].name.clone());
    let loaded = ("Big".to_string(), "Head".to_string());
    typed(&mut s, 0, "a");
    typed(&mut s, 1, "b");
    assert!(step(&mut s, "back"), "a step forward is kept too");
    assert_eq!(s.execute(LOAD, json!({})).unwrap()["loaded"], true);
    assert!(step(&mut s, "back"), "back past the load");
    assert_eq!(names(&s), loaded);
    assert!(step(&mut s, "forward") && step(&mut s, "forward"));
    assert_eq!(names(&s), loaded);
}
