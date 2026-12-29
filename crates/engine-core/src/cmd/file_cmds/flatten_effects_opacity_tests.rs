//! Flatten All Layer Effects bakes opacity, while Flatten All Masks leaves it live (#30009).

use photocraft_color::BlendMode;
use photocraft_doc::Layer;
use photocraft_geom::Rect;
use serde_json::json;

use crate::Session;

fn active(s: &Session) -> &Layer {
    let st = s.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap()
}

fn styled(fill: bool, blend: BlendMode, opacity: f32, fill_opacity: f32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 24, "height": 24, "background": "white"})).unwrap();
    if fill {
        s.execute("layer.newFillLayer.solidColor", json!({"color": "#ff0000"})).unwrap();
    } else {
        s.execute("layer.new.layer", json!({})).unwrap();
        crate::tests::fill_active(&mut s, Some(Rect::new(6, 6, 18, 18)), "#ff0000");
    }
    s.execute("layer.layerStyle.stroke", json!({"size": 3, "position": "outside", "color": "#0000ff"})).unwrap();
    s.edit("Blending", |doc, id| {
        let l = doc.layer_mut(id.unwrap()).unwrap();
        l.blend = blend;
        l.opacity = opacity;
        l.fill_opacity = fill_opacity;
        Ok(())
    })
    .unwrap();
    s
}

#[test]
fn normal_pixel_and_fill_layers_keep_their_appearance_with_opacity_in_the_pixels() {
    for fill in [false, true] {
        let mut s = styled(fill, BlendMode::Normal, 0.3, 1.0);
        let before = photocraft_compose::flatten(&s.active().unwrap().doc);
        s.execute("file.scripts.flattenAllLayerEffects", json!({})).unwrap();
        let layer = active(&s);
        assert_eq!(layer.opacity, 1.0);
        let alpha = layer.surface().unwrap().pixel(12, 12)[3];
        assert!((alpha - 0.3).abs() <= 1.0 / 255.0, "fill layer {fill}, alpha {alpha}");
        let after = photocraft_compose::flatten(&s.active().unwrap().doc);
        for (p, q) in before.px.iter().zip(after.px.iter()) {
            assert!((0..4).all(|c| (p[c] - q[c]).abs() <= 1.0 / 255.0 + f32::EPSILON), "fill layer {fill}, {p:?} became {q:?}");
        }
    }
}

#[test]
fn flattening_a_multiply_layer_bakes_the_fill_and_stroke_and_undo_restores_the_style() {
    let mut s = styled(false, BlendMode::Multiply, 0.7, 0.5);
    let old = active(&s).clone();
    s.execute("file.scripts.flattenAllLayerEffects", json!({})).unwrap();
    let layer = active(&s);
    assert_eq!((layer.blend, layer.opacity, layer.fill_opacity), (BlendMode::Normal, 1.0, 1.0));
    assert!(layer.effects.items.is_empty());
    let pixels = layer.surface().unwrap();
    for (x, alpha) in [(12, old.opacity * old.fill_opacity), (4, old.opacity)] {
        let pixel = pixels.pixel(x, 12);
        assert!((pixel[3] - alpha).abs() <= 1.0 / 255.0, "column {x}, {pixel:?}");
    }
    assert!(s.undo());
    assert_eq!(active(&s), &old);
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    s.execute("file.scripts.flattenAllMasks", json!({})).unwrap();
    let masked = active(&s);
    assert!(masked.mask.is_none());
    assert_eq!((masked.blend, masked.opacity, masked.fill_opacity), (old.blend, old.opacity, old.fill_opacity));
    assert_eq!(masked.surface().unwrap().pixel(12, 12)[3], old.surface().unwrap().pixel(12, 12)[3]);
}
