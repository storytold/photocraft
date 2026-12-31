use serde_json::json;

#[test]
fn hiding_and_showing_selected_layers_each_record_one_visibility_step() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    s.execute("layer.new.layer", json!({"name": "A"})).unwrap();
    s.execute("layer.new.layer", json!({"name": "B"})).unwrap();
    s.execute("layer.select", json!({"layer": "A", "mode": "add"})).unwrap();
    for (command, visible) in [("layer.hideLayers", false), ("layer.showLayers", true)] {
        let before = s.active().unwrap().history.past_len();
        s.execute(command, json!({})).unwrap();
        let d = s.active().unwrap();
        assert_eq!(d.history.past_len(), before + 1);
        assert_eq!(d.history.undo_label(), Some("Layer Visibility"));
        assert_eq!(d.doc.layers.iter().map(|l| l.visible).collect::<Vec<_>>(), [true, visible, visible]);
    }
}

#[test]
fn a_recorded_show_step_still_shows_the_group() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    s.execute("layer.new.group", json!({})).unwrap();
    s.execute("layer.hideLayers", json!({})).unwrap();
    s.execute("actions.record", json!({"name": "Show group"})).unwrap();
    s.execute("layer.showLayers", json!({})).unwrap();
    s.execute("actions.stop", json!({})).unwrap();
    assert_eq!(s.active().unwrap().history.undo_label(), Some("Layer Visibility"));
    s.undo();
    assert!(!s.active().unwrap().doc.layers.last().unwrap().visible);
    let played = s.execute("actions.play", json!({"action": "Show group"})).unwrap();
    assert!(played.get("failed").is_none(), "{played}");
    assert!(s.active().unwrap().doc.layers.last().unwrap().visible);
}
