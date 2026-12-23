use super::tests::paint_halves;
use serde_json::json;

#[test]
fn trap_is_disabled_while_the_only_layer_is_hidden() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 4, "mode": "cmyk"})).unwrap();
    paint_halves(&mut s);
    let id = s.active().unwrap().active_layer.unwrap();
    assert!(s.is_enabled("image.trap"));

    s.execute("layer.hideLayers", json!({"layer": id.0})).unwrap();
    let st = s.active().unwrap();
    let before = st.doc.layer(id).unwrap().surface().unwrap().clone();
    let steps = st.history.past_len();
    assert!(!s.is_enabled("image.trap"));
    assert!(s.execute("image.trap", json!({"width": 1})).is_err());
    let st = s.active().unwrap();
    assert_eq!(st.doc.layer(id).unwrap().surface(), Some(&before));
    assert_eq!(st.history.past_len(), steps);

    s.execute("layer.showLayers", json!({"layer": id.0})).unwrap();
    assert!(s.is_enabled("image.trap"));
    s.execute("image.trap", json!({"width": 1})).unwrap();
    assert_ne!(s.active().unwrap().doc.layer(id).unwrap().surface(), Some(&before));
}
