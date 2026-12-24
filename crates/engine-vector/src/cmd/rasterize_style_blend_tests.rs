use photocraft_color::BlendMode;
use photocraft_doc::{BlendRange, Knockout, LayerId};
use photocraft_geom::Rect;
use serde_json::json;

use crate::Session;

#[test]
fn baking_multiply_moves_opacity_into_alpha_and_preserves_exterior_effects() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 64, "height": 48})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    let id = s.active().unwrap().active_layer.unwrap();
    s.edit("Paint backdrop and square", |doc, _| {
        let canvas = doc.bounds();
        let fmt = doc.pixel_format();
        let bg = photocraft_raster::from_rgba(&fmt, [200.0 / 255.0, 100.0 / 255.0, 50.0 / 255.0, 1.0]);
        doc.layers[0].surface_mut().unwrap().fill_rect(canvas, &bg);
        doc.layer_mut(id).unwrap().surface_mut().unwrap().fill_rect(Rect::new(20, 12, 44, 36), &[0.0, 1.0, 0.0, 1.0]);
        Ok(())
    })
    .unwrap();
    s.execute("layer.layerStyle.dropShadow", json!({"useGlobalLight": false, "angle": 0, "distance": 10, "size": 0, "color": "#000000"})).unwrap();
    s.execute("layer.layerStyle.stroke", json!({"size": 3, "position": "outside", "color": "#ff0000", "blend": "normal", "add": true})).unwrap();
    s.execute("layer.setProps", json!({"blend": "multiply", "opacity": 0.8, "fill": 0.5})).unwrap();
    let before = s.active().unwrap().doc.clone();
    let original = photocraft_compose::render(&before, before.bounds());

    s.execute("layer.rasterize.layerStyle", json!({})).unwrap();

    let doc = &s.active().unwrap().doc;
    let layer = doc.layer(id).unwrap();
    assert_eq!(layer.blend, BlendMode::Normal);
    assert_eq!((layer.opacity, layer.fill_opacity), (1.0, 1.0));
    assert!(layer.effects.items.is_empty());
    let after = photocraft_compose::render(doc, doc.bounds());
    let tolerance = 1.0 / 255.0 + f32::EPSILON;
    assert!((layer.surface().unwrap().rgba(32, 24)[3] - 0.4).abs() <= tolerance);
    assert!(after.get(32, 24)[1] > original.get(32, 24)[1], "the interior now uses Normal");
    assert!(original.get(45, 24)[0] > original.get(0, 0)[0], "red stroke");
    assert!(original.get(14, 24)[0] < original.get(0, 0)[0], "shadow");
    for x in [45, 14] {
        assert!(after.get(x, 24).iter().zip(original.get(x, 24)).all(|(a, b)| (a - b).abs() <= tolerance), "effect at {x}");
    }
    assert!(s.undo());
    assert_eq!(s.active().unwrap().doc, before);
}

/// A dark left half and a light right half under a green square with a 3 px red outside stroke,
/// at 60 % opacity.
fn styled_square() -> (Session, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 64, "height": 48})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    let id = s.active().unwrap().active_layer.unwrap();
    s.edit("Paint backdrop and square", |doc, _| {
        let fmt = doc.pixel_format();
        let bg = doc.layers[0].surface_mut().unwrap();
        for (x, v) in [(0, 0.1), (32, 0.9)] {
            bg.fill_rect(Rect::new(x, 0, x + 32, 48), &photocraft_raster::from_rgba(&fmt, [v, v, v, 1.0]));
        }
        doc.layer_mut(id).unwrap().surface_mut().unwrap().fill_rect(Rect::new(20, 12, 44, 36), &[0.0, 1.0, 0.0, 1.0]);
        Ok(())
    })
    .unwrap();
    s.execute("layer.layerStyle.stroke", json!({"size": 3, "position": "outside", "color": "#ff0000", "blend": "normal"})).unwrap();
    s.execute("layer.setProps", json!({"opacity": 0.6})).unwrap();
    (s, id)
}

fn render(s: &Session) -> photocraft_compose::Buffer {
    let doc = &s.active().unwrap().doc;
    photocraft_compose::render(doc, doc.bounds())
}

