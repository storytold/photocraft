//! #27577: `type.characterStyle.load` brings the character styles of a PSD or PSB file into the active document.

use photocraft_doc::{Document, LayerContent, TextStyles};
use serde_json::{Value, json};

use crate::Session;

const LOAD: &str = "type.characterStyle.load";

fn document(s: &mut Session, styles: &[(&str, f64)]) -> u64 {
    s.execute("file.new", json!({"width": 200, "height": 100, "resolution": 144})).unwrap();
    let layer = s.execute("type.create", json!({"x": 10, "y": 50, "text": "Hello", "size": 12})).unwrap()["layer"].as_u64().unwrap();
    for (name, size) in styles {
        s.execute("type.characterStyle.new", json!({"name": name, "attrs": {"size": size, "underline": true}, "fromSelection": false})).unwrap();
    }
    layer
}

/// The bytes of a file with the character styles `styles` and one paragraph style, as `data`.
fn file(ext: &str, styles: &[(&str, f64)]) -> Value {
    let mut s = crate::session();
    document(&mut s, styles);
    s.execute("type.paragraphStyle.new", json!({"name": "Head", "attrs": {"align": "center"}, "fromSelection": false})).unwrap();
    let bytes = photocraft_io::export(doc(&s), ext, &Default::default()).unwrap().bytes;
    json!({"data": photocraft_paint::tile::b64_encode(&bytes)})
}

fn with(mut params: Value, duplicates: &str) -> Value {
    params["duplicates"] = json!(duplicates);
    params
}

fn doc(s: &Session) -> &Document {
    &s.active().unwrap().doc
}

fn steps(s: &Session) -> usize {
    s.active().unwrap().history.entries().len()
}

fn sizes(s: &Session) -> Vec<(&str, f64)> {
    doc(s).text_styles.character.iter().map(|d| (d.name.as_str(), d.attrs["size_pt"].as_f64().unwrap().round())).collect()
}

/// The size of the first run of the text in `layer`.
fn text_size(s: &Session, layer: u64) -> f32 {
    let LayerContent::Text(t) = &doc(s).layer(photocraft_doc::LayerId(layer)).unwrap().content else { panic!("type") };
    t.char_runs()[0].style.size_pt.round()
}

#[test]
fn new_names_are_appended_in_file_order_with_their_attributes_and_no_history_state() {
    for ext in ["psd", "psb"] {
        let source = file(ext, &[("B", 30.0), ("A", 48.0)]);
        let mut s = crate::session();
        document(&mut s, &[("Own", 9.0)]);
        let (layers, before) = (doc(&s).layers.clone(), steps(&s));
        let r = s.execute(LOAD, source).unwrap();
        assert_eq!((&r["added"], &r["replaced"], &r["skipped"]), (&json!(2), &json!(0), &json!(0)), "{r}");
        assert_eq!(sizes(&s), [("Own", 9.0), ("B", 30.0), ("A", 48.0)], "{ext}");
        assert_eq!(doc(&s).text_styles.character[1].attrs["underline"], true);
        let mut ids: Vec<_> = doc(&s).text_styles.character.iter().map(|d| d.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), 3, "each style has its own id");
        assert_eq!(steps(&s), before);
        assert!(doc(&s).text_styles.paragraph.is_empty(), "paragraph styles stay out");
        assert_eq!(doc(&s).layers, layers);
    }
}

#[test]
fn a_document_without_type_takes_the_styles() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 20, "height": 20})).unwrap();
    s.execute(LOAD, file("psd", &[("A", 48.0)])).unwrap();
    assert_eq!(sizes(&s), [("A", 48.0)]);
}

#[test]
fn duplicate_names_need_a_choice_and_the_refusal_states_both_counts() {
    let source = file("psd", &[("A", 48.0), ("B", 30.0), ("C", 40.0)]);
    let mut s = crate::session();
    document(&mut s, &[("A", 20.0)]);
    let before = doc(&s).clone();
    let found = crate::type_styles_cmds::styles_to_load(&s, &source, false).unwrap();
    assert_eq!((found.unique(), found.duplicates()), (2, 1));
    let refusal = s.execute(LOAD, source.clone()).unwrap_err().to_string();
    assert!(refusal.contains("2 of the file are unique and 1 are duplicates"), "{refusal}");
    assert!(s.execute(LOAD, with(source, "merge")).is_err());
    assert_eq!(*doc(&s), before);
}

#[test]
fn replace_restyles_the_text_in_one_undoable_step_and_skip_keeps_it() {
    let source = file("psd", &[("New", 30.0), ("A", 48.0)]);
    for replace in [true, false] {
        let mut s = crate::session();
        let layer = document(&mut s, &[("A", 20.0)]);
        let id = doc(&s).text_styles.character[0].id;
        s.execute("type.characterStyle.apply", json!({"id": id, "layer": layer})).unwrap();
        s.execute("type.characterStyle.clearOverride", json!({"layer": layer})).unwrap();
        assert_eq!(text_size(&s, layer), 20.0);
        let before = steps(&s);
        s.execute(LOAD, with(source.clone(), if replace { "replace" } else { "skip" })).unwrap();
        let size = if replace { 48.0 } else { 20.0 };
        assert_eq!(sizes(&s), [("A", size), ("New", 30.0)]);
        assert_eq!(f64::from(text_size(&s, layer)), size);
        assert_eq!(steps(&s) - before, usize::from(replace));
        if replace {
            s.execute("edit.undo", json!({})).unwrap();
            assert_eq!(sizes(&s), [("A", 20.0), ("New", 30.0)], "a new name is no part of the step");
            assert_eq!(text_size(&s, layer), 20.0);
        }
    }
}

#[test]
fn replacing_with_the_same_settings_takes_no_history_state() {
    let source = with(file("psd", &[("A", 48.0)]), "replace");
    let mut s = crate::session();
    document(&mut s, &[("A", 20.0)]);
    let before = steps(&s);
    for _ in 0..2 {
        s.execute(LOAD, source.clone()).unwrap();
        assert_eq!(sizes(&s), [("A", 48.0)]);
        assert_eq!(steps(&s), before + 1);
    }
}

#[test]
fn a_file_without_character_styles_or_an_unreadable_one_changes_nothing() {
    let dir = std::env::temp_dir();
    let mut s = crate::session();
    document(&mut s, &[("A", 20.0)]);
    let before = doc(&s).clone();
    let unreadable = json!({"data": photocraft_paint::tile::b64_encode(b"8BPS and then nothing of use")});
    for source in [file("psd", &[]), unreadable, json!({"path": dir.join("no such file.psd")}), json!({"path": dir}), json!({"data": 5}), json!({})] {
        for source in [source.clone(), with(source, "replace")] {
            let error = s.execute(LOAD, source.clone()).unwrap_err();
            assert!(!error.to_string().is_empty(), "{source}");
        }
    }
    assert_eq!(*doc(&s), before);
    assert_ne!(before.text_styles, TextStyles::default());
}
