use serde_json::json;

fn copy(s: &mut crate::Session, expected: &str) {
    let steps = s.active().unwrap().history.past_len();
    s.execute("layer.new.layerViaCopy", json!({})).unwrap();
    let history = &s.active().unwrap().history;
    assert_eq!(history.past_len(), steps + 1);
    assert_eq!(history.undo_label(), Some(expected));
}

#[test]
fn copying_a_group_or_several_layers_records_one_duplicate_step() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 16})).unwrap();
    copy(&mut s, "Layer Via Copy");
    let first = s.active().unwrap().active_layer.unwrap();
    copy(&mut s, "Layer Via Copy");
    s.execute("layer.select", json!({"layer": first.0, "mode": "add"})).unwrap();
    copy(&mut s, "Duplicate Layer");

    s.execute("layer.new.group", json!({})).unwrap();
    copy(&mut s, "Duplicate Layer");
}

#[test]
fn a_pixel_selection_does_not_change_the_multi_layer_history_name() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 16})).unwrap();
    copy(&mut s, "Layer Via Copy");
    let first = s.active().unwrap().active_layer.unwrap();
    copy(&mut s, "Layer Via Copy");
    s.execute("layer.select", json!({"layer": first.0, "mode": "add"})).unwrap();
    s.execute("select.rect", json!({"x": 1, "y": 1, "width": 4, "height": 4})).unwrap();
    copy(&mut s, "Duplicate Layer");
}
