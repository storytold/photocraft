//! #18323: Type › Replace All Missing Fonts and Resolve Missing Fonts… are enabled in any open
//! document, including one with no type layers, and quietly do nothing when nothing is missing.

use serde_json::json;

use crate::{EngineError, Session};

const MISSING: &str = "No Such Font Family";
const COMMANDS: [&str; 2] = ["type.replaceAllMissingFonts", "type.resolveMissingFonts"];

fn history(s: &Session) -> (usize, Option<String>) {
    let h = &s.active().unwrap().history;
    (h.past_len(), h.undo_label().map(String::from))
}

#[test]
fn enabled_in_a_document_without_text_layers_and_changes_nothing() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 300, "height": 120})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();

    for cmd in COMMANDS {
        assert_eq!(s.disabled_reason(cmd), None, "{cmd} disabled in a document without text layers");
        assert!(s.is_enabled(cmd), "{cmd}");
    }

    let doc_before = s.active().unwrap().doc.clone();
    let hist_before = history(&s);

    assert_eq!(s.execute("type.replaceAllMissingFonts", json!({})).unwrap(), json!({"missing": [], "replaced": 0}));
    assert_eq!(s.execute("type.resolveMissingFonts", json!({})).unwrap(), json!({"missing": [], "replaced": 0}));
    assert_eq!(s.execute("type.resolveMissingFonts", json!({"map": {MISSING: "JetBrains Mono"}})).unwrap(), json!({"missing": [], "replaced": 0}));

    assert_eq!(s.active().unwrap().doc, doc_before);
    assert_eq!(history(&s), hist_before);
}

#[test]
fn disabled_with_no_document_open() {
    let mut s = crate::session();
    for cmd in COMMANDS {
        assert!(!s.is_enabled(cmd), "{cmd}");
        assert!(s.disabled_reason(cmd).is_some(), "{cmd}");
        assert!(matches!(s.execute(cmd, json!({})), Err(EngineError::Disabled(..))), "{cmd}");
    }
}

#[test]
fn documents_with_text_layers_keep_their_behaviour() {
    // Installed font: enabled, changes nothing, adds no History state.
    let mut installed = crate::session();
    installed.execute("file.new", json!({"width": 300, "height": 120})).unwrap();
    installed.execute("type.create", json!({"x": 20, "y": 70, "text": "Ab", "size": 36})).unwrap();
    installed.execute("type.setStyle", json!({"font": "JetBrains Mono"})).unwrap();
    for cmd in COMMANDS {
        assert!(installed.is_enabled(cmd), "{cmd}");
    }
    let hist_before = history(&installed);
    let doc_before = installed.active().unwrap().doc.clone();
    assert_eq!(installed.execute("type.replaceAllMissingFonts", json!({})).unwrap(), json!({"missing": [], "replaced": 0}));
    assert_eq!(installed.execute("type.resolveMissingFonts", json!({})).unwrap(), json!({"missing": [], "replaced": 0}));
    assert_eq!(installed.active().unwrap().doc, doc_before);
    assert_eq!(history(&installed), hist_before);

    // Missing font: enabled, lists and replaces as before.
    let mut missing = crate::session();
    missing.execute("file.new", json!({"width": 300, "height": 120})).unwrap();
    missing.execute("type.create", json!({"x": 20, "y": 70, "text": "Ab", "size": 36})).unwrap();
    missing.execute("type.setStyle", json!({"font": MISSING})).unwrap();
    for cmd in COMMANDS {
        assert!(missing.is_enabled(cmd), "{cmd}");
    }
    let states = history(&missing).0;
    assert_eq!(missing.execute("type.resolveMissingFonts", json!({})).unwrap(), json!({"missing": [MISSING], "replaced": 0}));
    assert_eq!(history(&missing).0, states);
    let out = missing.execute("type.replaceAllMissingFonts", json!({})).unwrap();
    assert_eq!((&out["missing"], &out["replaced"]), (&json!([MISSING]), &json!(1)));
    assert_eq!(history(&missing), (states + 1, Some("Replace All Missing Fonts".into())));
}

#[test]
fn resolve_missing_fonts_query_reply_has_one_shape_whatever_the_document() {
    let keys = |s: &mut Session| {
        let r = s.execute("type.resolveMissingFonts", json!({})).unwrap();
        let mut k: Vec<String> = r.as_object().unwrap().keys().cloned().collect();
        k.sort();
        k
    };
    let mut none_missing = crate::session();
    none_missing.execute("file.new", json!({"width": 300, "height": 120})).unwrap();
    let mut some_missing = crate::session();
    some_missing.execute("file.new", json!({"width": 300, "height": 120})).unwrap();
    some_missing.execute("type.create", json!({"x": 20, "y": 70, "text": "Ab", "size": 36})).unwrap();
    some_missing.execute("type.setStyle", json!({"font": MISSING})).unwrap();
    assert_eq!(keys(&mut none_missing), keys(&mut some_missing));
}
