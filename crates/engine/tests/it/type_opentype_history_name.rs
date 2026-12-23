//! #27153: an OpenType entry on type layers that aren't being edited is Set Character Style in
//! History, as in the reference application. Inside a text edit it is part of Edit Type Layer.

use photocraft_doc::{LayerContent, LayerId, TextLayer};
use photocraft_engine::Session;
use serde_json::{Value, json};

/// Inter with `ss01` renamed `hkna` and `ss02` renamed `ital`: Kana and Roman Italics need a font
/// that has these features.
const JAPANESE_FONT: &str = "OpenType History Test";

fn register_font() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let renames: [(&[u8; 4], &[u8; 4]); 2] = [(b"ss01", b"hkna"), (b"ss02", b"ital")];
        let font = photocraft_testkit::fonts::face_with_features(&photocraft_text::fonts::INTER_REGULAR, JAPANESE_FONT, &renames).unwrap();
        assert_eq!(photocraft_text::shared().lock().unwrap().fonts.register_font_data(font), [JAPANESE_FONT]);
    });
}

fn session() -> Session {
    register_font();
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 400, "height": 240, "background": "white"})).unwrap();
    s
}

fn add_type(s: &mut Session, extra: Value) -> LayerId {
    let mut p = json!({"text": "office 1/2", "x": 20, "y": 80, "size": 24, "font": JAPANESE_FONT, "language": "ja"});
    for (key, value) in extra.as_object().unwrap() {
        p[key] = value.clone();
    }
    LayerId(s.execute("type.create", p).unwrap()["layer"].as_u64().unwrap())
}

fn entries(s: &Session) -> Vec<String> {
    s.active().unwrap().history.entries()
}

fn text(s: &Session, id: LayerId) -> TextLayer {
    match &s.active().unwrap().doc.layer(id).unwrap().content {
        LayerContent::Text(t) => t.clone(),
        other => panic!("not type: {other:?}"),
    }
}

/// Whether the character at byte `at` has the OpenType feature `tag` turned on.
fn has(s: &Session, id: LayerId, at: usize, tag: &str) -> bool {
    let mut end = 0;
    let run = text(s, id).char_runs().into_iter().find(|r| {
        end += r.len;
        at < end
    });
    run.unwrap().style.features.iter().any(|f| f.tag == tag && f.value > 0)
}

/// Every entry of Type > OpenType but Proportional Metrics, which is always greyed.
fn entry_ids() -> Vec<&'static str> {
    let ids: Vec<&str> = photocraft_engine::commands::command_specs().iter().map(|s| s.id).filter(|id| id.starts_with("type.openType.")).collect();
    assert!(ids.len() >= 46, "11 features, Proportional Metrics, 2 Japanese features, 3 Japanese forms, 9 numerals, 20 sets");
    ids.into_iter().filter(|id| *id != "type.openType.proportionalMetrics").collect()
}

#[test]
fn every_opentype_entry_on_a_selected_layer_adds_one_set_character_style_state() {
    for entry in entry_ids() {
        // A document each: History keeps only the last 50 states.
        let mut s = session();
        let id = add_type(&mut s, json!({}));
        for time in ["first", "second"] {
            let before = entries(&s);
            s.execute(entry, json!({"layers": [id.0]})).unwrap_or_else(|e| panic!("{entry}: {e}"));
            let after = entries(&s);
            assert_eq!(after[..before.len()], before[..], "{entry}, {time} time");
            assert_eq!(after[before.len()..], ["Set Character Style"], "{entry}, {time} time");
        }
    }
}

#[test]
fn turning_a_feature_on_and_off_adds_the_same_name_twice() {
    let mut s = session();
    let id = add_type(&mut s, json!({}));
    let before = entries(&s).len();
    s.execute("type.openType.ordinals", json!({"layers": [id.0]})).unwrap();
    assert!(has(&s, id, 0, "ordn"));
    // The Character panel's button says which way it goes.
    s.execute("type.openType.ordinals", json!({"layers": [id.0], "on": false})).unwrap();
    assert!(!has(&s, id, 0, "ordn"));
    assert_eq!(entries(&s)[before..], ["Set Character Style", "Set Character Style"]);
}

#[test]
fn two_selected_type_layers_are_one_state_and_one_undo_restores_both() {
    let mut s = session();
    let (a, b) = (add_type(&mut s, json!({})), add_type(&mut s, json!({"y": 160})));
    s.execute("layer.select", json!({"layer": a.0, "mode": "replace"})).unwrap();
    s.execute("layer.select", json!({"layer": b.0, "mode": "add"})).unwrap();
    let before = entries(&s).len();
    s.execute("type.openType.fractions", json!({"layers": [a.0, b.0]})).unwrap();
    assert_eq!(entries(&s)[before..], ["Set Character Style"]);
    assert!(has(&s, a, 0, "frac") && has(&s, b, 0, "frac"));
    assert!(s.undo());
    assert!(!has(&s, a, 0, "frac") && !has(&s, b, 0, "frac"));
    assert_eq!(entries(&s).len(), before, "nothing else to undo");
}

