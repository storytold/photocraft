use super::*;
use photocraft_geom::Rect;

#[test]
fn framing_a_multiply_layer_keeps_its_blend_against_the_backdrop() {
    for background in [[1.0; 4], [0.5, 0.5, 1.0, 1.0]] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 24, "height": 24, "background": "white"})).unwrap();
        s.edit("Paint backdrop and source", |doc, active| {
            let canvas = doc.bounds();
            let fmt = doc.pixel_format();
            doc.layers[0].surface_mut().unwrap().fill_rect(canvas, &photocraft_raster::from_rgba(&fmt, background));
            let mut red = Layer::raster("Red", fmt);
            red.surface_mut().unwrap().fill_rect(Rect::new(4, 4, 20, 20), &[1.0, 0.0, 0.0, 1.0]);
            red.blend = BlendMode::Multiply;
            red.opacity = 0.8;
            *active = Some(red.id);
            doc.layers.push(red);
            Ok(())
        })
        .unwrap();
        let pixel = |s: &Session| photocraft_compose::render(&s.active().unwrap().doc, Rect::from_xywh(10, 10, 1, 1)).px[0];
        let before = pixel(&s);
        let result = s.execute("layer.new.frameFromLayers", json!({})).unwrap();
        let frame = s.active().unwrap().doc.layer(LayerId(result["layer"].as_u64().unwrap())).unwrap();
        let child = &frame.children().unwrap()[0];
        assert_eq!(child.blend, BlendMode::Multiply);
        assert_eq!((frame.opacity, child.opacity), (1.0, 1.0));
        assert!(pixel(&s).iter().zip(before).all(|(a, b)| (a - b).abs() <= 1.0 / 255.0), "backdrop {background:?}");
    }
}

#[test]
fn framing_two_multiply_layers_keeps_their_blends_inside_the_composite() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 24, "height": 24})).unwrap();
    let mut ids = Vec::new();
    s.edit("Paint two sources", |doc, active| {
        for x in [2, 12] {
            let mut layer = Layer::raster("Ink", doc.pixel_format());
            layer.surface_mut().unwrap().fill_rect(Rect::from_xywh(x, 2, 8, 8), &[1.0, 0.0, 0.0, 1.0]);
            layer.blend = BlendMode::Multiply;
            ids.push(layer.id);
            doc.layers.push(layer);
        }
        *active = ids.last().copied();
        Ok(())
    })
    .unwrap();
    crate::layer_multi_cmds::set_selection(&mut s, ids, None, None).unwrap();
    let result = s.execute("layer.new.frameFromLayers", json!({})).unwrap();
    let frame = s.active().unwrap().doc.layer(LayerId(result["layer"].as_u64().unwrap())).unwrap();
    assert_eq!(frame.blend, BlendMode::Normal);
    assert_eq!(frame.children().unwrap()[0].blend, BlendMode::Normal);
}
