//! #18324: replacing missing fonts one by one adds a History state named "Replace Fonts", and replacing all of them
//! adds one named "Replace All Missing Fonts", as the reference application names them, instead of "Replace Missing
//! Fonts" for both. A run that replaces nothing adds no state.

use serde_json::{Value, json};

use crate::Session;

const MISSING: &str = "No Such Font Family";

/// A document with one type layer set in `font`.
fn session(font: &str) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 300, "height": 120})).unwrap();
    s.execute("type.create", json!({"x": 20, "y": 70, "text": "Ab", "size": 36})).unwrap();
    s.execute("type.setStyle", json!({"font": font})).unwrap();
    s
}

/// How many History states there are, and the name of the newest.
fn history(s: &Session) -> (usize, Option<String>) {
    let history = &s.active().unwrap().history;
    (history.past_len(), history.undo_label().map(String::from))
}

/// Runs `cmd` on a document whose type layer uses a missing font, and returns the states it added with the name of
/// the newest and the command's `replaced` count.
fn run(cmd: &str, params: Value) -> (usize, Option<String>, Value) {
    let mut s = session(MISSING);
    let states = history(&s).0;
    let replaced = s.execute(cmd, params).unwrap()["replaced"].clone();
    let (now, name) = history(&s);
    (now - states, name, replaced)
}

#[test]
fn replacing_a_font_from_the_map_adds_one_state_named_replace_fonts() {
    let (added, name, replaced) = run("type.resolveMissingFonts", json!({"map": {MISSING: "JetBrains Mono"}}));
    assert_eq!((added, name.as_deref(), replaced), (1, Some("Replace Fonts"), json!(1)));
}

#[test]
fn replacing_all_adds_one_state_named_replace_all_missing_fonts() {
    let (added, name, replaced) = run("type.replaceAllMissingFonts", json!({}));
    assert_eq!((added, name.as_deref(), replaced), (1, Some("Replace All Missing Fonts"), json!(1)));
}

#[test]
fn a_run_that_replaces_nothing_adds_no_state() {
    // No font is missing.
    for (cmd, params) in [("type.replaceAllMissingFonts", json!({})), ("type.resolveMissingFonts", json!({"map": {MISSING: "JetBrains Mono"}}))] {
        let mut s = session("JetBrains Mono");
        let before = history(&s);
        assert_eq!(s.execute(cmd, params).unwrap()["replaced"], 0, "{cmd}");
        assert_eq!(history(&s), before, "{cmd}");
    }
    // A font is missing, but the map does not replace it.
    for map in [json!({}), json!({"Some Other Family": "JetBrains Mono"})] {
        let mut s = session(MISSING);
        let before = history(&s);
        let r = s.execute("type.resolveMissingFonts", json!({"map": map})).unwrap();
        assert_eq!((&r["missing"], &r["replaced"]), (&json!([MISSING]), &json!(0)), "{map}");
        assert_eq!(history(&s), before, "{map}");
    }
}

/// #18328: the missing runs are reported in characters, not bytes, however many multi-byte characters come before them
/// and however many runs there are.
#[test]
fn missing_font_ranges_count_characters_across_several_runs() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 300, "height": 120})).unwrap();
    s.execute("type.create", json!({"x": 20, "y": 70, "text": "é€ab€é", "size": 36})).unwrap();
    s.execute("type.setStyle", json!({"font": MISSING, "range": [2, 4]})).unwrap();
    s.execute("type.setStyle", json!({"font": MISSING, "range": [5, 6]})).unwrap();
    let doc = &s.active().unwrap().doc;
    let layer = doc.walk().into_iter().find_map(|(_, _, l)| match &l.content {
        photocraft_doc::LayerContent::Text(t) => Some(t.clone()),
        _ => None,
    });
    assert_eq!(super::missing_font_ranges(&layer.unwrap()), vec![(2, 4), (5, 6)]);
}
