use photocraft_doc::LayerContent;
use serde_json::json;

#[test]
fn a_styled_type_layer_and_plain_shape_rasterize_and_undo_together() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 64, "height": 48})).unwrap();
    s.execute("shape.create", json!({"kind": "rect", "rect": [4, 4, 16, 16]})).unwrap();
    let shape = s.active().unwrap().active_layer.unwrap();
    s.execute("type.create", json!({"text": "Hi", "x": 20, "y": 30, "size": 20})).unwrap();
    let text = s.active().unwrap().active_layer.unwrap();
    s.execute("layer.select", json!({"layer": shape.0, "mode": "add"})).unwrap();
    let cmd = "layer.rasterize.layerStyle";
    assert!(!s.is_enabled(cmd));
    s.execute("layer.layerStyle.dropShadow", json!({"layer": text.0, "size": 2})).unwrap();
    crate::layer_multi_cmds::set_selection(&mut s, vec![shape, text], Some(text), Some(shape)).unwrap();
    let before = s.active().unwrap().doc.clone();
    let past = s.active().unwrap().history.past_len();

    let result = s.execute(cmd, json!({})).unwrap();

    let st = s.active().unwrap();
    for id in [shape, text] {
        let layer = st.doc.layer(id).unwrap();
        assert!(matches!(layer.content, LayerContent::Raster(_)), "both sources become pixels");
        assert!(layer.effects.items.is_empty());
        assert!(result["layers"].as_array().unwrap().contains(&json!(id.0)));
    }
    assert_eq!(st.history.past_len(), past + 1);
    assert_eq!(st.history.undo_label(), Some("Rasterize Layer Style"));
    assert!(s.undo());
    assert_eq!(s.active().unwrap().doc, before);
}
