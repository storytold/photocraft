use serde_json::json;

#[test]
fn lock_all_refuses_copying_a_selection_but_allows_an_unlocked_whole_copy() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 12, "height": 12})).unwrap();
    s.execute("layer.new.layerFromBackground", json!({"name": "Source"})).unwrap();
    s.execute("layer.lockLayers", json!({"all": true})).unwrap();
    s.execute("select.rect", json!({"x": 2, "y": 2, "width": 4, "height": 4})).unwrap();
    let d = s.active().unwrap();
    let (before, steps, source) = (d.doc.clone(), d.history.past_len(), d.active_layer.unwrap());

    let error = s.execute("layer.new.layerViaCopy", json!({})).unwrap_err().to_string();
    assert!(error.contains("Source") && error.contains("locked"), "{error}");
    let d = s.active().unwrap();
    assert_eq!(d.doc, before);
    assert_eq!(d.history.past_len(), steps);
    assert_eq!(d.active_layer, Some(source));

    s.execute("select.deselect", json!({})).unwrap();
    s.execute("layer.new.layerViaCopy", json!({})).unwrap();
    let d = s.active().unwrap();
    let copy = d.doc.layer(d.active_layer.unwrap()).unwrap();
    assert_eq!(copy.name, "Source copy");
    assert_eq!(copy.locks, photocraft_doc::Locks::default());
    assert!(d.doc.layer(source).unwrap().locks.all);
}
