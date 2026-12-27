use super::*;

#[test]
fn layer_via_cut_refuses_multiple_layers_even_with_pixels_selected() {
    const CUT: &str = "layer.new.layerViaCut";
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 80, "height": 60})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Blue"})).unwrap();
    crate::tests::fill_active(&mut s, None, "#0000ff");
    let blue = s.active().unwrap().active_layer.unwrap();
    s.execute("layer.new.layer", json!({"name": "Red"})).unwrap();
    crate::tests::fill_active(&mut s, None, "#ff0000");
    let red = s.active().unwrap().active_layer.unwrap();
    s.execute("select.rect", json!({"x": 10, "y": 10, "width": 20, "height": 20})).unwrap();
    s.execute("layer.select", json!({"layer": blue.0, "mode": "toggle"})).unwrap();
    let before = s.active().unwrap();
    let layers = before.doc.layers.clone();
    let selection = before.doc.selection.clone();
    let selected = before.selected_layers().to_vec();
    let history = before.history.entries();
    assert_eq!(selected.len(), 2);

    assert!(!s.is_enabled(CUT));
    assert!(s.disabled_reason(CUT).is_some_and(|reason| !reason.is_empty()));
    assert!(s.execute(CUT, json!({})).is_err());
    let after = s.active().unwrap();
    assert!(after.doc.layers == layers && after.doc.selection == selection);
    assert_eq!(after.selected_layers(), selected);
    assert!(after.history.entries() == history);

    s.execute("layer.select", json!({"layer": red.0})).unwrap();
    assert!(s.is_enabled(CUT));
    s.execute(CUT, json!({})).unwrap();
    assert_eq!(s.active().unwrap().doc.layers.len(), layers.len() + 1);
}
