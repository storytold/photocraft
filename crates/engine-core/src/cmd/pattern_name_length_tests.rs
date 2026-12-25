use super::*;

#[test]
fn pattern_rename_limits_the_reply_and_both_copies_to_240_characters() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 16})).unwrap();
    s.execute("layer.newFillLayer.pattern", json!({"pattern": "Checkerboard"})).unwrap();
    let id = s.active().unwrap().doc.patterns[0].id.clone();
    let limit = format!("{}桜", "A".repeat(239));
    for (typed, expected) in [(format!("{limit}extra"), limit.as_str()), ("Tile".to_owned(), "Tile")] {
        let reply = s.execute("pattern.presets.edit", json!({"action": "rename", "preset": id, "name": typed})).unwrap();
        assert_eq!(reply["name"], expected, "returned name");
        assert_eq!(library_pattern(&s, &id).unwrap().name, expected);
        assert_eq!(s.active().unwrap().doc.patterns[0].name, expected);
    }
    let blank = format!("{}x", " ".repeat(240));
    assert!(s.execute("pattern.rename", json!({"pattern": id, "name": blank})).is_err());
    assert_eq!(library_pattern(&s, &id).unwrap().name, "Tile");
}
