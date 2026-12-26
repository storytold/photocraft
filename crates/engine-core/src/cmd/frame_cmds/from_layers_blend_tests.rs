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

fn frame_one_source(setup: impl FnOnce(&mut Layer)) -> (Session, LayerId, [f32; 4]) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 24, "height": 24, "background": "white"})).unwrap();
    s.edit("Paint backdrop and source", |doc, active| {
        let canvas = doc.bounds();
        let fmt = doc.pixel_format();
        doc.layers[0].surface_mut().unwrap().fill_rect(canvas, &photocraft_raster::from_rgba(&fmt, [1.0, 0.0, 0.0, 1.0]));
        let mut src = Layer::raster("Source", fmt);
        src.surface_mut().unwrap().fill_rect(Rect::new(4, 4, 20, 20), &[0.5, 0.5, 0.5, 1.0]);
        src.blend = BlendMode::Multiply;
        setup(&mut src);
        *active = Some(src.id);
        doc.layers.push(src);
        Ok(())
    })
    .unwrap();
    let before = photocraft_compose::render(&s.active().unwrap().doc, Rect::from_xywh(10, 10, 1, 1)).px[0];
    let result = s.execute("layer.new.frameFromLayers", json!({})).unwrap();
    (s, LayerId(result["layer"].as_u64().unwrap()), before)
}

#[test]
fn framing_a_styled_layer_keeps_its_baked_effects_normal() {
    let (s, id, before) = frame_one_source(|layer| {
        layer.advanced.blend_interior = false;
        layer.effects.enabled = true;
        layer.effects.items.push(photocraft_doc::Effect::ColorOverlay {
            common: photocraft_doc::effects::FxCommon::new(BlendMode::Normal, 1.0),
            color: Color::rgb(0.0, 1.0, 0.0),
        });
    });
    let doc = &s.active().unwrap().doc;
    let frame = doc.layer(id).unwrap();
    assert_eq!((frame.blend, frame.children().unwrap()[0].blend), (BlendMode::Normal, BlendMode::Normal));
    let after = photocraft_compose::render(doc, Rect::from_xywh(10, 10, 1, 1)).px[0];
    assert!(after.iter().zip(before).all(|(a, b)| (a - b).abs() <= 1.0 / 255.0), "{after:?} vs {before:?}");
}

#[test]
fn framing_a_special_mode_below_full_fill_keeps_the_frame_normal() {
    let (s, id, _) = frame_one_source(|layer| {
        layer.blend = BlendMode::LinearBurn;
        layer.fill_opacity = 0.5;
    });
    let frame = s.active().unwrap().doc.layer(id).unwrap();
    assert_eq!((frame.blend, frame.children().unwrap()[0].blend), (BlendMode::Normal, BlendMode::Normal));
}

#[test]
fn framing_a_special_mode_with_transparency_shapes_off_keeps_the_frame_normal() {
    for (mode, shapes, expected) in [
        (BlendMode::LinearBurn, false, BlendMode::Normal),
        (BlendMode::ColorDodge, false, BlendMode::Normal),
        (BlendMode::LinearBurn, true, BlendMode::LinearBurn),
        (BlendMode::Multiply, false, BlendMode::Multiply),
    ] {
        let (s, id, _) = frame_one_source(|layer| {
            layer.blend = mode;
            layer.advanced.transparency_shapes = shapes;
        });
        let frame = s.active().unwrap().doc.layer(id).unwrap();
        assert_eq!((frame.blend, frame.children().unwrap()[0].blend), (expected, expected), "{mode:?} {shapes}");
    }
}
