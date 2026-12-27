//! #31490: `type.paragraphStyle.load` brings the paragraph styles of a PSD or PSB file into the active document.
//! What it shares with `type.characterStyle.load` is tested in `character_styles_load_tests.rs`.

use photocraft_doc::{Document, LayerContent, LayerId, text::TextAlign};
use serde_json::{Value, json};

use crate::Session;

const LOAD: &str = "type.paragraphStyle.load";

/// A document with one type layer and the paragraph styles `styles`. Returns the layer.
fn document(s: &mut Session, styles: &[(&str, &str)]) -> u64 {
    s.execute("file.new", json!({"width": 200, "height": 100})).unwrap();
    let layer = s.execute("type.create", json!({"x": 10, "y": 50, "text": "Hello", "size": 12})).unwrap()["layer"].as_u64().unwrap();
    for (name, align) in styles {
        s.execute("type.paragraphStyle.new", json!({"name": name, "attrs": {"align": align}, "fromSelection": false})).unwrap();
    }
    layer
}

/// The bytes of a file with the paragraph styles `styles`, one more named as the base style, and a character style of
/// 40 pt whose attributes every paragraph style has: as another application saves character attributes, since the
/// export writes none for a paragraph style (#31481).
fn file(styles: &[(&str, &str)]) -> Value {
    let mut s = crate::session();
    document(&mut s, styles);
    s.execute("type.paragraphStyle.new", json!({"name": "Basic Paragraph", "attrs": {"align": "right"}, "fromSelection": false})).unwrap();
    s.execute("type.characterStyle.new", json!({"name": "Loud", "attrs": {"size": 40}, "fromSelection": false})).unwrap();
    let mut bytes = photocraft_io::export(doc(&s), "psd", &Default::default()).unwrap().bytes;
    let key = b"/DefaultStyleSheet ";
    let slots: Vec<usize> = bytes.windows(key.len()).enumerate().filter(|(_, w)| w == key).map(|(at, _)| at + key.len()).collect();
    assert!(!slots.is_empty(), "the paragraph sheets name a character sheet");
    for at in slots {
        bytes[at] = b'1';
    }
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

fn aligns(s: &Session) -> Vec<(&str, &str)> {
    doc(s).text_styles.paragraph.iter().map(|d| (d.name.as_str(), d.para_attrs["align"].as_str().unwrap())).collect()
}

/// The alignment and the size of the text in `layer`.
fn look(s: &Session, layer: u64) -> (TextAlign, f32) {
    let LayerContent::Text(t) = &doc(s).layer(LayerId(layer)).unwrap().content else { panic!("type") };
    (t.paragraph_runs()[0].style.align, t.char_runs()[0].style.size_pt.round())
}

#[test]
fn new_names_are_appended_without_a_history_state_and_nothing_else_is_loaded() {
    let mut s = crate::session();
    document(&mut s, &[("Own", "right")]);
    let (basic, layers, before) = (doc(&s).text_styles.basic.clone(), doc(&s).layers.clone(), steps(&s));
    s.saved_to("own.psd".into());
    assert!(!s.active().unwrap().is_dirty());
    let r = s.execute(LOAD, file(&[("B", "center"), ("A", "right")])).unwrap();
    assert_eq!((&r["added"], &r["replaced"], &r["skipped"]), (&json!(2), &json!(0), &json!(0)), "the base style is not counted: {r}");
    assert_eq!(aligns(&s), [("Own", "Right"), ("B", "Center"), ("A", "Right")]);
    assert_eq!(doc(&s).text_styles.paragraph[1].char_attrs["size_pt"].as_f64().map(f64::round), Some(40.0));
    assert_eq!(steps(&s), before);
    assert!(s.active().unwrap().is_dirty());
    assert_eq!(doc(&s).text_styles.basic, basic);
    assert!(doc(&s).text_styles.character.is_empty(), "character styles stay out");
    assert_eq!(doc(&s).layers, layers);
}

#[test]
fn known_names_need_a_choice_and_replace_restyles_the_text_in_one_undoable_step() {
    let source = file(&[("New", "right"), ("Head", "center")]);
    for replace in [true, false] {
        let mut s = crate::session();
        let layer = document(&mut s, &[("Head", "right")]);
        let id = doc(&s).text_styles.paragraph[0].id;
        s.execute("type.paragraphStyle.apply", json!({"id": id, "layer": layer, "clearOverrides": true})).unwrap();
        let old = look(&s, layer);
        assert_eq!(old, (TextAlign::Right, 12.0));
        let (own, before) = (doc(&s).clone(), steps(&s));

        let refusal = s.execute(LOAD, source.clone()).unwrap_err().to_string();
        assert!(refusal.contains("1 of the file are unique and 1 are duplicates"), "{refusal}");
        assert_eq!(*doc(&s), own);

        s.execute(LOAD, with(source.clone(), if replace { "replace" } else { "skip" })).unwrap();
        let (name, new) = if replace { ("Center", (TextAlign::Center, 40.0)) } else { ("Right", old) };
        assert_eq!(aligns(&s), [("Head", name), ("New", "Right")]);
        assert_eq!(look(&s, layer), new);
        assert_eq!(steps(&s) - before, usize::from(replace));
        if replace {
            s.execute("edit.undo", json!({})).unwrap();
            assert_eq!(look(&s, layer), old);
            assert_eq!(aligns(&s), [("Head", "Right"), ("New", "Right")], "a new name is no part of the step");
        }
    }
}

#[test]
fn a_file_with_only_the_base_style_has_none_to_load() {
    let mut s = crate::session();
    document(&mut s, &[]);
    let before = doc(&s).clone();
    let error = s.execute(LOAD, file(&[])).unwrap_err().to_string();
    assert!(error.contains("has none"), "{error}");
    assert_eq!(*doc(&s), before);
}

/// A refused load changes nothing, a floating selection included: its piece stays where the user moved it and no Move
/// step is added. A load that goes through drops the piece first, as every command does.
#[test]
fn a_refused_load_leaves_a_floating_selection_floating() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 200, "height": 100})).unwrap();
    s.execute("type.paragraphStyle.new", json!({"name": "Head", "attrs": {"align": "right"}, "fromSelection": false})).unwrap();
    s.execute("select.rect", json!({"x": 2, "y": 2, "width": 6, "height": 6})).unwrap();
    s.execute("select.float", json!({"dx": 1})).unwrap();
    let (own, states) = (doc(&s).clone(), steps(&s));
    let known = file(&[("Head", "center")]);
    let garbage = json!({"data": photocraft_paint::tile::b64_encode(b"not a psd")});
    let character = "type.characterStyle.load";
    let refused = [
        (LOAD, known.clone(), "duplicates without a choice"),
        (LOAD, file(&[]), "no style to load"),
        (LOAD, garbage.clone(), "unreadable data"),
        (character, garbage, "unreadable data"),
    ];
    for (cmd, params, why) in refused {
        s.execute(cmd, params).unwrap_err();
        let st = s.active().unwrap();
        assert!(photocraft_engine_core::float_cmds::floating(st).is_some(), "{cmd}, {why}: the piece still floats");
        assert_eq!(st.history.entries().len(), states, "{cmd}, {why}: no History step");
        assert_eq!(*st.doc, own, "{cmd}, {why}");
    }
    s.execute(LOAD, with(known, "skip")).unwrap();
    let st = s.active().unwrap();
    assert!(photocraft_engine_core::float_cmds::floating(st).is_none(), "a load that goes through drops the piece");
    assert!(st.history.entries().len() > states);
}
