use serde_json::json;

#[test]
fn paragraph_copies_append_with_distinct_names_without_restyling_text() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 100, "height": 50})).unwrap();
    s.execute("type.create", json!({"text": "Title", "x": 8, "y": 25})).unwrap();
    let style = s.execute("type.paragraphStyle.new", json!({"name": "Heading", "attrs": {"align": "center", "size": 20}, "apply": true})).unwrap();
    let id = style["id"].as_u64().unwrap() as u32;
    let before = s.active().unwrap().doc.clone();
    let original = before.text_styles.para_style(id).unwrap();

    for name in ["Basic Paragraph  Copy 1", "Basic Paragraph  Copy 1  Copy 2"] {
        let copy = s.execute("type.paragraphStyle.duplicate", json!({"id": 0})).unwrap();
        assert_eq!(copy["name"], name);
        assert_eq!(s.active().unwrap().doc.text_styles.paragraph.last().unwrap().name, name);
    }
    for _ in 0..3 {
        s.execute("type.paragraphStyle.duplicate", json!({"id": id})).unwrap();
        let doc = &s.active().unwrap().doc;
        let copy = doc.text_styles.paragraph.last().unwrap();
        assert_eq!(copy.para_attrs, original.para_attrs);
        assert_eq!(copy.char_attrs, original.char_attrs);
        assert_eq!(doc.text_styles.paragraph.iter().filter(|p| p.name == copy.name).count(), 1);
        assert_eq!(doc.layers, before.layers);
    }
}
