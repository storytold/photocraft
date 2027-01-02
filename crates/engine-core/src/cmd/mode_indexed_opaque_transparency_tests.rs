//! Indexed Color with Transparency on adds a transparent entry even on opaque 8-bit images (#29073),
//! while keeping the opaque layer as a Background rather than a transparent Index layer.

use super::*;

/// An opaque 8-bit (or `depth`-bit) RGB document containing the four distinct colours:
/// red, green, blue and yellow (none of them white).
fn opaque_four_color_session(depth: u32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 4, "height": 1, "mode": "rgb", "depth": depth, "background": "white"})).unwrap();
    let colors: [[f32; 4]; 4] = [[1.0, 0.0, 0.0, 1.0], [0.0, 1.0, 0.0, 1.0], [0.0, 0.0, 1.0, 1.0], [1.0, 1.0, 0.0, 1.0]];
    s.edit("setup", |doc, active| {
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let fmt = surf.format();
        for (x, c) in (0..).zip(colors) {
            surf.write_region(photocraft_geom::Rect::new(x, 0, x + 1, 1), &photocraft_raster::from_rgba(&fmt, c));
        }
        Ok(())
    })
    .unwrap();
    s
}

/// An opaque 8-bit RGB document with `count` distinct colours (up to 256).
fn opaque_n_color_session(count: usize) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": count, "height": 1, "mode": "rgb", "depth": 8, "background": "white"})).unwrap();
    s.edit("setup", |doc, active| {
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let fmt = surf.format();
        for i in 0..count {
            let r = ((i * 37) % 256) as f32 / 255.0;
            let g = ((i * 73) % 256) as f32 / 255.0;
            let b = (i % 256) as f32 / 255.0;
            surf.write_region(photocraft_geom::Rect::new(i as i32, 0, i as i32 + 1, 1), &photocraft_raster::from_rgba(&fmt, [r, g, b, 1.0]));
        }
        Ok(())
    })
    .unwrap();
    s
}

#[test]
fn opaque_four_color_exact_with_transparency_adds_fifth_transparent_entry() {
    let mut s = opaque_four_color_session(8);
    let before: Vec<[f32; 4]> = (0..4).map(|x| s.active().unwrap().doc.layers[0].surface().unwrap().rgba(x, 0)).collect();

    let reply = s.execute("image.mode.indexedColor", json!({"palette": "exact", "forced": "none", "dither": "none", "transparency": true})).unwrap();
    assert_eq!(reply, json!({"colors": 5, "transparentIndex": 4}));

    let doc = &s.active().unwrap().doc;
    let table = doc.color_table.as_ref().unwrap();
    assert_eq!(table.colors.len(), 5);
    assert_eq!(table.transparent, Some(4));

    let surf = doc.layers[0].surface().unwrap();
    let after: Vec<[f32; 4]> = (0..4).map(|x| surf.rgba(x, 0)).collect();
    assert_eq!(after, before);
    assert!(after.iter().all(|p| p[3] == 1.0), "every pixel stays opaque");

    let known = doc.color_indices.as_ref().unwrap().known(doc.layers[0].id, surf, doc.bounds()).unwrap();
    assert!(known.iter().all(|&i| i != 4), "no opaque pixel gets the transparent index");
}

#[test]
fn opaque_four_color_exact_without_transparency_has_four_entries() {
    let mut s = opaque_four_color_session(8);
    let reply = s.execute("image.mode.indexedColor", json!({"palette": "exact", "forced": "none", "dither": "none", "transparency": false})).unwrap();
    assert_eq!(reply, json!({"colors": 4, "transparentIndex": null}));

    let table = s.active().unwrap().doc.color_table.as_ref().unwrap();
    assert_eq!(table.colors.len(), 4);
    assert_eq!(table.transparent, None);
}