/// The Type tool sends the edited layer, the selected characters and the edit's own key with every
/// command.
#[test]
fn an_entry_chosen_first_in_a_text_edit_is_part_of_one_edit_type_layer() {
    let mut s = session();
    let id = add_type(&mut s, json!({}));
    let (before, original) = (entries(&s).len(), text(&s, id));
    s.execute("type.openType.fractions", json!({"layer": id.0, "range": [7, 10], "coalesce": "type-1"})).unwrap();
    assert!(has(&s, id, 7, "frac") && !has(&s, id, 0, "frac"), "only the selected characters");
    s.execute("type.openType.numerals.oldstyle", json!({"layer": id.0, "range": [7, 10], "coalesce": "type-1"})).unwrap();
    s.execute("type.openType.japanese78", json!({"layer": id.0, "range": [0, 2], "coalesce": "type-1"})).unwrap();
    s.execute("type.openType.kana", json!({"layer": id.0, "range": [0, 2], "coalesce": "type-1"})).unwrap();
    s.execute("type.edit", json!({"layer": id.0, "text": "office 3/4", "coalesce": "type-1"})).unwrap();
    assert_eq!(entries(&s)[before..], ["Edit Type Layer"]);
    assert!(s.undo());
    assert_eq!(text(&s, id), original, "one Undo takes the whole edit back");
}

#[test]
fn each_kind_of_entry_opens_an_edit_under_the_edits_name() {
    for entry in ["type.openType.fractions", "type.openType.numerals.lining", "type.openType.japaneseExpert", "type.openType.romanItalics"] {
        // Without a selection the entry covers the whole edited layer.
        for range in [Some([0, 6]), None] {
            let mut s = session();
            let id = add_type(&mut s, json!({}));
            let before = entries(&s).len();
            let mut p = json!({"layer": id.0, "coalesce": "type-1"});
            if let Some(range) = range {
                p["range"] = json!(range);
            }
            s.execute(entry, p).unwrap();
            assert_eq!(entries(&s)[before..], ["Edit Type Layer"], "{entry}, {range:?}");
        }
    }
}

/// A size or colour chosen before it opened the edit's state as Set Character Style.
#[test]
fn an_entry_chosen_after_a_size_in_the_same_edit_leaves_one_edit_type_layer() {
    let mut s = session();
    let id = add_type(&mut s, json!({}));
    let before = entries(&s).len();
    s.execute("type.setStyle", json!({"layer": id.0, "range": [7, 10], "size": 30, "coalesce": "type-1"})).unwrap();
    s.execute("type.openType.fractions", json!({"layer": id.0, "range": [7, 10], "coalesce": "type-1"})).unwrap();
    assert_eq!(entries(&s)[before..], ["Edit Type Layer"]);
    // A size on its own, outside this edit, keeps its name.
    s.execute("type.setStyle", json!({"layer": id.0, "size": 40})).unwrap();
    s.execute("type.openType.fractions", json!({"layer": id.0, "range": [0, 3], "coalesce": "type-2"})).unwrap();
    assert_eq!(entries(&s)[before..], ["Edit Type Layer", "Set Character Style", "Edit Type Layer"]);
}

/// Without a typing session's key it is no text edit, also with one layer, a range and a key of the
/// script's own.
#[test]
fn a_script_that_names_one_layer_gets_set_character_style() {
    let mut s = session();
    let id = add_type(&mut s, json!({}));
    let before = entries(&s).len();
    s.execute("type.openType.swash", json!({"layer": id.0})).unwrap();
    s.execute("type.openType.fractions", json!({"layer": id.0, "range": [7, 10]})).unwrap();
    s.execute("type.openType.ordinals", json!({"layer": id.0, "range": [7, 10], "coalesce": "batch"})).unwrap();
    assert_eq!(entries(&s)[before..], ["Set Character Style", "Set Character Style", "Set Character Style"]);
}

#[test]
fn a_new_type_layer_still_being_typed_keeps_new_type_layer() {
    let mut s = session();
    let before = entries(&s).len();
    let id = add_type(&mut s, json!({"coalesce": "type-1"}));
    s.execute("type.setStyle", json!({"layer": id.0, "range": [7, 10], "size": 30, "coalesce": "type-1"})).unwrap();
    for entry in ["type.openType.fractions", "type.openType.numerals.oldstyle", "type.openType.japanese78", "type.openType.kana"] {
        s.execute(entry, json!({"layer": id.0, "range": [7, 10], "coalesce": "type-1"})).unwrap();
    }
    assert_eq!(entries(&s)[before..], ["New Type Layer"]);
}
