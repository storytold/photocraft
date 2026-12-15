//! #14198: Auto-Align Layers enabled state and layer collection across pixel, Background,
//! adjustment, group, type, smart object, and shape layers.

use super::*;

/// Deterministic texture written into layer `id` at offset (dx, dy), so the layers have detail to match.
fn paint_texture(s: &mut Session, id: LayerId, dx: i32, dy: i32) {
    s.edit("tex", |doc, _| {
        let surf = doc.layer_mut(id).unwrap().surface_mut().unwrap();
        let mut seed = 99u64;
        let mut rnd = || {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 33) as f64 / (1u64 << 31) as f64
        };
        surf.fill_rect(Rect::new(dx, dy, dx + 240, dy + 180), &[0.4, 0.4, 0.4, 1.0]);
        for _ in 0..120 {
            let (x, y) = ((rnd() * 220.0) as i32, (rnd() * 160.0) as i32);
            let (sw, sh) = (4 + (rnd() * 14.0) as i32, 4 + (rnd() * 10.0) as i32);
            let v = rnd() as f32;
            surf.fill_rect(Rect::new(dx + x, dy + y, dx + x + sw, dy + y + sh), &[v, 1.0 - v, v * 0.5, 1.0]);
        }
        Ok(())
    })
    .unwrap();
}

fn new_doc_with_two_layers() -> (Session, LayerId, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 300, "height": 240, "depth": 8})).unwrap();
    let bg = s.active().unwrap().active_layer.unwrap();
    s.execute("layer.new.layer", json!({"name": "Pixel"})).unwrap();
    let p = s.active().unwrap().active_layer.unwrap();
    paint_texture(&mut s, bg, 20, 20);
    paint_texture(&mut s, p, 44, 36);
    (s, bg, p)
}

#[test]
fn disabled_with_no_doc_or_single_layer() {
    let s = crate::session();
    assert!(!s.is_enabled("edit.autoAlignLayers"));

    let mut s2 = crate::session();
    s2.execute("file.new", json!({"width": 64, "height": 64, "depth": 8})).unwrap();
    assert!(!s2.is_enabled("edit.autoAlignLayers"));
}

#[test]
fn disabled_when_type_or_shape_layer_is_selected_with_pixel_layers() {
    let (mut s, bg, p) = new_doc_with_two_layers();
    s.execute("type.create", json!({"text": "Hi", "x": 10, "y": 20})).unwrap();
    let text_id = s.active().unwrap().active_layer.unwrap();

    s.execute("layer.select", json!({"layer": bg.0})).unwrap();
    s.execute("layer.select", json!({"layer": p.0, "mode": "add"})).unwrap();
    s.execute("layer.select", json!({"layer": text_id.0, "mode": "add"})).unwrap();
    assert!(!s.is_enabled("edit.autoAlignLayers"));
    assert!(!s.is_enabled("edit.autoBlendLayers"), "Auto-Blend is unavailable with a type layer selected");
    assert!(s.execute("edit.autoAlignLayers", json!({"projection": "reposition"})).is_err());

    s.execute("shape.create", json!({"kind": "rect", "rect": [5, 5, 20, 20], "fill": "#ff0000"})).unwrap();
    let shape_id = s.active().unwrap().active_layer.unwrap();
    s.execute("layer.select", json!({"layer": bg.0})).unwrap();
    s.execute("layer.select", json!({"layer": p.0, "mode": "add"})).unwrap();
    s.execute("layer.select", json!({"layer": shape_id.0, "mode": "add"})).unwrap();
    assert!(!s.is_enabled("edit.autoAlignLayers"));
}

#[test]
fn enabled_and_runs_for_group_and_adjustment_layers_with_pixel_layers() {
    let (mut s, bg, p) = new_doc_with_two_layers();
    s.execute("layer.new.group", json!({"name": "G"})).unwrap();
    let g = s.active().unwrap().active_layer.unwrap();
    s.execute("layer.moveTo", json!({"layer": p.0, "target": g.0, "position": "into"})).unwrap();

    s.execute("layer.select", json!({"layer": bg.0})).unwrap();
    s.execute("layer.select", json!({"layer": g.0, "mode": "add"})).unwrap();
    assert!(s.is_enabled("edit.autoAlignLayers"));
    assert!(s.is_enabled("edit.autoBlendLayers"), "a group lends its pixels to Auto-Blend");
    s.execute("edit.autoAlignLayers", json!({"projection": "reposition"})).unwrap();

    s.execute("layer.newAdjustmentLayer.invert", json!({})).unwrap();
    let adj = s.active().unwrap().active_layer.unwrap();
    s.execute("layer.select", json!({"layer": bg.0})).unwrap();
    s.execute("layer.select", json!({"layer": adj.0, "mode": "add"})).unwrap();
    assert!(s.is_enabled("edit.autoAlignLayers"));
    assert!(s.execute("edit.autoAlignLayers", json!({"projection": "reposition"})).is_err());

    s.execute("layer.newAdjustmentLayer.invert", json!({})).unwrap();
    let adj2 = s.active().unwrap().active_layer.unwrap();
    s.execute("layer.select", json!({"layer": adj.0})).unwrap();
    s.execute("layer.select", json!({"layer": adj2.0, "mode": "add"})).unwrap();
    assert!(s.is_enabled("edit.autoAlignLayers"));
    assert!(s.execute("edit.autoAlignLayers", json!({"projection": "reposition"})).is_err());

    s.execute("layer.select", json!({"layer": bg.0})).unwrap();
    s.execute("layer.select", json!({"layer": g.0, "mode": "add"})).unwrap();
    s.execute("layer.select", json!({"layer": adj.0, "mode": "add"})).unwrap();
    assert!(s.is_enabled("edit.autoAlignLayers"));
    s.execute("edit.autoAlignLayers", json!({"projection": "reposition"})).unwrap();
}
