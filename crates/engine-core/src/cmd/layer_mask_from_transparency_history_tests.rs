use serde_json::json;

#[test]
fn from_transparency_records_one_add_mask_step_and_replays_the_alpha() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "background": "transparent"})).unwrap();
    s.edit("Paint the left half", |doc, active| {
        let red = photocraft_raster::from_rgba(&doc.pixel_format(), [1.0, 0.0, 0.0, 1.0]);
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        surface.fill_rect(photocraft_geom::Rect::from_xywh(0, 0, 4, 8), &red);
        Ok(())
    })
    .unwrap();
    s.execute("actions.record", json!({"name": "Use alpha"})).unwrap();
    let past = s.active().unwrap().history.past_len();

    s.execute("layer.layerMask.fromTransparency", json!({})).unwrap();
    s.execute("actions.stop", json!({})).unwrap();
    let history = &s.active().unwrap().history;
    assert_eq!(history.past_len(), past + 1);
    assert_eq!(history.undo_label(), Some("Add Layer Mask"));

    assert!(s.undo());
    let played = s.execute("actions.play", json!({"action": "Use alpha"})).unwrap();
    assert!(played.get("failed").is_none(), "{played}");
    let st = s.active().unwrap();
    let mask = st.doc.layer(st.active_layer.unwrap()).unwrap().mask.as_ref().unwrap();
    assert!(mask.value(1, 1) > mask.value(6, 1), "the recorded action uses the layer's transparency");
}
