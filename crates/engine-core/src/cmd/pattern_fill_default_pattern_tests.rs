use serde_json::json;

use super::*;

#[test]
fn new_fill_layer_without_a_pattern_uses_the_first_library_pattern() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 30, "depth": 8})).unwrap();
    let first = s.patterns.items[0].id.clone();
    let other = s.patterns.items.iter().find(|p| p.id != first).unwrap().name.clone();
    s.execute("pattern.presets.select", json!({"pattern": other, "applyToLayer": false})).unwrap();
    assert_eq!(default_new_fill_id(&s), Some(first.clone()));
    let r = s.execute("layer.newFillLayer.pattern", json!({})).unwrap();
    assert_eq!(r["pattern"], json!(first));
}

#[test]
fn new_fill_layer_with_a_pattern_keeps_that_pattern() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 30, "depth": 8})).unwrap();
    let other = s.patterns.items[1].clone();
    let r = s.execute("layer.newFillLayer.pattern", json!({"pattern": other.name})).unwrap();
    assert_eq!(r["pattern"], json!(other.id));
}