#[test]
fn opaque_web_with_transparency_gives_217_entries_with_last_transparent() {
    let mut s = opaque_four_color_session(8);
    let reply = s.execute("image.mode.indexedColor", json!({"palette": "web", "forced": "none", "dither": "none", "transparency": true})).unwrap();
    assert_eq!(reply, json!({"colors": 217, "transparentIndex": 216}));

    let table = s.active().unwrap().doc.color_table.as_ref().unwrap();
    assert_eq!(table.colors.len(), 217);
    assert_eq!(table.transparent, Some(216));
}

#[test]
fn opaque_computed_palettes_add_transparent_entry_counting_toward_colors() {
    for palette in ["perceptual", "selective", "adaptive"] {
        let mut s = opaque_n_color_session(32);
        let reply =
            s.execute("image.mode.indexedColor", json!({"palette": palette, "colors": 8, "forced": "none", "dither": "none", "transparency": true})).unwrap();
        let table = s.active().unwrap().doc.color_table.as_ref().unwrap();
        assert_eq!(table.colors.len(), 8, "{palette}: transparent entry counts towards Colors");
        assert_eq!(table.transparent, Some(7), "{palette}: transparent entry is last");
        assert_eq!(reply, json!({"colors": 8, "transparentIndex": 7}), "{palette}");
    }
}

#[test]
fn no_opaque_pixel_takes_transparent_entry_even_when_nearest_to_white() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 41, "height": 1, "mode": "rgb", "depth": 8, "background": "white"})).unwrap();
    s.edit("setup", |doc, active| {
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let fmt = surf.format();
        // One pure white pixel beside twenty light-gray and twenty black pixels: with 3-colour Adaptive
        // (2 opaque + white transparent), the opaque entries are black and ~206 gray (no white), so the
        // white pixel is exact-match closest to the transparent entry yet must still take an opaque entry.
        surf.write_region(photocraft_geom::Rect::new(0, 0, 1, 1), &photocraft_raster::from_rgba(&fmt, [1.0, 1.0, 1.0, 1.0]));
        for x in 1..21 {
            surf.write_region(photocraft_geom::Rect::new(x, 0, x + 1, 1), &photocraft_raster::from_rgba(&fmt, [0.8, 0.8, 0.8, 1.0]));
        }
        for x in 21..41 {
            surf.write_region(photocraft_geom::Rect::new(x, 0, x + 1, 1), &photocraft_raster::from_rgba(&fmt, [0.0, 0.0, 0.0, 1.0]));
        }
        Ok(())
    })
    .unwrap();
    s.execute("image.mode.indexedColor", json!({"palette": "adaptive", "colors": 3, "forced": "none", "dither": "none", "transparency": true})).unwrap();

    let doc = &s.active().unwrap().doc;
    let table = doc.color_table.as_ref().unwrap();
    let transparent = table.transparent.expect("transparent entry");
    assert_eq!(table.colors[usize::from(transparent)], [255, 255, 255], "transparent entry is white");
    assert!(
        !table.colors[..usize::from(transparent)].contains(&[255, 255, 255]),
        "opaque entries do not contain white, so the white pixel is nearest to the transparent entry"
    );
    let surf = doc.layers[0].surface().unwrap();
    let known = doc.color_indices.as_ref().unwrap().known(doc.layers[0].id, surf, doc.bounds()).unwrap();
    for x in 0..41 {
        assert_eq!(surf.rgba(x, 0)[3], 1.0, "pixel {x} stays opaque");
        assert_ne!(known[x as usize], transparent, "pixel {x} does not take the transparent index");
    }
}

