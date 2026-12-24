use serde_json::json;

#[test]
fn inline_rename_stops_at_a_character_boundary_and_allows_duplicate_names() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    let prefix = format!("{}界", "é".repeat(63));
    let long = "Original".repeat(12);
    s.execute("layerComp.new", json!({"name": prefix})).unwrap();
    let comp = s.execute("layerComp.new", json!({"name": long})).unwrap()["comp"].clone();
    let past = s.active().unwrap().history.past_len();

    s.execute("layerComp.rename", json!({"comp": comp, "name": format!("{prefix} extra")})).unwrap();

    let st = s.active().unwrap();
    assert_eq!(st.doc.layer_comps[1].name, prefix);
    assert_eq!(st.doc.layer_comps[0].name, prefix);
    assert_eq!(st.history.past_len(), past + 1);
    assert_eq!(st.history.undo_label(), Some("Layer Comp Options"));
    assert!(s.undo());
    assert_eq!(s.active().unwrap().doc.layer_comps[1].name, long);
}
