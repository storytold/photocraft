//! Window › Patterns › New Pattern puts the new pattern right after the selected one, in that pattern's group
//! (#31578). `pattern.presets.new` takes the place as `after`; without it (nothing selected, or a group selected)
//! the new pattern lands where it did before: at the end of the named `group`, or of the trailing "Patterns" group.

use serde_json::{Value, json};

use crate::Session;
use crate::prefs::SavedPrefsExt;

fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 16})).unwrap();
    s
}

fn id_of(s: &Session, name: &str) -> String {
    crate::pattern_cmds::resolve(s, name).expect("a library pattern").id
}

/// Every group as (name, its patterns' names), in the order `pattern.presets.list` gives.
fn layout(s: &mut Session) -> Vec<(String, Vec<String>)> {
    let v = s.execute("pattern.presets.list", json!({})).unwrap();
    v["groups"]
        .as_array()
        .unwrap()
        .iter()
        .map(|g| {
            let names = g["patterns"].as_array().unwrap().iter().map(|p| p["name"].as_str().unwrap().to_string()).collect();
            (g["name"].as_str().unwrap().to_string(), names)
        })
        .collect()
}

fn group(s: &mut Session, name: &str) -> Option<Vec<String>> {
    layout(s).into_iter().find(|(g, _)| g == name).map(|(_, items)| items)
}

fn names(list: &[&str]) -> Vec<String> {
    list.iter().map(|n| (*n).to_string()).collect()
}

fn new_pattern(s: &mut Session, extra: Value) -> String {
    let mut p = json!({"name": "Mine", "rect": [0, 0, 8, 8]});
    if let (Some(p), Some(extra)) = (p.as_object_mut(), extra.as_object()) {
        p.extend(extra.clone());
    }
    let r = s.execute("pattern.presets.new", p).unwrap();
    r["pattern"].as_str().unwrap().to_string()
}

/// The measured case: with the first of the three Textures patterns selected, the new one comes second.
#[test]
fn a_new_pattern_after_the_first_of_three_comes_second_in_its_group() {
    let mut s = session();
    let bricks = id_of(&s, "Bricks");
    new_pattern(&mut s, json!({"after": bricks}));
    assert_eq!(group(&mut s, "Textures"), Some(names(&["Bricks", "Mine", "Weave", "Paper Noise"])));
    assert_eq!(group(&mut s, "Patterns"), None, "no trailing group is made for a placed pattern");
}

/// The issue's case: Weave in Textures selected.
#[test]
fn a_new_pattern_lands_right_after_the_selected_pattern_by_id_or_name() {
    for key in ["id", "name"] {
        let mut s = session();
        let after = if key == "id" { id_of(&s, "Weave") } else { "Weave".to_string() };
        new_pattern(&mut s, json!({"after": after}));
        assert_eq!(group(&mut s, "Textures"), Some(names(&["Bricks", "Weave", "Mine", "Paper Noise"])), "by {key}");
        assert_eq!(group(&mut s, "Geometric").map(|g| g.len()), Some(4), "by {key}: other groups are unchanged");
    }
}

#[test]
fn a_new_pattern_after_the_last_of_a_group_ends_that_group() {
    let mut s = session();
    let last = id_of(&s, "Paper Noise");
    new_pattern(&mut s, json!({"after": last}));
    assert_eq!(group(&mut s, "Textures"), Some(names(&["Bricks", "Weave", "Paper Noise", "Mine"])));
}

#[test]
fn a_new_pattern_after_a_defined_pattern_goes_between_defined_ones() {
    let mut s = session();
    let first = new_pattern(&mut s, json!({"name": "First", "rect": [0, 0, 4, 4]}));
    new_pattern(&mut s, json!({"name": "Second", "rect": [0, 0, 5, 5]}));
    new_pattern(&mut s, json!({"name": "Third", "rect": [0, 0, 6, 6], "after": first}));
    assert_eq!(group(&mut s, "Patterns"), Some(names(&["First", "Third", "Second"])));
}

/// Not measured, kept as before: nothing selected, so the command gets no place.
#[test]
fn with_nothing_selected_a_new_pattern_still_ends_the_trailing_patterns_group() {
    let mut s = session();
    let before = layout(&mut s);
    new_pattern(&mut s, json!({}));
    let after = layout(&mut s);
    assert_eq!(after[..before.len()], before[..], "the existing groups are unchanged");
    assert_eq!(after.last(), Some(&("Patterns".to_string(), names(&["Mine"]))));
    new_pattern(&mut s, json!({"name": "Other", "rect": [0, 0, 5, 5]}));
    assert_eq!(group(&mut s, "Patterns"), Some(names(&["Mine", "Other"])));
}

/// Not measured, kept as before: a group selected names the group, and the new pattern ends it.
#[test]
fn with_a_group_named_a_new_pattern_still_ends_that_group() {
    let mut s = session();
    new_pattern(&mut s, json!({"group": "Textures"}));
    assert_eq!(group(&mut s, "Textures"), Some(names(&["Bricks", "Weave", "Paper Noise", "Mine"])));
    new_pattern(&mut s, json!({"name": "Other", "rect": [0, 0, 5, 5], "group": "Custom"}));
    assert_eq!(layout(&mut s).last(), Some(&("Custom".to_string(), names(&["Other"]))));
}

/// An `after` that names no pattern in a group (deleted, never there, a group's name, not text) places the new pattern
/// as if it were left out; with a `group` too, that group is the fallback.
#[test]
fn an_after_that_names_no_grouped_pattern_keeps_the_old_place() {
    let stale = {
        let mut s = session();
        let gone = new_pattern(&mut s, json!({"name": "Gone"}));
        s.execute("pattern.presets.edit", json!({"action": "delete", "preset": gone})).unwrap();
        gone
    };
    for after in [json!(stale), json!("no such pattern"), json!(""), json!("Textures"), json!(5), json!(["Weave"])] {
        let mut s = session();
        new_pattern(&mut s, json!({"after": after}));
        assert_eq!(group(&mut s, "Patterns"), Some(names(&["Mine"])), "after {after}");
        assert_eq!(group(&mut s, "Textures"), Some(names(&["Bricks", "Weave", "Paper Noise"])), "after {after}");

        let mut s = session();
        new_pattern(&mut s, json!({"after": after, "group": "Geometric"}));
        assert_eq!(group(&mut s, "Geometric").and_then(|g| g.last().cloned()).as_deref(), Some("Mine"), "after {after} with a group");
    }
}

/// A selected pattern places the new one in its own group, whatever `group` says.
#[test]
fn after_wins_over_group() {
    let mut s = session();
    let weave = id_of(&s, "Weave");
    new_pattern(&mut s, json!({"after": weave, "group": "Geometric"}));
    assert_eq!(group(&mut s, "Textures"), Some(names(&["Bricks", "Weave", "Mine", "Paper Noise"])));
    assert_eq!(group(&mut s, "Geometric").map(|g| g.len()), Some(4));
}

/// The place is in the saved presets, so it is still there after a restart (the library's patterns are saved by the
/// preset store, which a test session does not have: they are handed over as they were).
#[test]
fn the_new_place_is_still_there_after_a_restart() {
    let mut s = session();
    let bricks = id_of(&s, "Bricks");
    new_pattern(&mut s, json!({"after": bricks}));
    let mut t = crate::session();
    t.load_prefs_json(&s.prefs_value().to_string()).unwrap();
    t.patterns = s.patterns.clone();
    assert_eq!(group(&mut t, "Textures"), Some(names(&["Bricks", "Mine", "Weave", "Paper Noise"])));
}
