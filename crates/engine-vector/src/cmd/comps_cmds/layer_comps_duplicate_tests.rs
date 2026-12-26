use serde_json::json;

#[test]
fn duplicating_a_copy_numbers_it_and_undo_restores_the_marker() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    s.execute("layerComp.new", json!({"name":"A", "comment":"draft", "position":false})).unwrap();
    s.execute("layerComp.new", json!({"name":"B"})).unwrap();
    let first = s.execute("layerComp.duplicate", json!({"comp":"A"})).unwrap()["comp"].as_u64().unwrap() as u32;
    let second = s.execute("layerComp.duplicate", json!({"comp":first})).unwrap()["comp"].as_u64().unwrap() as u32;
    let doc = &s.active().unwrap().doc;
    let names: Vec<_> = doc.layer_comps.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["A", "A copy", "A copy 2", "B"]);
    assert_eq!(doc.last_applied_comp, Some(second));
    let copy = doc.comp(second).unwrap();
    assert_eq!(copy.comment, doc.layer_comps[0].comment);
    assert!(!copy.apply_position);
    assert!(s.undo());
    let doc = &s.active().unwrap().doc;
    assert!(doc.comp(second).is_none());
    assert_eq!(doc.last_applied_comp, Some(first));
}