fn close(a: [f32; 4], b: [f32; 4]) -> bool {
    a.iter().zip(b).all(|(a, b)| (a - b).abs() <= 2.0 / 255.0)
}

#[test]
fn every_blend_mode_leaves_a_normal_layer_also_in_a_group() {
    for (blend, group) in [("screen", false), ("multiply", true), ("dissolve", false)] {
        let (mut s, id) = styled_square();
        if group {
            s.execute("layer.groupLayers", json!({})).unwrap();
        }
        s.execute("layer.setProps", json!({"layer": id.0, "blend": blend})).unwrap();
        let before = render(&s);
        s.execute("layer.rasterize.layerStyle", json!({"layer": id.0})).unwrap();
        let l = s.active().unwrap().doc.layer(id).unwrap();
        assert_eq!((l.blend, l.opacity), (BlendMode::Normal, 1.0), "{blend}");
        let after = render(&s);
        // The stroke keeps its colour; Dissolve keeps its dither everywhere.
        let mut xs = if blend == "dissolve" { 0..64 } else { 17..20 };
        assert!(xs.all(|x| close(before.get(x, 24), after.get(x, 24))), "{blend}");
    }
}

/// Blend If on the layer's own tones is baked. What needs the layers beneath (the Underlying
/// ranges, knockout, excluded channels) is dropped.
#[test]
fn advanced_blending_does_not_stay_on_the_baked_layer() {
    let (mut s, id) = styled_square();
    s.edit("Advanced blending", |doc, _| {
        let l = doc.layer_mut(id).unwrap();
        // This Layer hides the green square and keeps the darker stroke; Underlying hides both
        // over the light half.
        let up_to_120 = BlendRange { white: [120, 120], ..BlendRange::FULL };
        l.blend_if.set(0, [up_to_120, up_to_120]);
        l.advanced.knockout = Knockout::Shallow;
        l.excluded_channels = 1;
        Ok(())
    })
    .unwrap();
    s.execute("layer.rasterize.layerStyle", json!({})).unwrap();
    let l = s.active().unwrap().doc.layer(id).unwrap();
    assert!(l.blend_if.is_default());
    assert_eq!((l.advanced.knockout, l.excluded_channels), (Knockout::None, 0));
    let px = l.surface().unwrap();
    assert_eq!(px.rgba(26, 24)[3], 0.0, "the square is hidden by its own tone");
    for x in [18, 45] {
        assert!((px.rgba(x, 24)[3] - 0.6).abs() <= 1.0 / 255.0, "stroke at {x}");
    }
}

/// CMYK documents don't apply Blend If or excluded channels, so they never reached the pixels:
/// the layer keeps both.
#[test]
fn blend_if_and_excluded_channels_stay_where_the_mode_does_not_apply_them() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 64, "height": 48, "mode": "cmyk"})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    let id = s.active().unwrap().active_layer.unwrap();
    s.edit("Paint square and set advanced blending", |doc, _| {
        let fmt = doc.pixel_format();
        let green = photocraft_raster::from_rgba(&fmt, [0.0, 1.0, 0.0, 1.0]);
        let l = doc.layer_mut(id).unwrap();
        l.surface_mut().unwrap().fill_rect(Rect::new(20, 12, 44, 36), &green);
        l.blend_if.set(0, [BlendRange { white: [120, 120], ..BlendRange::FULL }, BlendRange::FULL]);
        l.excluded_channels = 1;
        Ok(())
    })
    .unwrap();
    s.execute("layer.layerStyle.stroke", json!({"size": 3, "position": "outside", "color": "#ff0000", "blend": "normal"})).unwrap();
    let (blend_if, excluded) = {
        let l = s.active().unwrap().doc.layer(id).unwrap();
        (l.blend_if.clone(), l.excluded_channels)
    };
    s.execute("layer.rasterize.layerStyle", json!({})).unwrap();
    let l = s.active().unwrap().doc.layer(id).unwrap();
    assert!(l.effects.items.is_empty());
    assert!(!l.blend_if.is_default());
    assert_eq!((l.blend_if.clone(), l.excluded_channels), (blend_if, excluded));
}
