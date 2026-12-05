//! #17322: a pixel layer or smart object dropped from the Layers panel into an empty frame moves so its centre sits
//! on the frame's centre, unscaled. The dropped image becomes the active layer and the step is "Layer Order".
use super::*;
use photocraft_geom::Rect;

/// The issue's document: 600 x 400 px with a white Background and pixel layer Blue (120 x 60 at 300,200).
fn session() -> (Session, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 600, "height": 400})).unwrap();
    let blue = s
        .edit("setup", |doc, _| {
            let fmt = doc.pixel_format();
            let mut blue = Layer::raster("Blue", fmt);
            blue.surface_mut().unwrap().fill_rect(Rect::new(300, 200, 420, 260), &photocraft_raster::from_rgba(&fmt, [0.0, 0.0, 1.0, 1.0]));
            let id = blue.id;
            doc.layers.push(blue);
            Ok(id)
        })
        .unwrap();
    (s, blue)
}

fn new_frame(s: &mut Session, x: i32, y: i32, w: u32, h: u32) -> LayerId {
    LayerId(s.execute("layer.new.frame", json!({"x": x, "y": y, "width": w, "height": h})).unwrap()["layer"].as_u64().unwrap())
}

fn bounds(s: &Session, id: LayerId) -> Rect {
    let doc = &s.active().unwrap().doc;
    crate::transform_cmds::transform_bounds(doc, doc.layer(id).unwrap())
}

fn centre(r: Rect) -> (f64, f64) {
    (f64::from(r.x0 + r.x1) / 2.0, f64::from(r.y0 + r.y1) / 2.0)
}

#[test]
fn a_pixel_layer_dropped_into_an_empty_frame_is_centred_on_it_unscaled() {
    let (mut s, blue) = session();
    let before = bounds(&s, blue);
    let frame = new_frame(&mut s, 160, 60, 160, 60);
    let frame_box = s.active().unwrap().doc.layer(frame).unwrap().frame.as_ref().unwrap().bounds();
    assert_ne!(centre(before), centre(frame_box), "the setup must start off the frame's centre");
    s.execute("layer.frame.setContent", json!({"layer": frame.0, "content": blue.0, "center": true})).unwrap();
    let st = s.active().unwrap();
    let child = st.doc.layer(frame).unwrap().children().unwrap().first().unwrap();
    assert_eq!(child.id, blue);
    assert!(matches!(child.content, LayerContent::Smart(_)), "a pixel layer still becomes a smart object");
    let after = bounds(&s, blue);
    assert_eq!((after.width(), after.height()), (before.width(), before.height()), "the image is not scaled");
    assert_eq!(centre(after), centre(frame_box), "the image's centre sits on the frame's centre");
}

#[test]
fn an_odd_half_pixel_offset_rounds_toward_the_top_left() {
    let (mut s, blue) = session();
    s.execute("layer.select", json!({"layer": blue.0})).unwrap();
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    let blue = s.active().unwrap().active_layer.unwrap();
    let frame = new_frame(&mut s, 61, 273, 77, 29);
    let frame_box = s.active().unwrap().doc.layer(frame).unwrap().frame.as_ref().unwrap().bounds();
    let content =
        LayerId(s.execute("layer.frame.setContent", json!({"layer": frame.0, "content": blue.0, "center": true})).unwrap()["content"].as_u64().unwrap());
    let after = bounds(&s, content);
    let (fx, fy) = centre(frame_box);
    let (cx, cy) = centre(after);
    assert!((fx - 1.0..=fx).contains(&cx) && (fy - 1.0..=fy).contains(&cy), "centre {cx},{cy} within a pixel up-left of {fx},{fy}");
    assert!(cx < fx && cy < fy, "an odd frame side leaves the half pixel on the right and bottom");
}

#[test]
fn the_drop_activates_the_content_and_records_one_layer_order_step() {
    let (mut s, blue) = session();
    let frame = new_frame(&mut s, 160, 60, 160, 60);
    let entries = s.active().unwrap().history.entries().len();
    s.execute("layer.frame.setContent", json!({"layer": frame.0, "content": blue.0, "center": true})).unwrap();
    let st = s.active().unwrap();
    assert_eq!(st.active_layer, Some(blue), "the dropped image is the active layer");
    let names = st.history.entries();
    assert_eq!(names.len(), entries + 1, "one history step");
    assert_eq!(names.last().map(String::as_str), Some("Layer Order"));
    let before = bounds(&s, blue);
    s.undo();
    assert!(s.active().unwrap().doc.layer(frame).unwrap().children().unwrap().is_empty(), "undo empties the frame again");
    assert_ne!(bounds(&s, blue), before, "undo puts the layer back where it was");
}

#[test]
fn without_center_the_drop_keeps_the_image_where_it_was_and_the_frame_active() {
    let (mut s, blue) = session();
    let before = bounds(&s, blue);
    let frame = new_frame(&mut s, 160, 60, 160, 60);
    s.execute("layer.frame.setContent", json!({"layer": frame.0, "content": blue.0})).unwrap();
    let st = s.active().unwrap();
    assert_eq!(st.active_layer, Some(frame));
    assert_eq!(st.history.entries().last().map(String::as_str), Some("Replace Frame Content"));
    assert_eq!(bounds(&s, blue), before);
}

#[test]
fn a_linked_vector_mask_moves_with_the_centred_image() {
    let (mut s, blue) = session();
    s.execute("layer.select", json!({"layer": blue.0})).unwrap();
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    let blue = s.active().unwrap().active_layer.unwrap();
    s.edit("vector mask", |doc, _| {
        doc.layer_mut(blue).unwrap().vector_mask = Some(photocraft_doc::VectorMask::new(photocraft_vector::shapes::rect(300.0, 200.0, 120.0, 60.0)));
        Ok(())
    })
    .unwrap();
    let frame = new_frame(&mut s, 160, 60, 160, 60);
    s.execute("layer.frame.setContent", json!({"layer": frame.0, "content": blue.0, "center": true})).unwrap();
    let doc = &s.active().unwrap().doc;
    let image = bounds(&s, blue);
    let (x0, y0, x1, y1) = doc.layer(blue).unwrap().vector_mask.as_ref().unwrap().path.control_bounds().unwrap();
    assert!(
        f64::from(image.x0) <= x0 && x1 <= f64::from(image.x1) && f64::from(image.y0) <= y0 && y1 <= f64::from(image.y1),
        "the mask ({x0},{y0})-({x1},{y1}) still covers the image {image:?}"
    );
}
