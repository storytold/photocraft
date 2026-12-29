//! #28284: the set of Save Default Type Styles is a file in the preset store, so it survives a restart.

use serde_json::{Value, json};

use photocraft_doc::TextStyles;
use photocraft_doc::text_styles::{CharacterStyleDef, ParagraphStyleDef};

use crate::Session;
use crate::preset_store::{MAX_TYPE_STYLES, MAX_TYPE_STYLES_BYTES, MemBackend, PresetBackend, PresetStoreExt, TYPE_STYLES_FILE, open};

const SAVE: &str = "type.saveDefaultTypeStyles";
const LOAD: &str = "type.loadDefaultTypeStyles";

/// A session, with `store` attached when given, whose document has a type layer and `styles`.
fn session(store: Option<&MemBackend>, styles: TextStyles) -> Session {
    let mut s = crate::session();
    if let Some(store) = store {
        assert!(s.attach_preset_store(open(Box::new(store.clone()))).is_empty());
    }
    s.execute("file.new", json!({"width": 60, "height": 40})).unwrap();
    s.execute("type.create", json!({"text": "A", "x": 5, "y": 20})).unwrap();
    set_styles(&mut s, styles);
    s
}

fn set_styles(s: &mut Session, styles: TextStyles) {
    s.edit("styles", |doc, _| {
        doc.text_styles = styles;
        Ok(())
    })
    .unwrap();
}

fn named(name: &str) -> TextStyles {
    let attrs = |v: Value| v.as_object().unwrap().clone();
    TextStyles {
        character: vec![CharacterStyleDef { id: 1, name: name.into(), attrs: attrs(json!({"size_pt": 40.5, "underline": true})), ..Default::default() }],
        paragraph: vec![ParagraphStyleDef {
            id: 1,
            name: name.into(),
            para_attrs: attrs(json!({"align": "Center"})),
            char_attrs: attrs(json!({"size_pt": 48.0})),
        }],
        ..Default::default()
    }
}

fn styles(s: &Session) -> &TextStyles {
    &s.active().unwrap().doc.text_styles
}

#[test]
fn a_restarted_session_loads_the_saved_file_as_it_is_now() {
    let store = MemBackend::default();
    let mut s = session(Some(&store), named("Big"));
    assert_eq!(s.execute(SAVE, json!({})).unwrap()["written"], true);
    // A save that fails leaves the earlier set.
    let one = named("Many").character.remove(0);
    set_styles(&mut s, TextStyles { character: vec![one; MAX_TYPE_STYLES + 1], ..Default::default() });
    assert!(s.execute(SAVE, json!({})).is_err());
    drop(s);

    let mut s = session(Some(&store), TextStyles::default());
    assert_eq!(s.execute(LOAD, json!({})).unwrap()["loaded"], true);
    assert_eq!(*styles(&s), named("Big"));
    // The question about existing names counts the file's styles too (#28285).
    let counts = crate::type_extra_cmds::default_style_counts(&s).unwrap();
    assert_eq!((counts.character.existing, counts.paragraph.existing), (1, 1));

    // The file changes while this session runs.
    set_styles(&mut s, TextStyles::default());
    let good = store.read(TYPE_STYLES_FILE, MAX_TYPE_STYLES_BYTES).unwrap();
    let before = s.active().unwrap().doc.clone();
    for bad in [good[..good.len() / 2].to_vec(), b"{}".to_vec(), vec![b' '; MAX_TYPE_STYLES_BYTES as usize + 1]] {
        store.write(TYPE_STYLES_FILE, &bad).unwrap();
        let error = s.execute(LOAD, json!({})).unwrap_err().to_string();
        assert!(error.contains(TYPE_STYLES_FILE), "{error}");
        assert_eq!(s.active().unwrap().doc, before);
    }
    store.remove(TYPE_STYLES_FILE).unwrap();
    assert_eq!(s.execute(LOAD, json!({})).unwrap()["reason"], "noSavedStyles");
}

/// The desktop app attaches its store a moment after the start.
#[test]
fn a_set_saved_without_a_store_says_so_and_is_written_when_one_is_attached() {
    let store = MemBackend::default();
    let mut s = session(None, named("Early"));
    assert_eq!(s.execute(SAVE, json!({})).unwrap()["written"], false);
    assert!(s.attach_preset_store(open(Box::new(store.clone()))).is_empty());

    let mut s = session(Some(&store), TextStyles::default());
    assert_eq!(s.execute(LOAD, json!({})).unwrap()["loaded"], true);
    assert_eq!(*styles(&s), named("Early"));
}
