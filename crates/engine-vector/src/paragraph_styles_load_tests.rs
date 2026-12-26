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

/// The bytes of a file with the paragraph styles `styles`, one of them named as the base style, and a character style.
fn file(styles: &[(&str, &str)]) -> Value {
    let mut s = crate::session();
    document(&mut s, styles);
    s.execute("type.paragraphStyle.new", json!({"name": "Basic Paragraph", "attrs": {"align": "right"}, "fromSelection": false})).unwrap();
    s.execute("type.characterStyle.new", json!({"name": "Loud", "attrs": {"size": 40}, "fromSelection": false})).unwrap();
    let bytes = photocraft_io::export(doc(&s), "psd", &Default::default()).unwrap().bytes;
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

fn text_align(s: &Session, layer: u64) -> TextAlign {
    let LayerContent::Text(t) = &doc(s).layer(LayerId(layer)).unwrap().content else { panic!("type") };
    t.paragraph_runs()[0].style.align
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
        assert_eq!(text_align(&s, layer), TextAlign::Right);
        let (own, before) = (doc(&s).clone(), steps(&s));

        let refusal = s.execute(LOAD, source.clone()).unwrap_err().to_string();
        assert!(refusal.contains("1 of the file are unique and 1 are duplicates"), "{refusal}");
        assert_eq!(*doc(&s), own);

        s.execute(LOAD, with(source.clone(), if replace { "replace" } else { "skip" })).unwrap();
        let (name, align) = if replace { ("Center", TextAlign::Center) } else { ("Right", TextAlign::Right) };
        assert_eq!(aligns(&s), [("Head", name), ("New", "Right")]);
        assert_eq!(text_align(&s, layer), align);
        assert_eq!(steps(&s) - before, usize::from(replace));
        if replace {
            s.execute("edit.undo", json!({})).unwrap();
            assert_eq!(text_align(&s, layer), TextAlign::Right);
            assert_eq!(aligns(&s)[0], ("Head", "Right"));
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