#[test]
fn opaque_256_colors_exact_converts_without_transparent_entry_while_transparent_256_is_refused() {
    let mut opaque = opaque_n_color_session(256);
    let reply = opaque.execute("image.mode.indexedColor", json!({"palette": "exact", "forced": "none", "dither": "none", "transparency": true})).unwrap();
    assert_eq!(reply, json!({"colors": 256, "transparentIndex": null}));
    let table = opaque.active().unwrap().doc.color_table.as_ref().unwrap();
    assert_eq!(table.colors.len(), 256);
    assert_eq!(table.transparent, None);

    // 256 opaque colours plus one clear pixel is still refused with Exact + Transparency on.
    let mut with_clear = crate::session();
    with_clear.execute("file.new", json!({"width": 257, "height": 1, "mode": "rgb", "depth": 8, "background": "transparent"})).unwrap();
    with_clear
        .edit("setup", |doc, active| {
            let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
            let fmt = surf.format();
            for i in 0..256 {
                let r = ((i * 37) % 256) as f32 / 255.0;
                let g = ((i * 73) % 256) as f32 / 255.0;
                let b = (i % 256) as f32 / 255.0;
                surf.write_region(photocraft_geom::Rect::new(i, 0, i + 1, 1), &photocraft_raster::from_rgba(&fmt, [r, g, b, 1.0]));
            }
            Ok(())
        })
        .unwrap();
    assert!(with_clear.execute("image.mode.indexedColor", json!({"palette": "exact", "forced": "none", "dither": "none", "transparency": true})).is_err());
}

#[test]
fn uniform_and_system_palettes_on_opaque_images_keep_todays_table() {
    for (palette, expected_len) in [("uniform", 64), ("systemMac", 256), ("systemWindows", 256)] {
        let mut s = opaque_four_color_session(8);
        let reply =
            s.execute("image.mode.indexedColor", json!({"palette": palette, "colors": 64, "forced": "none", "dither": "none", "transparency": true})).unwrap();
        assert_eq!(reply, json!({"colors": expected_len, "transparentIndex": null}), "{palette}");
        let table = s.active().unwrap().doc.color_table.as_ref().unwrap();
        assert_eq!(table.colors.len(), expected_len, "{palette}");
        assert_eq!(table.transparent, None, "{palette}");
    }
}

#[test]
fn opaque_16bit_image_keeps_todays_behaviour_with_no_transparent_entry() {
    let mut s = opaque_four_color_session(16);
    let reply = s.execute("image.mode.indexedColor", json!({"palette": "exact", "forced": "none", "dither": "none", "transparency": true})).unwrap();
    assert_eq!(reply, json!({"colors": 4, "transparentIndex": null}));
    assert_eq!(s.active().unwrap().doc.color_table.as_ref().unwrap().transparent, None);
}

#[test]
fn opaque_indexed_image_stays_background_across_rgb_hide_and_rotate() {
    let mut s = opaque_four_color_session(8);
    s.execute("tools.setColors", json!({"background": "#00ff00"})).unwrap();
    s.execute("image.mode.indexedColor", json!({"palette": "exact", "forced": "none", "dither": "none", "transparency": true})).unwrap();

    let doc = &s.active().unwrap().doc;
    assert_eq!(doc.color_table.as_ref().unwrap().transparent, Some(4));
    let layer = &doc.layers[0];
    let id = layer.id;
    assert_eq!(layer.name, "Background");
    assert!(doc.is_background(id));
    assert!(layer.locks.transparency && layer.locks.position && !layer.locks.artboard);

    // Hiding via eye / Hide Layers works as today on an opaque Background.
    s.execute("layer.setProps", json!({"layer": id.0, "visible": false})).unwrap();
    assert!(!s.active().unwrap().doc.layer(id).unwrap().visible);
    s.execute("layer.setProps", json!({"layer": id.0, "visible": true})).unwrap();
    s.execute("layer.hideLayers", json!({})).unwrap();
    assert!(!s.active().unwrap().doc.layer(id).unwrap().visible);
    s.execute("layer.hideLayers", json!({})).unwrap();
    assert!(s.active().unwrap().doc.layer(id).unwrap().visible);

    // Rotate Canvas fills the corners with the background colour (opaque, not clear).
    let mut rotated = opaque_four_color_session(8);
    rotated.execute("tools.setColors", json!({"background": "#00ff00"})).unwrap();
    rotated.execute("image.mode.indexedColor", json!({"palette": "exact", "forced": "none", "dither": "none", "transparency": true})).unwrap();
    rotated.execute("image.rotation.arbitrary", json!({"angle": 30})).unwrap();
    let corner = rotated.active().unwrap().doc.layers[0].surface().unwrap().rgba(0, 0);
    assert_eq!(corner[3], 1.0, "corner is filled with background colour, not clear");

    // Going back to RGB keeps the Background and its locks.
    s.execute("image.mode.rgb", json!({})).unwrap();
    let doc = &s.active().unwrap().doc;
    let layer = doc.layer(id).unwrap();
    assert_eq!(layer.name, "Background");
    assert!(doc.is_background(id));
    assert!(layer.locks.transparency && layer.locks.position && !layer.locks.artboard);
}

