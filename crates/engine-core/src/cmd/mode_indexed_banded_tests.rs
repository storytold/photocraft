//! Banded Image › Mode › Indexed Color equivalence, budget, and large-canvas tests (#35277).

use super::*;

fn multi_layer_session(w: u32, h: u32, with_clear: bool) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": w, "height": h, "mode": "rgb", "depth": 8, "background": "transparent"})).unwrap();
    s.edit("paint base", |doc, active| {
        let bounds = doc.bounds();
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let fmt = surf.format();
        let n = fmt.channels();
        let mut data = Vec::with_capacity((w * h) as usize * n);
        let mut px = vec![0.0; n];
        for y in 0..h {
            for x in 0..w {
                let r = (x as f32 + 0.5) / w as f32;
                let g = (y as f32 + 0.5) / h as f32;
                let b = ((x * 5 + y * 11) % 29) as f32 / 28.0;
                let a = if with_clear && (x + y) % 19 == 0 {
                    0.0
                } else if with_clear && (x * 3 + y) % 23 == 0 {
                    0.35
                } else {
                    1.0
                };
                photocraft_raster::from_rgba_into(&fmt, [r, g, b, a], &mut px);
                data.extend_from_slice(&px);
            }
        }
        surf.write_region(bounds, &data);
        Ok(())
    })
    .unwrap();
    // Second semi-transparent layer so multi-layer compositing crosses the band boundary.
    s.edit("paint overlay", |doc, _| {
        let mut overlay = Layer::raster("Overlay", doc.pixel_format());
        let surf = overlay.surface_mut().unwrap();
        let fmt = surf.format();
        surf.fill_rect(Rect::new(0, 240, w as i32, 272.min(h as i32)), &photocraft_raster::from_rgba(&fmt, [0.9, 0.2, 0.4, 0.4]));
        doc.layers.push(overlay);
        Ok(())
    })
    .unwrap();
    s
}

fn exact_session(w: u32, h: u32, with_clear: bool) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": w, "height": h, "mode": "rgb", "depth": 8, "background": "transparent"})).unwrap();
    s.edit("paint exact", |doc, active| {
        let bounds = doc.bounds();
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let fmt = surf.format();
        let n = fmt.channels();
        let mut data = Vec::with_capacity((w * h) as usize * n);
        let mut px = vec![0.0; n];
        for y in 0..h {
            for x in 0..w {
                let k = (x + y * 3) % 12;
                let c = [((k * 21) % 256) as f32 / 255.0, ((k * 43) % 256) as f32 / 255.0, ((k * 71) % 256) as f32 / 255.0];
                let a = if with_clear && (x + y * 7) % 29 == 0 { 0.0 } else { 1.0 };
                photocraft_raster::from_rgba_into(&fmt, [c[0], c[1], c[2], a], &mut px);
                data.extend_from_slice(&px);
            }
        }
        surf.write_region(bounds, &data);
        Ok(())
    })
    .unwrap();
    s
}

fn snapshot_indexed(s: &Session) -> (Option<ColorTable>, String, Vec<f32>, Option<Vec<u8>>) {
    let doc = &s.active().unwrap().doc;
    let layer = &doc.layers[0];
    let surf = layer.surface().unwrap();
    let pixels = surf.read_region(doc.bounds());
    let indices = doc.color_indices.as_ref().and_then(|ci| ci.known(layer.id, surf, doc.bounds()));
    (doc.color_table.clone(), layer.name.clone(), pixels, indices)
}

