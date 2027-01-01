use serde_json::json;

const COPY: &str = "layer.new.layerViaCopy";

fn layers() -> crate::Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 16})).unwrap();
    for (name, color) in [("Red", "#ff0000"), ("Blue", "#0000ff")] {
        s.execute("layer.new.layer", json!({"name": name})).unwrap();
        crate::tests::fill_active(&mut s, None, color);
    }
    let red = s.active().unwrap().doc.layers[1].id;
    s.execute("layer.select", json!({"layer": red.0, "mode": "add"})).unwrap();
    s.execute("select.rect", json!({"x": 2, "y": 3, "width": 5, "height": 6})).unwrap();
    s
}

#[test]
fn copies_the_complete_group_with_fresh_child_ids() {
    let mut s = layers();
    s.execute("layer.groupLayers", json!({})).unwrap();
    let selection = s.active().unwrap().doc.selection.clone().unwrap();
    s.execute(COPY, json!({})).unwrap();
    let st = s.active().unwrap();
    let original = &st.doc.layers[1];
    let copy = &st.doc.layers[2];
    assert_eq!(st.active_layer, Some(copy.id));
    let children = copy.children().unwrap();
    assert_eq!(children.len(), 2);
    for (a, b) in original.children().unwrap().iter().zip(children) {
        assert_ne!(a.id, b.id);
        assert!(a.surface() == b.surface());
    }
    assert!(st.doc.selection == Some(selection));
}

#[test]
fn copies_the_layers_in_order_and_keeps_the_pixel_selection() {
    let mut s = layers();
    let selection = s.active().unwrap().doc.selection.clone().unwrap();
    s.execute(COPY, json!({})).unwrap();
    let st = s.active().unwrap();
    let layers = &st.doc.layers;
    assert_eq!(layers.len(), 5);
    assert_eq!(st.selected_layers(), &[layers[3].id, layers[4].id]);
    assert!(layers[3].surface() == layers[1].surface());
    assert!(layers[4].surface() == layers[2].surface());
    assert!(st.doc.selection == Some(selection));
}

#[test]
fn mixed_group_and_pixel_layer_keeps_the_pixel_path() {
    let mut s = layers();
    let red = s.active().unwrap().doc.layers[1].id;
    s.execute("layer.new.group", json!({})).unwrap();
    s.execute("layer.select", json!({"layer": red.0, "mode": "add"})).unwrap();
    assert_eq!(s.active().unwrap().selected_layers().len(), 2);
    let before = s.active().unwrap().doc.layers.len();
    s.execute(COPY, json!({})).unwrap();
    let st = s.active().unwrap();
    assert_eq!(st.doc.layers.len(), before + 1);
    assert!(st.doc.selection.is_none());
}
