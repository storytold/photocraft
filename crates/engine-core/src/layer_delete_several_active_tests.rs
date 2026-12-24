use serde_json::json;

#[test]
fn deletion_chooses_the_neighbor_below_the_topmost_removed_row_in_either_selection_order() {
    for top in ["layer.new.layer", "layer.new.group"] {
        for lower_active in [true, false] {
            let mut s = crate::session();
            s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
            let b = s.execute("layer.new.layer", json!({"name": "B"})).unwrap()["layer"].clone();
            s.execute("layer.new.layer", json!({"name": "C"})).unwrap();
            let c = s.active().unwrap().active_layer;
            let d = s.execute(top, json!({"name": "D"})).unwrap()["layer"].clone();
            let (first, last) = if lower_active { (d, b) } else { (b, d) };
            s.execute("layer.select", json!({"layer": first})).unwrap();
            s.execute("layer.select", json!({"layer": last, "mode": "add"})).unwrap();
            assert_eq!(json!(s.active().unwrap().active_layer.unwrap().0), last);
            s.execute("layer.delete", json!({})).unwrap();
            assert_eq!(s.active().unwrap().active_layer, c, "{top}, lower active {lower_active}");
        }
    }
}

#[test]
fn deleting_the_bottom_two_layers_selects_the_next_layer_above() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "background": "transparent"})).unwrap();
    let a = s.active().unwrap().active_layer.unwrap();
    let b = s.execute("layer.new.layer", json!({})).unwrap()["layer"].clone();
    s.execute("layer.new.layer", json!({})).unwrap();
    let c = s.active().unwrap().active_layer;
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("layer.select", json!({"layer": b})).unwrap();
    s.execute("layer.select", json!({"layer": a.0, "mode": "add"})).unwrap();
    s.execute("layer.delete", json!({})).unwrap();
    assert_eq!(s.active().unwrap().active_layer, c);
}