#[test]
fn color_table_cleared_background_preserves_transparency_on_rotate_and_releases_rgb_locks() {
    let solid_red = || {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 4, "height": 4, "mode": "rgb", "depth": 8, "background": "white"})).unwrap();
        s.edit("setup", |doc, active| {
            let bounds = doc.bounds();
            let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
            let fmt = surf.format();
            surf.fill_rect(bounds, &photocraft_raster::from_rgba(&fmt, [1.0, 0.0, 0.0, 1.0]));
            Ok(())
        })
        .unwrap();
        s.execute("tools.setColors", json!({"background": "#00ff00"})).unwrap();
        s.execute("image.mode.indexedColor", json!({"palette": "exact", "forced": "none", "dither": "none", "transparency": false})).unwrap();
        s.execute("image.mode.colorTable", json!({"transparent": 0})).unwrap();
        s
    };

    // Rotation keeps the cleared pixels clear instead of compositing over the background colour.
    let mut rotated = solid_red();
    assert!(crate::extra_cmds::is_transparent_index(&rotated.active().unwrap().doc));
    rotated.execute("image.rotation.arbitrary", json!({"angle": 30})).unwrap();
    let doc = &rotated.active().unwrap().doc;
    let surf = doc.layers[0].surface().unwrap();
    assert_eq!(surf.rgba(0, 0)[3], 0.0, "rotated corner stays clear");
    assert_eq!(surf.rgba(doc.size.width as i32 / 2, doc.size.height as i32 / 2)[3], 0.0, "rotated centre stays clear");

    // Converting to RGB releases the Indexed-only transparency and position locks.
    let mut rgb = solid_red();
    let id = rgb.active().unwrap().doc.layers[0].id;
    rgb.execute("image.mode.rgb", json!({})).unwrap();
    let layer = rgb.active().unwrap().doc.layer(id).unwrap();
    assert!(!layer.locks.transparency && !layer.locks.position && !layer.locks.artboard);

    // By contrast, a fully opaque Indexed image with an unused transparent entry stays on the Background path.
    let mut opaque = opaque_four_color_session(8);
    opaque.execute("image.mode.indexedColor", json!({"palette": "exact", "forced": "none", "dither": "none", "transparency": true})).unwrap();
    assert!(!crate::extra_cmds::is_transparent_index(&opaque.active().unwrap().doc));
}

