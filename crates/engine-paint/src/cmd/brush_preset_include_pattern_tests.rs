//! #28230: a brush preset saved with Include Pattern keeps a library pattern and hands it to the shell when picked.

use serde_json::json;

#[test]
fn a_preset_saved_with_a_pattern_brings_it_and_others_do_not() {
    let mut s = crate::session();
    let pattern = s.patterns.items[1].clone();
    s.execute("brush.presets.save", json!({"name": "With", "pattern": pattern.name})).unwrap();
    s.execute("brush.presets.save", json!({"name": "Without"})).unwrap();

    s.execute("tools.setBrush", json!({"preset": "With"})).unwrap();
    assert_eq!(s.tools.picked_pattern, Some(pattern.id), "named by name, kept by id");
    s.execute("tools.setBrush", json!({"preset": "Without"})).unwrap();
    assert_eq!(s.tools.picked_pattern, None);

    let presets = s.tools.presets.len();
    for refused in [json!("no such pattern"), json!(true)] {
        assert!(s.execute("brush.presets.save", json!({"name": "Lost", "pattern": refused})).is_err());
    }
    assert_eq!(s.tools.presets.len(), presets, "a refused save stores nothing");
}
