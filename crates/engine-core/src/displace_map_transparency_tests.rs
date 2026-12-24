//! #29510: Displace reads its map as laid over white.

use photocraft_geom::Rect;
use serde_json::json;

/// Displaces a patterned layer (or smart object) by an 8x8 map: red 64, green 192 on the left,
/// `right` on the right. The map is an open document (or with `single_layer` its one layer), or the
/// same document saved as a file.
fn displaced(right: [f32; 4], smart: bool, file: bool, single_layer: bool, scale: i32) -> Vec<f32> {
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
    let mut params = json!({"horizontal": scale, "vertical": scale, "fit": "stretch", "undefinedAreas": "repeat"});
    if file {
        let path = dir.path().join("map.png");
        let png = photocraft_io::export(&s.active().unwrap().doc, "png", &Default::default()).unwrap();
        std::fs::write(&path, png.bytes).unwrap();
        params["mapPath"] = json!(path.to_string_lossy());
    } else {
        params["mapDocument"] = json!(1);
    }
    if single_layer {
        params["mapLayer"] = json!(s.active().unwrap().doc.layers[0].id.0);
    }
    s.set_active(0);
    s.execute("filter.distort.displace", params).unwrap();
    let doc = &s.active().unwrap().doc;
    photocraft_compose::flatten(doc).px.iter().flatten().copied().collect()
}

/// Checks that `right` displaces as the opaque `same` does, on a layer and as a smart filter, with
/// the map read from an open document and from a file.
fn assert_displaces_like(right: [f32; 4], same: [f32; 4], scale: i32) {
    for smart in [false, true] {
        let expected = displaced(same, smart, false, false, scale);
        for file in [false, true] {
            assert_eq!(displaced(right, smart, file, false, scale), expected, "smart object: {smart}, map file: {file}");
        }
    }
}

#[test]
fn transparent_map_areas_displace_like_white() {
    assert_displaces_like([0.0, 0.0, 0.0, 0.0], [1.0, 1.0, 1.0, 1.0], 10);
}

#[test]
fn partly_transparent_map_pixels_are_laid_over_white() {
    // Black painted at level 128 of 255 over white leaves level 127.
    let grey = 127.0 / 255.0;
    assert_displaces_like([0.0, 0.0, 0.0, 128.0 / 255.0], [grey, grey, grey, 1.0], 10);
}

#[test]
fn a_partly_transparent_map_is_the_same_from_a_file_and_embedded() {
    // Level 64 painted at 168 of 255 over white mixes to 129.17, between two levels. At 999 % that
    // fraction would move pixels, so every path has to round it to 129.
    let level = 64.0 / 255.0;
    let grey = 129.0 / 255.0;
    assert_displaces_like([level, level, level, 168.0 / 255.0], [grey, grey, grey, 1.0], 999);
}

#[test]
fn a_single_layer_map_counts_its_unpainted_area_as_white() {
    // Nothing is painted on the right, so the layer's painted area is only the left half.
    for smart in [false, true] {
        let expected = displaced([1.0; 4], smart, false, false, 10);
        assert_eq!(displaced([0.0; 4], smart, false, true, 10), expected, "smart object: {smart}");
    }
}
