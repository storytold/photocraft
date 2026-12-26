use photocraft_geom::Rect;
use serde_json::json;

#[test]
fn the_background_disables_distribution_even_with_three_other_layers() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 64, "height": 64})).unwrap();
    let bg = s.active().unwrap().doc.background().unwrap().id;
    let mut layers = Vec::new();
    for x in [5, 15, 50] {
        s.execute("layer.new.layer", json!({})).unwrap();
        let id = s.active().unwrap().active_layer.unwrap();
        s.edit("paint", |doc, _| {
            doc.layer_mut(id).unwrap().surface_mut().unwrap().fill_rect(Rect::from_xywh(x, x, 4, 4), &[1.0; 4]);
            Ok(())
        })
        .unwrap();
        layers.push(id);
    }
    let active = layers.last().copied();
    super::set_selection(&mut s, layers.clone(), active, active).unwrap();
    assert!(s.is_enabled("layer.distribute.leftEdges"));

    layers.insert(0, bg);
    super::set_selection(&mut s, layers, active, active).unwrap();
    assert!(s.is_enabled("layer.align.leftEdges"));
    let d = s.active().unwrap();
    let (before, steps) = (d.doc.clone(), d.history.past_len());
    for kind in ["topEdges", "verticalCenters", "bottomEdges", "leftEdges", "horizontalCenters", "rightEdges", "horizontally", "vertically"] {
        let id = format!("layer.distribute.{kind}");
        let reason = s.disabled_reason(&id).unwrap();
        assert!(reason.contains("Background"), "{id}: {reason}");
        assert!(matches!(s.execute(&id, json!({})), Err(crate::EngineError::Disabled(_, why)) if why == reason));
        let d = s.active().unwrap();
        assert_eq!(d.doc, before);
        assert_eq!(d.history.past_len(), steps);
    }
}
