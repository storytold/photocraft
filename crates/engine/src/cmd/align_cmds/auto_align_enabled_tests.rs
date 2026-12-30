//! #14198: Auto-Align Layers enabled state and layer collection across pixel, Background,
//! adjustment, fill, group, type, smart object, and shape layers.

use super::tests::paint_texture;
use super::*;

fn new_doc_with_two_layers() -> (Session, LayerId, LayerId) {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 300, "height": 240, "depth": 8, "background": "white"})).unwrap();
    let bg = s.active().unwrap().active_layer.unwrap();
    s.execute("layer.new.layer", json!({"name": "Pixel"})).unwrap();
    let p = s.active().unwrap().active_layer.unwrap();
    // The same detail on both layers, shifted, so Auto-Align has something to register.
    paint_texture(&mut s, bg, 20, 20);
    paint_texture(&mut s, p, 31, 13);
    (s, bg, p)
}

/// The layer `id` was moved from its offset onto the Background's texture at (20, 20).
fn assert_aligned(s: &Session, id: LayerId) {
    let b = s.active().unwrap().doc.layer(id).unwrap().surface().unwrap().content_bounds();
    assert!((b.x0 - 20).abs() <= 1 && (b.y0 - 20).abs() <= 1, "{b:?}");
}

#[test]
fn disabled_with_no_doc_or_single_layer() {
    let s = Session::new();
    assert!(!s.is_enabled("edit.autoAlignLayers"));

    let mut s2 = Session::new();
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
    assert!(s.is_enabled("edit.autoBlendLayers"));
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
    assert!(!s.is_enabled("edit.autoBlendLayers"));
    s.execute("edit.autoAlignLayers", json!({"projection": "reposition"})).unwrap();
    assert_aligned(&s, p);

    s.execute("layer.select", json!({"layer": bg.0})).unwrap();
    s.execute("layer.newAdjustmentLayer.invert", json!({})).unwrap();
    let adj = s.active().unwrap().active_layer.unwrap();
    s.execute("layer.select", json!({"layer": bg.0})).unwrap();
    s.execute("layer.select", json!({"layer": adj.0, "mode": "add"})).unwrap();
    assert!(s.is_enabled("edit.autoAlignLayers"));
    assert!(s.execute("edit.autoAlignLayers", json!({"projection": "reposition"})).is_err());

    s.execute("layer.select", json!({"layer": bg.0})).unwrap();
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

#[test]
fn a_fill_layer_in_the_selection_is_allowed_and_left_unchanged() {
    let (mut s, bg, p) = new_doc_with_two_layers();
    s.execute("layer.newFillLayer.solidColor", json!({"color": "#00ff00"})).unwrap();
    let fill = s.active().unwrap().active_layer.unwrap();
    let before = format!("{:?}", s.active().unwrap().doc.layer(fill).unwrap());

    s.execute("layer.select", json!({"layer": bg.0})).unwrap();
    s.execute("layer.select", json!({"layer": p.0, "mode": "add"})).unwrap();
    s.execute("layer.select", json!({"layer": fill.0, "mode": "add"})).unwrap();
    assert!(s.is_enabled("edit.autoAlignLayers"));
    s.execute("edit.autoAlignLayers", json!({"projection": "reposition"})).unwrap();
    assert_aligned(&s, p);
    assert_eq!(format!("{:?}", s.active().unwrap().doc.layer(fill).unwrap()), before);
}

#[test]
fn fill_layers_do_not_count_towards_the_two_pixel_layers() {
    let (mut s, bg, _) = new_doc_with_two_layers();
    s.execute("layer.newFillLayer.solidColor", json!({"color": "#00ff00"})).unwrap();
    let fill = s.active().unwrap().active_layer.unwrap();
    s.execute("layer.newFillLayer.solidColor", json!({"color": "#0000ff"})).unwrap();
    let fill2 = s.active().unwrap().active_layer.unwrap();

    for other in [bg, fill2] {
        s.execute("layer.select", json!({"layer": fill.0})).unwrap();
        s.execute("layer.select", json!({"layer": other.0, "mode": "add"})).unwrap();
        assert!(!s.is_enabled("edit.autoAlignLayers"));
        assert!(s.execute("edit.autoAlignLayers", json!({"projection": "reposition"})).is_err());
    }
}

#[test]
fn a_group_holding_several_layers_is_not_aligned() {
    let (mut s, bg, p) = new_doc_with_two_layers();
    s.execute("layer.new.layer", json!({"name": "Second"})).unwrap();
    let p2 = s.active().unwrap().active_layer.unwrap();
    paint_texture(&mut s, p2, 40, 7);
    s.execute("layer.new.group", json!({"name": "G"})).unwrap();
    let g = s.active().unwrap().active_layer.unwrap();
    s.execute("layer.moveTo", json!({"layer": p.0, "target": g.0, "position": "into"})).unwrap();
    s.execute("layer.moveTo", json!({"layer": p2.0, "target": g.0, "position": "into"})).unwrap();
    s.execute("layer.newFillLayer.solidColor", json!({"color": "#00ff00"})).unwrap();
    let fill = s.active().unwrap().active_layer.unwrap();
    let bounds = |s: &Session, id| s.active().unwrap().doc.layer(id).unwrap().surface().unwrap().content_bounds();
    let (b1, b2) = (bounds(&s, p), bounds(&s, p2));

    s.execute("layer.select", json!({"layer": g.0})).unwrap();
    s.execute("layer.select", json!({"layer": fill.0, "mode": "add"})).unwrap();
    // Not measured: a group with several layers counts for nothing, as before, so a fill layer
    // beside it leaves fewer than two pixel layers and the command stays greyed.
    assert!(!s.is_enabled("edit.autoAlignLayers"));
    assert!(s.execute("edit.autoAlignLayers", json!({"projection": "reposition"})).is_err());
    assert_eq!((bounds(&s, p), bounds(&s, p2)), (b1, b2));

    s.execute("layer.select", json!({"layer": g.0})).unwrap();
    s.execute("layer.select", json!({"layer": bg.0, "mode": "add"})).unwrap();
    assert!(!s.is_enabled("edit.autoAlignLayers"));

    // With two pixel layers selected beside it, the group is left alone.
    s.execute("layer.new.layer", json!({"name": "Third"})).unwrap();
    let p3 = s.active().unwrap().active_layer.unwrap();
    paint_texture(&mut s, p3, 25, 9);
    s.execute("layer.select", json!({"layer": g.0})).unwrap();
    s.execute("layer.select", json!({"layer": bg.0, "mode": "add"})).unwrap();
    s.execute("layer.select", json!({"layer": p3.0, "mode": "add"})).unwrap();
    assert!(s.is_enabled("edit.autoAlignLayers"));
    s.execute("edit.autoAlignLayers", json!({"projection": "reposition"})).unwrap();
    assert_eq!((bounds(&s, p), bounds(&s, p2)), (b1, b2));
}
