//! #28230: a brush preset saved with Include Pattern keeps a library pattern and hands it to the shell when picked.

use serde_json::json;

#[test]
fn a_preset_saved_with_a_pattern_brings_it_and_others_do_not() {
    let mut s = crate::session();
    let pattern = s.patterns.items[1].clone();
    s.execute("brush.presets.save", json!({"name": "With", "pattern": pattern.name})).unwrap();
    s.execute("brush.presets.save", json!({"name": "Without"})).unwrap();

    s.execute("tools.setBrush", json!({"preset": "With"})).unwrap();
    assert_eq!(s.tools.picked_pattern, Some(pattern.id.clone()), "named by name, kept by id");
    // The shell takes the pattern after each command it runs.
    s.tools.picked_pattern.take();
    s.execute("tools.setBrush", json!({"preset": "Without"})).unwrap();
    assert_eq!(s.tools.picked_pattern, None);

    // A script picks several presets in one command, before the shell takes anything: a pick without a pattern
    // leaves the pending one, and the last pick with a pattern wins.
    s.execute("tools.setBrush", json!({"preset": "With"})).unwrap();
    s.execute("tools.setBrush", json!({"preset": "Without"})).unwrap();
    assert_eq!(s.tools.picked_pattern, Some(pattern.id.clone()), "a later pick without a pattern keeps the pending one");

    // A pick whose pattern the library lost since the save does not replace the pending one either: the shell would
    // drop it, and the earlier pick's pattern would be lost with it.
    s.tools.picked_pattern.take();
    let gone = s.patterns.items[2].clone();
    s.execute("brush.presets.save", json!({"name": "Gone", "pattern": gone.name})).unwrap();
    s.patterns.items.retain(|p| p.id != gone.id);
    s.execute("tools.setBrush", json!({"preset": "With"})).unwrap();
    s.execute("tools.setBrush", json!({"preset": "Gone"})).unwrap();
    assert_eq!(s.tools.picked_pattern, Some(pattern.id), "a pattern the library no longer has keeps the pending one");

    let presets = s.tools.presets.len();
    for refused in [json!("no such pattern"), json!(true)] {
        assert!(s.execute("brush.presets.save", json!({"name": "Lost", "pattern": refused})).is_err());
    }
    assert_eq!(s.tools.presets.len(), presets, "a refused save stores nothing");
}