#[test]
fn indexed_color_in_bands_matches_single_band_across_palettes_and_dithers() {
    // 300 rows cross a 256-row compositor band; 512 rows render as a single band.
    let (w, h) = (32, 300);
    let cases = [
        json!({"palette": "adaptive", "colors": 16, "dither": "none", "forced": "blackWhite", "transparency": true}),
        json!({"palette": "perceptual", "colors": 16, "dither": "pattern", "forced": "primaries", "transparency": true}),
        json!({"palette": "selective", "colors": 16, "dither": "noise", "forced": "none", "transparency": true}),
        json!({"palette": "adaptive", "colors": 16, "dither": "diffusion", "amount": 75, "forced": "blackWhite", "transparency": true}),
        json!({"palette": "web", "dither": "diffusion", "amount": 100, "forced": "none", "transparency": true, "matte": "gray"}),
        json!({"palette": "uniform", "colors": 27, "dither": "pattern", "forced": "blackWhite", "transparency": false}),
        json!({"palette": "uniform", "colors": 27, "dither": "diffusion", "forced": "primaries", "transparency": true, "matte": "#336699"}),
        json!({"palette": "systemMac", "dither": "noise", "transparency": false, "matte": "none"}),
        json!({"palette": "systemWindows", "dither": "diffusion", "transparency": true}),
    ];
    for params in &cases {
        let mut banded = multi_layer_session(w, h, true);
        let mut single = multi_layer_session(w, h, true);
        let r_banded = indexed_color_in_bands(&mut banded, params, 256).unwrap();
        let r_single = indexed_color_in_bands(&mut single, params, 512).unwrap();
        assert_eq!(r_banded, r_single, "reply mismatch for {params}");
        assert_eq!(snapshot_indexed(&banded), snapshot_indexed(&single), "output mismatch for {params}");
    }

    // Exact palette with and without transparency across band boundaries.
    for (with_clear, dither) in [(false, "none"), (true, "diffusion"), (true, "pattern")] {
        let params = json!({"palette": "exact", "forced": "blackWhite", "dither": dither, "transparency": with_clear});
        let mut banded = exact_session(w, h, with_clear);
        let mut single = exact_session(w, h, with_clear);
        let r_banded = indexed_color_in_bands(&mut banded, &params, 256).unwrap();
        let r_single = indexed_color_in_bands(&mut single, &params, 512).unwrap();
        assert_eq!(r_banded, r_single, "exact reply mismatch for {params}");
        assert_eq!(snapshot_indexed(&banded), snapshot_indexed(&single), "exact output mismatch for {params}");
    }
}

#[test]
fn indexed_color_budget_admits_large_panorama_and_refuses_extreme_canvas() {
    // 72,710 × 11,313 (822.6 MP, #35277) exceeded the old 8 GiB dense check (~30.4 GB)
    // but fits well inside the banded tiled layer budget (~4.15 GB <= 32 GiB).
    let panorama = check_indexed_budget(Rect::new(0, 0, 72_710, 11_313));
    if cfg!(target_pointer_width = "64") {
        assert!(panorama.is_ok(), "unexpected error on 64-bit target: {panorama:?}");
    } else {
        let err = panorama.unwrap_err().to_string();
        assert!(err.contains("the document was not changed"), "{err}");
    }
    // A 300,000 × 300,000 canvas (90 GP, ~450 GB of tiles) is still refused before rendering.
    let err = check_indexed_budget(Rect::new(0, 0, 300_000, 300_000)).unwrap_err().to_string();
    assert!(err.contains("the document was not changed"), "{err}");
}

#[test]
fn indexed_color_converts_sparse_canvas_above_old_8gib_dense_limit() {
    // 16,384 × 15,360 = 251.7 MP: under the old full-canvas check_dense_with (33 bytes/px + 1 GB
    // surface = 9.3 GiB > 8 GiB), this was refused immediately. With banded conversion and per-band
    // tile pruning, a sparse canvas converts cleanly in bounded memory.
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16_384, "height": 15_360, "background": "transparent"})).unwrap();
    s.edit("paint tile", |doc, active| {
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let fmt = surf.format();
        surf.fill_rect(Rect::new(10, 10, 20, 20), &photocraft_raster::from_rgba(&fmt, [1.0, 0.0, 0.0, 1.0]));
        Ok(())
    })
    .unwrap();
    let reply = s.execute("image.mode.indexedColor", json!({"palette": "web", "dither": "none", "transparency": true})).unwrap();
    assert_eq!(reply["colors"], json!(217));
    assert_eq!(reply["transparentIndex"], json!(216));
    let doc = &s.active().unwrap().doc;
    assert_eq!(doc.mode, ColorMode::Indexed);
    assert_eq!(doc.layers[0].name, "Index");
    assert_eq!(doc.layers[0].surface().unwrap().rgba(15, 15), [1.0, 0.0, 0.0, 1.0]);
    assert_eq!(doc.layers[0].surface().unwrap().rgba(0, 0)[3], 0.0);
}

#[test]
fn indexed_color_refuses_oversized_canvas_without_mutating_document() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 300_000, "height": 300_000, "background": "transparent"})).unwrap();
    let before = s.active().unwrap().history.past_len();
    let err = s.execute("image.mode.indexedColor", json!({"palette": "web", "dither": "none", "transparency": true})).unwrap_err().to_string();
    assert!(err.contains("the document was not changed"), "{err}");
    assert_eq!(s.active().unwrap().doc.mode, ColorMode::Rgb);
    assert_eq!(s.active().unwrap().history.past_len(), before);
}
