use super::*;

#[test]
fn slice_each_selected_layer_together_or_only_the_explicit_target() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 24, "height": 16})).unwrap();
    let left = Rect::new(1, 2, 6, 8);
    let right = Rect::new(10, 4, 17, 12);
    let [a, b] = [left, right].map(|r| {
        s.edit("paint", |doc, active| {
            let mut l = Layer::raster("square", doc.pixel_format());
            l.surface_mut().unwrap().fill_rect(r, &[1.0; 4]);
            let id = doc.insert_above(None, l);
            *active = Some(id);
            Ok(id)
        })
        .unwrap()
    });
    s.execute("layer.select", json!({"layer": a.0})).unwrap();
    s.execute("layer.select", json!({"layer": b.0, "mode":"add"})).unwrap();
    let before = s.active().unwrap().history.past_len();
    let result = s.execute("layer.newLayerBasedSlice", json!({})).unwrap();
    let st = s.active().unwrap();
    assert_eq!(st.history.past_len(), before + 1);
    assert_eq!(st.history.entries().last().unwrap(), "New Slices From Layers");
    let slices = &st.doc.slices;
    assert_eq!(slices.list.len(), 2);
    assert_eq!(slices.get(result["slice"].as_u64().unwrap() as u32).unwrap().layer, Some(b));
    for (layer, rect) in [(a, left), (b, right)] {
        assert!(slices.list.iter().any(|sl| sl.layer == Some(layer) && sl.rect == rect));
    }
    s.execute("edit.undo", json!({})).unwrap();
    assert!(s.active().unwrap().doc.slices.is_empty());

    s.execute("layer.newLayerBasedSlice", json!({"layer":a.0})).unwrap();
    let st = s.active().unwrap();
    assert_eq!(st.history.entries().last().unwrap(), "New Slice From Layer");
    assert_eq!(st.doc.slices.list.len(), 1);
    assert_eq!(st.doc.slices.list[0].layer, Some(a));
}
