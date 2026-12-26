use super::*;
use photocraft_geom::Rect;

#[test]
fn merged_snapshot_preserves_a_visible_background_and_the_composite() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 30, "background": "white"})).unwrap();
    for (x, color) in [(0, "#ff0000"), (10, "#0000ff")] {
        s.execute("layer.new.layer", json!({})).unwrap();
        crate::tests::fill_active(&mut s, Some(Rect::new(x, 0, x + 20, 20)), color);
    }
    let before = photocraft_compose::flatten(&s.active().unwrap().doc);
    let id = s.execute("history.newSnapshot", json!({"from": "mergedLayers"})).unwrap()["snapshot"].as_u64().unwrap();
    let st = s.active().unwrap();
    let snapshot = st.snapshots().iter().find(|snap| snap.id == id).unwrap();
    assert_eq!(snapshot.doc.layers.len(), 1);
    assert_eq!(snapshot.doc.background().unwrap().name, "Background");
    assert_eq!(st.doc.layers.len(), 3);

    s.execute("history.selectSnapshot", json!({"snapshot": id})).unwrap();
    let restored = &s.active().unwrap().doc;
    assert!(restored.background().is_some());
    assert_eq!(photocraft_compose::flatten(restored).px, before.px);
}

#[test]
fn merged_snapshot_of_transparency_remains_an_ordinary_layer() {
    for background in ["transparent", "white"] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 40, "height": 30, "background": background})).unwrap();
        if background == "white" {
            s.execute("layer.setProps", json!({"visible": false})).unwrap();
        }
        let id = s.execute("history.newSnapshot", json!({"from": "mergedLayers"})).unwrap()["snapshot"].as_u64().unwrap();
        let st = s.active().unwrap();
        let snapshot = st.snapshots().iter().find(|snap| snap.id == id).unwrap();
        assert!(snapshot.doc.background().is_none());
        assert_eq!(snapshot.doc.layers[0].name, "Merged Layers");
    }
}