#[test]
fn opaque_two_color_computed_palettes_stay_within_two_color_budget() {
    for palette in ["adaptive", "perceptual", "selective"] {
        let mut s = opaque_n_color_session(2);
        let reply =
            s.execute("image.mode.indexedColor", json!({"palette": palette, "colors": 2, "forced": "none", "dither": "none", "transparency": true})).unwrap();
        assert_eq!(reply, json!({"colors": 2, "transparentIndex": 1}), "{palette}");
        let doc = &s.active().unwrap().doc;
        let table = doc.color_table.as_ref().unwrap();
        assert_eq!(table.colors.len(), 2, "{palette}: transparent entry counts toward 2-colour budget");
        assert_eq!(table.transparent, Some(1), "{palette}");
        let surf = doc.layers[0].surface().unwrap();
        let known = doc.color_indices.as_ref().unwrap().known(doc.layers[0].id, surf, doc.bounds()).unwrap();
        assert!(known.iter().all(|&i| i == 0), "{palette}: all opaque pixels map to the sole opaque entry");
        assert_eq!(surf.rgba(0, 0)[3], 1.0, "{palette}");
        assert_eq!(surf.rgba(1, 0)[3], 1.0, "{palette}");
    }
}

#[test]
fn forced_colours_filling_colors_leave_no_room_for_the_entry_on_opaque_images() {
    for palette in ["adaptive", "perceptual", "selective"] {
        // The default forced colours are black and white: they fill Colors 2, so the table stays at two entries.
        let mut s = opaque_n_color_session(32);
        let reply = s.execute("image.mode.indexedColor", json!({"palette": palette, "colors": 2, "dither": "none", "transparency": true})).unwrap();
        assert_eq!(reply, json!({"colors": 2, "transparentIndex": null}), "{palette}");
        let table = s.active().unwrap().doc.color_table.as_ref().unwrap();
        assert_eq!((table.colors.len(), table.transparent), (2, None), "{palette}");

        // With room for one more colour the entry counts toward Colors again.
        let mut s = opaque_n_color_session(32);
        let reply = s.execute("image.mode.indexedColor", json!({"palette": palette, "colors": 3, "dither": "none", "transparency": true})).unwrap();
        assert_eq!(reply, json!({"colors": 3, "transparentIndex": 2}), "{palette}");
    }
}

/// A 4×1 transparent document holding `pixels`.
fn session_with_pixels(pixels: [[f32; 4]; 4]) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 4, "height": 1, "mode": "rgb", "depth": 8, "background": "transparent"})).unwrap();
    s.edit("setup", |doc, active| {
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let fmt = surf.format();
        for (x, c) in (0..).zip(pixels) {
            surf.write_region(photocraft_geom::Rect::new(x, 0, x + 1, 1), &photocraft_raster::from_rgba(&fmt, c));
        }
        Ok(())
    })
    .unwrap();
    s
}

#[test]
fn image_with_clear_pixels_keeps_two_opaque_entries_at_two_colors() {
    let px = [[1.0, 0.0, 0.0, 1.0], [0.0, 0.0, 1.0, 1.0], [0.0, 1.0, 0.0, 1.0], [0.0, 0.0, 0.0, 0.0]];
    for palette in ["adaptive", "perceptual", "selective"] {
        let mut s = session_with_pixels(px);
        let reply =
            s.execute("image.mode.indexedColor", json!({"palette": palette, "colors": 2, "forced": "none", "dither": "none", "transparency": true})).unwrap();
        assert_eq!(reply, json!({"colors": 3, "transparentIndex": 2}), "{palette}: two opaque entries plus the transparent one");
    }
    // Uniform keeps black and blue: the cube's first two entries.
    let mut s = session_with_pixels([[0.0, 0.0, 0.0, 1.0], [0.0, 0.0, 1.0, 1.0], [0.0, 0.0, 1.0, 1.0], [0.0, 0.0, 0.0, 0.0]]);
    s.execute("image.mode.indexedColor", json!({"palette": "uniform", "colors": 2, "forced": "none", "dither": "none", "transparency": true})).unwrap();
    let doc = &s.active().unwrap().doc;
    let table = doc.color_table.as_ref().unwrap();
    assert_eq!(&table.colors[..2], &[[0, 0, 0], [0, 0, 255]]);
    assert_eq!(doc.layers[0].surface().unwrap().rgba(1, 0), [0.0, 0.0, 1.0, 1.0], "the blue pixel stays blue");
}
