use super::*;
use photocraft_doc::LayerId;

fn square(s: &mut Session, r: Rect, visible: bool) -> LayerId {
    s.edit("paint", |doc, active| {
        let mut l = Layer::raster("square", doc.pixel_format());
        l.surface_mut().unwrap().fill_rect(r, &[1.0; 4]);
        l.visible = visible;
        let id = doc.insert_above(None, l);
        *active = Some(id);
        Ok(id)
    })
    .unwrap()
}

fn slices(s: &Session) -> Vec<Slice> {
    s.active().unwrap().doc.slices.list.clone()
}

#[test]
fn flatten_image_turns_layer_based_slices_into_user_slices() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 600, "height": 400})).unwrap();
    let a = square(&mut s, Rect::new(50, 50, 150, 130), true);
    let b = square(&mut s, Rect::new(300, 200, 420, 260), true);
    let hidden = square(&mut s, Rect::new(10, 300, 40, 340), false);
    for l in [a, b, hidden] {
        s.execute("layer.newLayerBasedSlice", json!({"layer": l.0})).unwrap();
    }
    let id = slices(&s).iter().find(|sl| sl.layer == Some(a)).unwrap().id;
    s.execute("slice.set", json!({"slice": id, "name": "hero", "url": "https://example.com", "outsets": [1, 2, 3, 4]})).unwrap();
    let before = slices(&s);

    s.execute("layer.flattenImage", json!({})).unwrap();
    // The hidden layer's slice goes with its discarded pixels, as before.
    let expected: Vec<Slice> =
        before.iter().filter(|sl| sl.layer != Some(hidden)).map(|sl| Slice { origin: SliceOrigin::User, layer: None, ..sl.clone() }).collect();
    assert_eq!(slices(&s), expected);
    assert_eq!(s.active().unwrap().history.entries().last().unwrap(), "Flatten Image");

    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(slices(&s), before);
}
