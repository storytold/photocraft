//! #29328: with a layer mask active, `path.fill` fills the mask and leaves the layer's pixels
//! alone, also on an adjustment layer with a mask. Pixels targeted directly behave as before.

use serde_json::json;

use crate::Session;

/// A 64 x 48 RGB 8-bit document with a white Background, a pixel layer "Paint" over it filled
/// blue-green, and a saved path "Two" of two 16 x 16 squares at (8, 8) and (36, 8).
fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 64, "height": 48, "mode": "rgb", "depth": 8, "background": "white"})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Paint"})).unwrap();
    let id = s.active().unwrap().active_layer.unwrap();
    s.edit("paint", |doc, _| {
        let b = doc.bounds();
        let surf = doc.layer_mut(id).unwrap().surface_mut().unwrap();
        let fmt = surf.format();
        let px = photocraft_raster::from_rgba(&fmt, [0.1, 0.6, 0.7, 1.0]);
        let data: Vec<f32> = (0..(b.width() * b.height()) as usize).flat_map(|_| px.iter().copied()).collect();
        surf.write_region(b, &data);
        Ok(())
    })
    .unwrap();
    let square = |x: f64| json!({"closed": true, "knots": [[x, 8.0], [x + 16.0, 8.0], [x + 16.0, 24.0], [x, 24.0]]});
    s.execute("path.set", json!({"name": "Two", "path": {"subpaths": [square(8.0), square(36.0)]}})).unwrap();
    s
}

fn rgba(s: &Session, x: i32, y: i32) -> [f32; 4] {
    let d = s.active().unwrap();
    d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap().rgba(x, y)
}

fn mask_at(s: &Session, x: i32, y: i32) -> f32 {
    let d = s.active().unwrap();
    d.doc.layer(d.active_layer.unwrap()).unwrap().mask.as_ref().unwrap().surface.sample_channel(x, y, 0)
}

fn add_mask(s: &mut Session) {
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
}

#[test]
fn a_pixel_layers_targeted_mask_is_filled_and_the_pixels_stay() {
    let mut s = session();
    add_mask(&mut s);
    let before = rgba(&s, 12, 12);
    let outside = mask_at(&s, 50, 40);
    let steps = s.active().unwrap().history.entries();
    s.execute("path.fill", json!({"name": "Two", "color": "#000000", "target": "mask"})).unwrap();
    assert_eq!(mask_at(&s, 12, 12), 0.0, "inside the first square the mask is black");
    assert_eq!(mask_at(&s, 40, 12), 0.0, "inside the second square too");
    assert_eq!(mask_at(&s, 50, 40), outside, "outside the path the mask is unchanged");
    assert_eq!(rgba(&s, 12, 12), before, "the layer's own pixels stay as they were");
    let entries = s.active().unwrap().history.entries();
    assert_eq!(entries.len(), steps.len() + 1, "one undo step: {entries:?}");
    assert_eq!(entries.last().map(String::as_str), Some("Fill Path"));
    s.undo();
    assert_eq!(mask_at(&s, 12, 12), outside, "undo brings the mask back");
}

#[test]
fn an_adjustment_layers_targeted_mask_is_filled_and_nothing_is_refused() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 64, "height": 48, "mode": "rgb", "depth": 8, "background": "white"})).unwrap();
    s.execute("layer.newAdjustmentLayer.invert", json!({})).unwrap();
    add_mask(&mut s);
    s.execute("path.set", json!({"name": "work", "path": {"subpaths": [{"closed": true, "knots": [[8, 8], [24, 8], [24, 24], [8, 24]]}]}})).unwrap();
    let steps = s.active().unwrap().history.entries();
    s.execute("path.fill", json!({"name": "work", "color": "#000000", "target": "mask"})).unwrap();
    assert_eq!(mask_at(&s, 12, 12), 0.0, "the adjustment layer's mask is filled");
    assert_eq!(mask_at(&s, 40, 40), 1.0, "the rest of the mask stays");
    assert_eq!(s.active().unwrap().history.entries().len(), steps.len() + 1);
    s.undo();
    assert_eq!(mask_at(&s, 12, 12), 1.0);
}

