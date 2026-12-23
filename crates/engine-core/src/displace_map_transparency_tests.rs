//! #29510: Displace reads its map as laid over white.

use photocraft_geom::Rect;
use serde_json::json;

/// Displaces a patterned layer (or smart object) by an 8x8 map: red 64, green 192 on the left,
/// `right` on the right. The map is an open document, or the same document saved as a file.
fn displaced(right: [f32; 4], smart: bool, file: bool) -> Vec<f32> {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 48, "height": 32})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("pattern", |doc, active| {
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        for y in 0..32 {
            for x in 0..48 {
                surf.write_pixel(x, y, &[x as f32 / 47.0, y as f32 / 31.0, 0.5, 1.0]);
            }
        }
        Ok(())
    })
    .unwrap();
    if smart {
        s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    }
    s.execute("file.new", json!({"width": 8, "height": 8, "background": "transparent"})).unwrap();
    s.edit("map", |doc, _| {
        let bottom = doc.layers[0].id;
        let surf = doc.layer_mut(bottom).unwrap().surface_mut().unwrap();
        surf.fill_rect(Rect::new(0, 0, 4, 8), &[64.0 / 255.0, 192.0 / 255.0, 0.0, 1.0]);
        surf.fill_rect(Rect::new(4, 0, 8, 8), &right);
        Ok(())
    })
    .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let mut params = json!({"horizontal": 10, "vertical": 10, "fit": "stretch", "undefinedAreas": "repeat"});
    if file {
        let path = dir.path().join("map.png");
        let png = photocraft_io::export(&s.active().unwrap().doc, "png", &Default::default()).unwrap();
        std::fs::write(&path, png.bytes).unwrap();
        params["mapPath"] = json!(path.to_string_lossy());
    } else {
        params["mapDocument"] = json!(1);
    }
    s.set_active(0);
    s.execute("filter.distort.displace", params).unwrap();
    let doc = &s.active().unwrap().doc;
    photocraft_compose::flatten(doc).px.iter().flatten().copied().collect()
}

/// Equal within one 8-bit level: laying over white can round a map value differently from the
/// same grey stored directly.
fn assert_close(a: &[f32], b: &[f32], what: &str) {
    assert_eq!(a.len(), b.len(), "{what}");
    let worst = a.iter().zip(b).map(|(a, b)| (a - b).abs()).fold(0.0f32, f32::max);
    assert!(worst < 1.5 / 255.0, "{what}: off by {worst}");
}

/// Checks that `right` displaces as the opaque `same` does, on a layer and as a smart filter, with
/// the map read from an open document and from a file.
fn assert_displaces_like(right: [f32; 4], same: [f32; 4]) {
    for smart in [false, true] {
        let expected = displaced(same, smart, false);
        for file in [false, true] {
            assert_close(&displaced(right, smart, file), &expected, &format!("smart object: {smart}, map file: {file}"));
        }
    }
}

#[test]
fn transparent_map_areas_displace_like_white() {
    assert_displaces_like([0.0, 0.0, 0.0, 0.0], [1.0, 1.0, 1.0, 1.0]);
}

#[test]
fn partly_transparent_map_pixels_are_laid_over_white() {
    // Black painted at level 128 of 255 over white leaves level 127.
    let grey = 127.0 / 255.0;
    assert_displaces_like([0.0, 0.0, 0.0, 128.0 / 255.0], [grey, grey, grey, 1.0]);
}
