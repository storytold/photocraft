use serde_json::json;

#[test]
fn undo_copy_keeps_the_style_for_one_multi_layer_paste() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    let [source, a, b] = [(); 3].map(|_| {
        s.execute("layer.new.layer", json!({})).unwrap();
        s.active().unwrap().active_layer.unwrap()
    });
    s.execute("layer.setProps", json!({"layer":source.0, "opacity":0.4})).unwrap();
    s.execute("layer.select", json!({"layer":a.0})).unwrap();
    s.execute("layer.select", json!({"layer":b.0, "mode":"add"})).unwrap();
    let st = s.active_mut().unwrap();
    st.saved_revision = st.revision;
    let before = st.history.past_len();
    let doc = st.doc.clone();

    s.execute("layer.layerStyle.copyLayerStyle", json!({"layer":source.0})).unwrap();
    let st = s.active().unwrap();
    assert_eq!(st.history.past_len(), before + 1);
    assert_eq!(st.history.undo_label(), Some("Copy Style"));
    assert!(!st.is_dirty());
    assert_eq!(st.doc.layers, doc.layers);
    assert!(s.undo());
    assert!(!s.active().unwrap().is_dirty());

    s.execute("layer.layerStyle.pasteLayerStyle", json!({})).unwrap();
    let st = s.active().unwrap();
    assert_eq!(st.history.past_len(), before + 1);
    assert_eq!(st.history.undo_label(), Some("Paste Style"));
    for id in [a, b] {
        assert_ne!(st.doc.layer(id).unwrap().opacity, doc.layer(id).unwrap().opacity);
        assert_eq!(st.doc.layer(id).unwrap().opacity, doc.layer(source).unwrap().opacity);
    }
}