#[test]
fn without_a_mask_the_adjustment_layer_is_still_refused() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 64, "height": 48, "mode": "rgb", "depth": 8, "background": "white"})).unwrap();
    s.execute("layer.newAdjustmentLayer.invert", json!({})).unwrap();
    // A new adjustment layer gets a white mask by default; delete it to reach the no-mask case.
    s.execute("layer.layerMask.delete", json!({})).unwrap();
    s.execute("path.set", json!({"name": "work", "path": {"subpaths": [{"closed": true, "knots": [[8, 8], [24, 8], [24, 24], [8, 24]]}]}})).unwrap();
    let e = s.execute("path.fill", json!({"name": "work", "color": "#000000"})).unwrap_err().to_string();
    assert!(e.contains("Fill Path needs a pixel layer"), "{e}");
    assert!(s.execute("path.fill", json!({"name": "work", "color": "#000000", "target": "mask"})).is_err(), "no mask to fill");
}

#[test]
fn with_pixels_targeted_nothing_changes_even_with_a_mask() {
    let mut s = session();
    add_mask(&mut s);
    let outside_mask = mask_at(&s, 12, 12);
    s.execute("path.fill", json!({"name": "Two", "color": "#000000"})).unwrap();
    assert_eq!(rgba(&s, 12, 12)[3], 1.0, "the pixels are filled as before");
    assert_eq!(&rgba(&s, 12, 12)[..3], &[0.0, 0.0, 0.0], "black fills the pixels");
    assert_eq!(mask_at(&s, 12, 12), outside_mask, "the mask stays as it was");
    assert_eq!(rgba(&s, 50, 40)[3], 1.0, "pixels outside the path stay");
}

#[test]
fn selection_antialias_and_feather_shape_the_mask_fill() {
    let mut s = session();
    add_mask(&mut s);
    // A selection covering only the first square's left half: the path's left half is filled, the
    // right half outside the selection stays.
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 16, "height": 48})).unwrap();
    s.execute("path.fill", json!({"name": "Two", "color": "#000000", "target": "mask"})).unwrap();
    assert_eq!(mask_at(&s, 12, 12), 0.0, "selected part of the path is filled");
    assert_eq!(mask_at(&s, 20, 12), 1.0, "part of the path outside the selection is not");
    assert_eq!(mask_at(&s, 40, 12), 1.0, "the other square is outside the selection too");
    s.execute("select.deselect", json!({})).unwrap();
    // A feather of 4 px softens the mask's edge inside the path.
    s.execute("path.fill", json!({"name": "Two", "color": "#ffffff", "target": "mask", "feather": 4.0})).unwrap();
    let edge = mask_at(&s, 8, 16);
    assert!(edge > 0.0 && edge < 1.0, "a soft edge on the mask, got {edge}");
}

#[test]
fn a_pixel_layers_mask_target_with_pixel_lock_is_refused_like_edit_fill() {
    // Lock pixels refuses an edit to the layer's pixels, not to its mask: Edit › Fill works the
    // same way, so the mask fill goes through as it does there.
    let mut s = session();
    add_mask(&mut s);
    let id = s.active().unwrap().active_layer.unwrap();
    s.edit("lock", |doc, _| {
        doc.layer_mut(id).unwrap().locks.pixels = true;
        Ok(())
    })
    .unwrap();
    s.execute("path.fill", json!({"name": "Two", "color": "#000000", "target": "mask"})).unwrap();
    assert_eq!(mask_at(&s, 12, 12), 0.0, "the mask is filled under a pixel lock");
    let e = s.execute("path.fill", json!({"name": "Two", "color": "#000000"})).unwrap_err().to_string();
    assert!(e.contains("locked"), "the layer's pixels themselves are still refused: {e}");
}
