use super::*;

#[path = "canvas_size_background_crop_tests.rs"]
mod canvas_size_background_crop_tests;

#[test]
fn crop_rejects_rectangles_that_would_wrap() {
    let mut s = session();
    // 2^32 + 100 wrapped to `x = 100` through the narrowing casts: a crop rectangle
    // somewhere unrelated to the numbers passed.
    let err = s.execute("image.crop", json!({"x": 4_294_967_396_i64, "y": 0, "width": 10, "height": 10})).unwrap_err();
    assert!(err.to_string().contains("32-bit"), "{err}");
    // In-range rectangles past the canvas still work (clamped by the crop itself).
    s.execute("image.crop", json!({"x": -10, "y": -10, "width": 1000, "height": 1000})).unwrap();
}

/// A crop whose translation to the origin can't be represented in i32 is rejected before
/// anything changes (#959): `-i32::MIN` overflowed the negation in `crop_doc`, `x + width`
/// past i32::MAX silently shortened the crop, and an origin one past i32::MIN moved the
/// layer pixels beyond i32::MAX (a length-mismatch panic while translating surfaces).
#[test]
fn crop_rejects_origins_that_cannot_move_to_zero() {
    const MIN: i64 = i32::MIN as i64;
    const MAX: i64 = i32::MAX as i64;
    let cases = [
        json!({"x": MIN, "y": 0, "width": 1, "height": 1}),
        json!({"x": 0, "y": MIN, "width": 1, "height": 1}),
        json!({"x": MIN, "y": MIN, "width": 1, "height": 1}),
        json!({"x": MIN, "y": 0, "width": 1, "height": 1, "deleteCroppedPixels": false}),
        json!({"x": MAX - 5, "y": 0, "width": 10, "height": 1}),
        json!({"x": 0, "y": MAX - 5, "width": 1, "height": 10}),
        json!({"x": MIN + 1, "y": 0, "width": 1, "height": 1, "deleteCroppedPixels": false}),
        json!({"x": 0, "y": MIN + 1, "width": 1, "height": 1, "deleteCroppedPixels": false}),
    ];
    for p in cases {
        let mut s = session();
        let before = s.active().unwrap().doc.clone();
        let (rev, steps) = (s.active().unwrap().revision, s.active().unwrap().history.entries().len());
        let err = s.execute("image.crop", p.clone()).unwrap_err();
        assert!(matches!(err, EngineError::BadParams { .. }), "{p}: {err}");
        assert!(err.to_string().contains("32-bit"), "{p}: {err}");
        let st = s.active().unwrap();
        assert!(std::sync::Arc::ptr_eq(&st.doc, &before), "{p}: document changed");
        assert_eq!(st.doc.size, Size::new(40, 20), "{p}");
        assert_eq!(st.doc.layers[1].surface().unwrap().content_bounds(), Rect::new(10, 5, 20, 15), "{p}");
        assert_eq!((st.revision, st.history.entries().len()), (rev, steps), "{p}: history step recorded");
    }
    // Control: a legal negative origin past the canvas still crops (and extends) the canvas.
    let mut s = session();
    s.execute("image.crop", json!({"x": -10, "y": -5, "width": 60, "height": 30})).unwrap();
    assert_eq!(doc(&s).size, Size::new(60, 30));
    assert_eq!(doc(&s).layers[1].surface().unwrap().pixel(20, 10), vec![1.0, 0.0, 0.0, 1.0]);
    // A far-off crop that deletes the (non-overlapping) pixels has nothing left to move.
    let mut s = session();
    s.execute("image.crop", json!({"x": MIN + 1, "y": 0, "width": 1, "height": 1})).unwrap();
    assert_eq!(doc(&s).size, Size::new(1, 1));
}

fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 20})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("paint", |doc, active| {
        let l = doc.layer_mut(active.unwrap()).unwrap();
        l.surface_mut().unwrap().fill_rect(Rect::new(10, 5, 20, 15), &[1.0, 0.0, 0.0, 1.0]);
        l.mask = Some(photocraft_doc::LayerMask::reveal_all());
        l.effects.items.push(Effect::default_drop_shadow());
        Ok(())
    })
    .unwrap();
    s
}

fn doc(s: &Session) -> &Document {
    &s.active().unwrap().doc
}

/// A layer's stored PSD rect follows a crop and is dropped by a resample, so a later save never
/// reuses a rect in an old coordinate system.
#[test]
fn stored_psd_rect_follows_a_crop_and_is_dropped_by_a_resize() {
    let stored = Rect::new(0, 0, 40, 20);
    let mut s = session();
    s.edit("psd rect", |doc, active| {
        doc.layer_mut(active.unwrap()).unwrap().psd_rect = Some(stored);
        Ok(())
    })
    .unwrap();
    s.execute("image.crop", json!({"x": 5, "y": 2, "width": 20, "height": 10})).unwrap();
    assert_eq!(doc(&s).layers[1].psd_rect, Some(Rect::new(-5, -2, 35, 18)));
    s.execute("image.imageSize", json!({"width": 10, "height": 5})).unwrap();
    assert_eq!(doc(&s).layers[1].psd_rect, None);
}

/// An original, generated two-colour tile is enough to distinguish a resized repeat from the
/// initial scale, including after an imported fill cache is discarded or a PSD is reopened.
#[test]
fn image_size_scales_pattern_fill_model_and_redraw_independently_of_scale_styles() {
    use photocraft_doc::{Fill, Pattern};

    let mut source = crate::session();
    source.execute("file.new", json!({"width": 64, "height": 48, "background": "white"})).unwrap();
    source
        .edit("Test pattern", |doc, _| {
            let mut tile = Surface::new(PixelFormat::RGBA8);
            tile.fill_rect(Rect::new(0, 0, 4, 8), &[1.0, 0.0, 0.0, 1.0]);
            tile.fill_rect(Rect::new(4, 0, 8, 8), &[0.0, 0.0, 1.0, 1.0]);
            let mut pattern = Pattern::new("Test stripes", tile, 8, 8);
            pattern.id = "resize-test-stripes".into();
            doc.patterns.push(pattern);
            Ok(())
        })
        .unwrap();
    source.execute("select.rect", json!({"x": 8, "y": 8, "width": 48, "height": 32})).unwrap();
    source.execute("layer.newFillLayer.pattern", json!({"pattern": "resize-test-stripes", "scale": 100, "phase": [4, 2]})).unwrap();
    let source_doc = doc(&source).clone();
    let psd = photocraft_io::export(&source_doc, "pattern.psd", &Default::default()).unwrap().bytes;
    let imported = photocraft_io::import("pattern.psd", &psd).unwrap().document;
    let pattern_layer = |d: &Document| d.layers.iter().find(|l| matches!(l.content, LayerContent::Fill(Fill::Pattern { .. }))).unwrap().id;
    let original = photocraft_compose::render(&source_doc, source_doc.bounds());

    for scale_styles in [false, true] {
        for (initial, cached) in [(&source_doc, false), (&imported, true)] {
            let mut s = crate::session();
            s.add_document(initial.clone(), None);
            let id = pattern_layer(doc(&s));
            let layer = doc(&s).layer(id).unwrap();
            assert_eq!(layer.fill_cache.is_some(), cached, "fixture cache");
            let LayerContent::Fill(Fill::Pattern { scale: old_scale, phase: old_phase, .. }) = &layer.content else { panic!("pattern fill") };
            let (old_scale, old_phase) = (*old_scale, *old_phase);
            s.execute("image.imageSize", json!({"width": 32, "height": 24, "resample": "nearest", "scaleStyles": scale_styles})).unwrap();
            let resized = doc(&s);
            let layer = resized.layer(id).unwrap();
            let LayerContent::Fill(fill @ Fill::Pattern { scale, phase, .. }) = &layer.content else { panic!("pattern fill") };
            let factor = resized.size.width as f32 / initial.size.width as f32;
            assert!((*scale - old_scale * factor).abs() < 1e-5, "scaleStyles={scale_styles}, cached={cached}: {scale}");
            assert_eq!(*phase, (old_phase.0 * factor, old_phase.1 * factor));
            if cached {
                assert_eq!(&layer.fill_cache.as_ref().expect("resized cached pixels").fill, fill);
            }
            let bytes = photocraft_io::export(resized, "resized.psd", &Default::default()).unwrap().bytes;
            let mut saved = photocraft_io::import("resized.psd", &bytes).unwrap().document;
            let saved_layer = saved.layer_mut(pattern_layer(&saved)).unwrap();
            assert_eq!(saved_layer.content, layer.content, "the editable PSD descriptor survives round-trip");
            // Force a redraw from the saved model, as an editor that reads the fill descriptor
            // does. The selected rectangle's interior has tile edges aligned to the half-scale
            // pixel grid, so its original pixel colours should agree exactly after nearest resize.
            saved_layer.fill_cache = None;
            let redraw = photocraft_compose::render(&saved, saved.bounds());
            for y in 6..18 {
                for x in 6..26 {
                    let before = original.px[(2 * y * 64 + 2 * x) as usize];
                    let after = redraw.px[(y * 32 + x) as usize];
                    assert_eq!(after, before, "scaleStyles={scale_styles}, cached={cached}, pixel {x},{y}");
                }
            }
            s.undo();
            assert_eq!(*doc(&s), *initial, "undo restores the original scale and cache");
        }
    }
    // A proportional resize may round a canvas edge. Keep its useful imported rendering in
    // that case, but do not label an anisotropically stretched cache as a uniform pattern.
    for (width, height, keep_cache) in [(31, 23, true), (32, 48, false)] {
        let mut s = crate::session();
        s.add_document(imported.clone(), None);
        let id = pattern_layer(doc(&s));
        s.execute("image.imageSize", json!({"width": width, "height": height, "resample": "nearest"})).unwrap();
        let layer = doc(&s).layer(id).unwrap();
        assert_eq!(layer.fill_cache.is_some(), keep_cache, "{width}×{height}");
    }
}

/// Document-wide conversions must move every stored video frame, not just the displayed one (#4956).
#[test]
fn crop_moves_stored_video_frames() {
    let mut s = session();
    s.edit("video", |doc, active| {
        let l = doc.layer_mut(active.unwrap()).unwrap();
        let frame = l.surface().unwrap().clone();
        let mut v = photocraft_doc::VideoData::new(vec![frame.clone(), frame.clone()], 24.0);
        v.original_frames = Some(vec![frame.clone(), frame]);
        l.video = Some(v);
        Ok(())
    })
    .unwrap();
    s.execute("image.crop", json!({"x": -10, "y": -5, "width": 60, "height": 30})).unwrap();
    let v = doc(&s).layers[1].video.as_ref().unwrap();
    let red = vec![1.0, 0.0, 0.0, 1.0];
    for frame in v.frames.iter().chain(v.original_frames.iter().flatten()) {
        assert_eq!(frame.pixel(20, 10), red);
        assert_eq!(frame.pixel(5, 5)[3], 0.0);
    }
}

/// Delete Cropped Pixels on a shrinking crop deletes the cropped area from every stored video
/// frame (and the original footage), not just the displayed one (#4956).
#[test]
fn delete_cropped_pixels_crops_stored_video_frames() {
    let mut s = session();
    s.edit("video", |doc, active| {
        let l = doc.layer_mut(active.unwrap()).unwrap();
        let red = l.surface().unwrap().clone();
        let mut blue = red.clone();
        blue.fill_rect(Rect::new(0, 0, 40, 20), &[0.0, 0.0, 1.0, 1.0]);
        let mut v = photocraft_doc::VideoData::new(vec![red.clone(), blue.clone()], 24.0);
        v.original_frames = Some(vec![red, blue]);
        l.video = Some(v);
        Ok(())
    })
    .unwrap();
    s.execute("image.crop", json!({"x": 15, "y": 0, "width": 25, "height": 20, "deleteCroppedPixels": true})).unwrap();
    assert_eq!(doc(&s).size, Size::new(25, 20));
    let v = doc(&s).layers[1].video.as_ref().unwrap();
    let originals = v.original_frames.as_ref().unwrap();
    assert_eq!((v.frames.len(), originals.len()), (2, 2));
    for frames in [&v.frames, originals] {
        // The red square (10..20, 5..15) keeps only its right half; the full blue frame
        // keeps exactly the 25×20 crop.
        assert_eq!(frames[0].content_bounds(), Rect::new(0, 5, 5, 15));
        assert_eq!(frames[0].pixel(2, 10), vec![1.0, 0.0, 0.0, 1.0]);
        assert_eq!(frames[1].content_bounds(), Rect::new(0, 0, 25, 20));
        assert_eq!(frames[1].pixel(24, 19), vec![0.0, 0.0, 1.0, 1.0]);
    }
}

/// Resample on with only a new resolution keeps the print size, as Photoshop's Image Size
/// does (an action's `imageSize` with `Rslt` alone); without `keepPrintSize` only the
/// resolution changes.
#[test]
fn image_size_keep_print_size_resamples_to_the_resolution() {
    let mut s = session();
    s.execute("image.imageSize", json!({"resolution": 144, "resample": "bicubic"})).unwrap();
    assert_eq!((doc(&s).size, doc(&s).resolution_dpi), (Size::new(40, 20), 144.0));
    s.execute("image.imageSize", json!({"resolution": 288, "resample": "bicubic", "keepPrintSize": true})).unwrap();
    assert_eq!((doc(&s).size, doc(&s).resolution_dpi), (Size::new(80, 40), 288.0));
    // An explicit side still wins.
    s.execute("image.imageSize", json!({"width": 20, "resolution": 72, "resample": "bicubic", "keepPrintSize": true})).unwrap();
    assert_eq!(doc(&s).size, Size::new(20, 10));
}

#[test]
fn image_size_scales_everything() {
    for resample in ["bicubic", "bicubicSmoother", "bicubicSharper", "bicubicAutomatic", "automatic", "bilinear", "nearest", "lanczos", "preserveDetails"] {
        let mut s = session();
        s.execute("image.imageSize", json!({"width": 80, "resample": resample})).unwrap();
        let d = doc(&s);
        assert_eq!(d.size, Size::new(80, 40), "{resample}");
        let l = &d.layers[1];
        let b = l.surface().unwrap().content_bounds();
        assert!((b.x0 - 20).abs() <= 1 && (b.x1 - 40).abs() <= 1, "{resample} {b:?}");
        let Effect::DropShadow(sh) = &l.effects.items[0] else { panic!() };
        assert_eq!(sh.distance, 10.0);
        assert_eq!(l.mask.as_ref().unwrap().surface.default_pixel(), vec![1.0]);
    }
}

/// The canvas border stays opaque after Image Size (it used to fade into transparency, so a
/// Background or a 200 % export got a translucent frame), and a full selection stays full.
/// #1544: 64 x 48 to 300000 x 300000 (90 billion pixels) started allocating resampled bands
/// without a budget. It is refused before any allocation and the document is untouched; a
/// change of resolution only, and an ordinary resize, still work.
#[test]
fn image_size_refuses_a_raster_past_the_budget() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 64, "height": 48})).unwrap();
    let before = (doc(&s).size, s.active().unwrap().history.past_len());
    let err = s.execute("image.imageSize", json!({"width": 300_000, "height": 300_000})).unwrap_err().to_string();
    assert!(err.contains("megapixels"), "{err}");
    assert_eq!((doc(&s).size, s.active().unwrap().history.past_len()), before);
    s.execute("image.imageSize", json!({"width": 300_000, "height": 300_000, "resample": "none", "resolution": 300})).unwrap();
    s.execute("image.imageSize", json!({"width": 128, "height": 96})).unwrap();
    assert_eq!(doc(&s).size, Size::new(128, 96));
}

#[test]
fn image_size_keeps_canvas_edges_opaque() {
    for depth in [8, 16, 32] {
        for (w, resample) in
            [(60, "bicubic"), (41, "lanczos"), (15, "bilinear"), (77, "preserveDetails"), (21, "bicubicSharper"), (47, "automatic"), (9, "bicubicAutomatic")]
        {
            let mut s = crate::session();
            s.execute("file.new", json!({"width": 30, "height": 20, "depth": depth, "background": "#336699"})).unwrap();
            s.execute("select.all", json!({})).unwrap();
            // The Crop tool's W x H x Resolution mode still resamples the selection with the
            // pixels: a full selection keeps reaching the canvas edges.
            let mut cropped = (*doc(&s)).clone();
            let ch = (20 * w + 15) / 30;
            resample_doc(&mut cropped, "test", w, ch, Resample::Bicubic).unwrap();
            let sel = cropped.selection.as_ref().unwrap();
            let (x1, y1) = (cropped.size.width as i32 - 1, cropped.size.height as i32 - 1);
            for (x, y) in [(0, 0), (x1, 0), (0, y1), (x1, y1)] {
                assert!(sel.pixel(x, y)[0] > 0.99, "{depth} {resample}: selection at ({x},{y})");
            }
            s.execute("image.imageSize", json!({"width": w, "resample": resample})).unwrap();
            let d = doc(&s);
            // Image Size drops the selection when it resamples (#13856).
            assert!(d.selection.is_none(), "{depth} {resample}: Image Size dropped the selection");
            let flat = photocraft_compose::flatten(d);
            let (w, h) = (flat.rect.width() as usize, flat.rect.height() as usize);
            let mid = flat.px[(h / 2) * w + w / 2];
            assert!((mid[3] - 1.0).abs() < 1e-3, "{depth} {resample}: {mid:?}");
            for p in &flat.px {
                let off = p.iter().zip(mid).map(|(a, b)| (a - b).abs()).fold(0.0f32, f32::max);
                assert!(off < 0.01, "{depth} {resample} {w}: {p:?} vs {mid:?}");
            }
        }
    }
}

#[test]
fn resolution_only_change() {
    let mut s = session();
    let r = s.execute("image.imageSize", json!({"resolution": 300, "resample": "none", "width": 999})).unwrap();
    assert_eq!(doc(&s).size, Size::new(40, 20));
    assert_eq!(doc(&s).resolution_dpi, 300.0);
    // #1815: the result is the size the document has, not the ignored request.
    assert_eq!(r, json!({"width": 40, "height": 20}));
}

/// #9260: a resolution outside the document range (1..=30000 ppi, as File › New and the
/// dialog's field) is refused and leaves the document as it was, instead of being clamped;
/// one inside it, also above 10000, is set as given.
#[test]
fn image_size_refuses_a_resolution_out_of_range() {
    for extra in [json!({"resample": "none"}), json!({"resample": "bicubic"}), json!({"resample": "bicubic", "keepPrintSize": true})] {
        for r in [json!(1e39), json!(-5), json!(0), json!(0.5), json!(30_001), json!("300")] {
            let mut s = session();
            let (size, dpi, past) = (doc(&s).size, doc(&s).resolution_dpi, s.active().unwrap().history.past_len());
            let mut p = extra.clone();
            p["resolution"] = r;
            assert!(s.execute("image.imageSize", p.clone()).is_err(), "{p}");
            assert_eq!((doc(&s).size, doc(&s).resolution_dpi, s.active().unwrap().history.past_len()), (size, dpi, past), "{p}: nothing changed");
        }
    }
    let mut s = session();
    s.execute("image.imageSize", json!({"resolution": 20_000, "resample": "none"})).unwrap();
    assert_eq!((doc(&s).size, doc(&s).resolution_dpi), (Size::new(40, 20), 20_000.0));
    s.execute("image.imageSize", json!({"resolution": null, "resample": "none"})).unwrap();
    assert_eq!(doc(&s).resolution_dpi, 20_000.0, "null leaves the resolution as it is");
    // An imported document's own resolution outside the range (a PNG pHYs of 1 px/m is
    // 0.0254 ppi) still resizes: the Image Size dialog sends it back unchanged on OK.
    for own in [0.0254_f32, 40_000.0] {
        let mut s = session();
        s.edit("ppi", |doc, _| {
            doc.resolution_dpi = own;
            Ok(())
        })
        .unwrap();
        s.execute("image.imageSize", json!({"width": 80, "height": 40, "resolution": f64::from(own), "resample": "bicubic"})).unwrap();
        assert_eq!((doc(&s).size, doc(&s).resolution_dpi), (Size::new(80, 40), own), "{own}");
        assert!(s.execute("image.imageSize", json!({"resolution": 0.03, "resample": "none"})).is_err(), "{own}: another value is still checked");
        // Only the exact value: one that merely rounds to it as f32 is refused.
        let near = if own < 1.0 { f64::from(own) * (1.0 + 1e-9) } else { f64::from(own) + 0.001 };
        assert_eq!(near as f32, own);
        assert!(s.execute("image.imageSize", json!({"resolution": near, "resample": "none"})).is_err(), "{own}: {near}");
        // keepPrintSize with the unchanged resolution keeps the pixels.
        s.execute("image.imageSize", json!({"resolution": f64::from(own), "resample": "bicubic", "keepPrintSize": true})).unwrap();
        assert_eq!((doc(&s).size, doc(&s).resolution_dpi), (Size::new(80, 40), own), "{own}: keepPrintSize");
    }
}

/// Type keeps its pixel size across a resolution change: resampled 2x at twice the ppi it is
/// twice as tall (not 4x), with Resample off it stays, and a later re-render doesn't jump.
#[test]
fn image_size_with_a_new_resolution_scales_type_with_the_pixels_only() {
    for (params, k) in [(json!({"width": 200, "height": 200, "resolution": 144}), 2), (json!({"resolution": 144, "resample": "none"}), 1)] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 100, "height": 100})).unwrap();
        s.execute("type.create", json!({"x": 10, "y": 50, "text": "Hi", "size": 12})).unwrap();
        let height = |s: &Session| doc(s).layers.last().unwrap().surface().unwrap().content_bounds().height();
        let h0 = height(&s);
        assert!(h0 > 4, "{h0}");
        s.execute("image.imageSize", params.clone()).unwrap();
        assert!(height(&s).abs_diff(h0 * k) <= 2, "{params}: {h0} -> {}", height(&s));
        let d = doc(&s);
        let LayerContent::Text(t) = &d.layers.last().unwrap().content else { panic!("type layer") };
        let mut t = t.clone();
        crate::type_cmds::refresh(d, &mut t);
        let after = t.cache.unwrap().content_bounds().height();
        assert!(after.abs_diff(h0 * k) <= 2, "{params}: re-rendered {h0} -> {after}");
    }
}

/// Generate warped type with a text-space warp box larger than PhotoCraft's layout box,
/// including a path-type record. The original drawing and descriptors are created in test code.
#[test]
fn image_size_preserves_imported_warped_text_pixels_and_editable_geometry() {
    use photocraft_doc::text::TextShape;
    use photocraft_geom::Affine;
    use photocraft_text::{psd, render, warp::Warp};

    for (style, on_path) in [("arc", false), ("twist", false), ("arcLower", true)] {
        let mut source = crate::session();
        source.execute("file.new", json!({"width": 240, "height": 180, "background": "white", "resolution": 72})).unwrap();
        source.execute("type.create", json!({"x": 45, "y": 90, "text": "Warped text", "size": 24})).unwrap();
        source.execute("type.warpText", json!({"style": style, "bend": 55, "horizontalDistortion": 10})).unwrap();
        if style == "arc" && !on_path {
            // Live type created here should still redraw at its new size.
            let mut native = crate::session();
            native.add_document(doc(&source).clone(), None);
            native.execute("image.imageSize", json!({"width": 120, "height": 90})).unwrap();
            let resized = doc(&native);
            let LayerContent::Text(t) = &resized.layers.last().unwrap().content else { panic!("native type") };
            let mut engine = photocraft_text::shared().lock().unwrap_or_else(|e| e.into_inner());
            let (_, redraw) = engine.render(t, resized.resolution_dpi, resized.pixel_format());
            assert_eq!(t.cache.as_ref(), Some(&redraw.surface));
            assert_eq!(t.cache_from_file, Some(false));
        }
        source
            .edit("Original warp fixture", |doc, active| {
                let (dpi, format) = (doc.resolution_dpi, doc.pixel_format());
                let LayerContent::Text(t) = &mut doc.layer_mut(active.unwrap()).unwrap().content else { panic!("text layer") };
                if on_path {
                    t.shape = TextShape::Path {
                        path: photocraft_doc::vector::Subpath::polyline(&[(0.0, 0.0), (170.0, 20.0)]),
                        start: 5.0,
                        end: None,
                        flip: false,
                        lower_half: false,
                    };
                }
                let mut engine = photocraft_text::shared().lock().unwrap_or_else(|e| e.into_inner());
                let layout = engine.layout(t, dpi);
                let [x0, y0, x1, y1] = layout.bounds().unwrap();
                let box_in_text_space = [x0 - 8.0, y0 - 6.0, x1 + 16.0, y1 + 9.0];
                let warp = Warp::new(t.warp.as_ref().unwrap(), box_in_text_space).unwrap();
                // Draw our own source pixels from an explicit warp box. The path case also
                // carries path metadata alongside the warp; both records must survive resizing.
                let drawn = render::rasterize_warped(&layout, &t.transform, format, t.antialias, Some(&warp));
                assert!(!drawn.surface.content_bounds().is_empty());
                t.cache = Some(drawn.surface);
                t.psd_raw = psd::build_tysh(t, dpi, Some(box_in_text_space)).map(std::sync::Arc::new);
                Ok(())
            })
            .unwrap();
        let bytes = photocraft_io::export(doc(&source), "warped.psd", &Default::default()).unwrap().bytes;
        let imported = photocraft_io::import("warped.psd", &bytes).unwrap().document;
        let LayerContent::Text(original) = &imported.layers.last().unwrap().content else { panic!("imported type") };
        assert_eq!(original.cache_from_file, Some(true));
        assert_eq!(matches!(original.shape, TextShape::Path { .. }), on_path, "{style}: the generated path type fixture");
        let original_tysh = psd::parse_tysh(original.psd_raw.as_deref().unwrap()).unwrap();
        assert!(original_tysh.warp.is_some());
        let original_cache = original.cache.as_ref().unwrap();
        let expected = resize_image_layer_in_canvas(original_cache, 0.5, 0.5, Resample::Bicubic, imported.bounds());
        for resolution in [72, 144] {
            let mut s = crate::session();
            s.add_document(imported.clone(), None);
            s.execute("image.imageSize", json!({"width": 120, "height": 90, "resolution": resolution, "resample": "bicubic"})).unwrap();
            let resized = doc(&s);
            let LayerContent::Text(t) = &resized.layers.last().unwrap().content else { panic!("editable type") };
            assert_eq!(t.warp, original.warp, "{style}, {resolution} dpi");
            assert_eq!(t.shape, original.shape, "the text-space shape stays in place");
            assert_eq!(t.transform, Affine::scale(0.5).mul(&original.transform));
            assert!(t.cache.as_ref() == Some(&expected), "{style}, {resolution} dpi: the existing warp's pixels follow the image");
            assert_eq!(t.cache_from_file, Some(true));
            let factor = original.size_pt * imported.resolution_dpi / resized.resolution_dpi;
            assert!((t.size_pt - factor).abs() < 1e-4, "type-space glyph sizes stay in pixels");
            let tysh = psd::parse_tysh(t.psd_raw.as_deref().unwrap()).unwrap();
            assert_eq!(tysh.transform, Affine::scale(0.5).mul(&original_tysh.transform));
            assert_eq!(tysh.warp, original_tysh.warp);
            assert_eq!(tysh.bounds, original_tysh.bounds, "the original text-space warp box is retained");
            let bytes = photocraft_io::export(resized, "resized.psd", &Default::default()).unwrap().bytes;
            let reopened = photocraft_io::import("resized.psd", &bytes).unwrap().document;
            let LayerContent::Text(saved) = &reopened.layers.last().unwrap().content else { panic!("saved editable type") };
            let saved_tysh = psd::parse_tysh(saved.psd_raw.as_deref().unwrap()).unwrap();
            assert_eq!(saved_tysh.transform, tysh.transform);
            assert_eq!(saved_tysh.warp, original_tysh.warp);
            assert_eq!(saved_tysh.bounds, original_tysh.bounds);
            assert_eq!(saved.warp, original.warp);
            assert_eq!(matches!(saved.shape, TextShape::Path { .. }), on_path);
            s.undo();
            assert_eq!(*doc(&s), imported);
        }
        if style == "arc" && !on_path {
            // Arbitrary canvas rotation uses the layer-transform path. Its text cache must
            // still move, even though its refresh is not the Image Size refresh.
            let mut rotated = crate::session();
            rotated.add_document(imported.clone(), None);
            rotated.execute("image.rotation.arbitrary", json!({"angle": 30})).unwrap();
            let LayerContent::Text(t) = &doc(&rotated).layers.last().unwrap().content else { panic!("rotated type") };
            assert_ne!(t.cache.as_ref().unwrap().content_bounds(), original_cache.content_bounds());
        }
    }
}

/// A `percent` of null is the same as leaving it out, as it is for the other optional sizes; a
/// supplied value that is not a finite positive number is still refused, and resizes nothing
/// (#11575 review).
#[test]
fn image_size_reads_a_null_percent_as_omitted() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 32, "height": 24, "resolution": 72})).unwrap();
    s.execute("image.imageSize", json!({"resolution": 144, "keepPrintSize": true, "percent": null})).unwrap();
    assert_eq!((doc(&s).size.width, doc(&s).size.height), (64, 48), "a null percent leaves the step as the step without it");
    for percent in [json!("50"), json!(0), json!(-50), json!(true), json!([50])] {
        let before = (doc(&s).size.width, doc(&s).size.height);
        let e = s.execute("image.imageSize", json!({"resolution": 144, "percent": percent.clone()})).unwrap_err();
        assert!(e.to_string().contains("percent"), "{percent}: {e}");
        assert_eq!((doc(&s).size.width, doc(&s).size.height), before, "{percent} must not resize");
    }
}

/// Type in a font that isn't installed keeps its own pixels (a PSD's rendering), resampled,
/// through Image Size instead of re-rendering in a substitute face (#8860). Export As
/// previews through Image Size, so its preview showed the wrong font. Type in an installed
/// font still re-renders.
#[test]
fn image_size_keeps_the_pixels_of_type_in_a_missing_font() {
    for depth in [8, 16, 32] {
        for (font, kept) in [("No Such Font 8860", true), ("", false)] {
            let mut s = crate::session();
            s.execute("file.new", json!({"width": 100, "height": 100, "depth": depth})).unwrap();
            let cache = s
                .edit("type", |doc, active| {
                    let mut t = photocraft_doc::TextLayer { text: "Hello!".into(), font_family: font.into(), size_pt: 26.0, ..Default::default() };
                    t.transform = photocraft_geom::Affine::translate(10.0, 60.0);
                    // Deliberately not what PhotoCraft would draw, so a re-render shows.
                    let fmt = doc.pixel_format();
                    let mut cache = Surface::new(fmt);
                    cache.fill_rect(Rect::new(10, 20, 90, 60), &photocraft_raster::from_rgba(&fmt, [0.4, 0.2, 0.6, 1.0]));
                    t.cache = Some(cache.clone());
                    t.cache_from_file = Some(true);
                    *active = Some(doc.insert_above(None, Layer::new("Hello!", LayerContent::Text(t))));
                    Ok(cache)
                })
                .unwrap();
            s.execute("image.imageSize", json!({"width": 50, "height": 50, "resample": "bilinear"})).unwrap();
            let LayerContent::Text(t) = &doc(&s).layers.last().unwrap().content else { panic!("type layer") };
            let resampled = resize_surface_in_canvas(&cache, 0.5, 0.5, Resample::Bilinear, Rect::from_xywh(0, 0, 100, 100));
            assert_eq!(t.cache.as_ref() == Some(&resampled), kept, "font {font:?}, depth {depth}");
        }
    }
}

#[test]
fn image_size_reports_the_size_it_applied() {
    // #1815: every path reports the document's size afterwards, at every depth.
    for depth in [8, 16, 32] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 64, "height": 48, "depth": depth})).unwrap();
        let size = |s: &Session| json!({"width": doc(s).size.width, "height": doc(s).size.height});
        for p in [
            json!({"width": 999, "height": 777, "resample": "none", "resolution": 150}),
            json!({"width": 32}),
            json!({"height": 96, "resample": "nearest"}),
            json!({"width": 96, "height": 72, "resample": "none"}),
            json!({}),
        ] {
            let r = s.execute("image.imageSize", p.clone()).unwrap();
            assert_eq!(r, size(&s), "{depth}-bit {p}");
        }
        // 64×48 → (none) → 32×24 → 128×96 (aspect kept) → (none) → unchanged.
        assert_eq!(doc(&s).size, Size::new(128, 96), "{depth}-bit");
    }
}

/// The largest canvas extends the Background without reading the whole new area: only where
/// the Background has tiles is it blended, the rest is filled (a 300000 px square read whole
/// was hundreds of gigabytes, and the allocation aborted the app).
#[test]
fn the_largest_canvas_extends_the_background_without_reading_it_whole() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 100, "height": 100, "resolution": 72})).unwrap();
    s.execute("image.canvasSize", json!({"width": 300000, "height": 300000, "anchor": "center", "extensionColor": "#00ff00"})).unwrap();
    let d = doc(&s);
    assert_eq!(d.size, Size::new(300000, 300000));
    let bg = d.layers[0].surface().unwrap();
    assert_eq!(bg.pixel(0, 0), vec![0.0, 1.0, 0.0, 1.0]);
    assert_eq!(bg.pixel(299_999, 299_999), vec![0.0, 1.0, 0.0, 1.0]);
    // The old canvas, and the part of its tiles outside it, as before.
    assert_eq!(bg.pixel(150_000, 150_000), vec![1.0, 1.0, 1.0, 1.0]);
    assert_eq!(bg.pixel(149_950 + 101, 150_000), vec![0.0, 1.0, 0.0, 1.0]);
}

/// A Background whose tiles still cover the largest canvas after it was made small again (its
/// pixels outside the canvas are kept, as after a crop that keeps them) is blended tile by tile
/// when the canvas grows back, not read as one box, and shows its own pixels there again. Reveal
/// All's crop keeps them: a Canvas Size shrink cuts the Background (#14538).
#[test]
fn a_background_shrunk_and_grown_back_to_the_largest_canvas_is_blended_tile_by_tile() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 300000, "height": 300000, "resolution": 72})).unwrap();
    crop_keeping_background(&mut s, &json!({"x": 0, "y": 0, "width": 10, "height": 10, "deleteCroppedPixels": false})).unwrap();
    s.execute("image.canvasSize", json!({"width": 300000, "height": 300000, "anchor": "topLeft", "extensionColor": "#00ff00"})).unwrap();
    let d = doc(&s);
    let bg = d.layers[0].surface().unwrap();
    // The hidden white shows again over the extension colour, at the edges and inside.
    for (x, y) in [(5, 5), (20, 5), (150_000, 150_000), (299_999, 299_999)] {
        assert_eq!(bg.pixel(x, y), vec![1.0, 1.0, 1.0, 1.0], "({x}, {y})");
    }
}

/// A Background whose empty tiles show an opaque default (white, as some imports make it) keeps
/// that white where it holds no tile when the canvas grows back, beside tiles it does hold.
#[test]
fn a_background_with_an_opaque_default_keeps_it_where_it_holds_no_tile() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 1024, "height": 1024, "resolution": 72})).unwrap();
    let st = s.active_mut().unwrap();
    let target = std::sync::Arc::make_mut(st.doc_mut());
    let mut bg = Surface::with_default(target.pixel_format(), &[1.0, 1.0, 1.0, 1.0]);
    let red = [1.0, 0.0, 0.0, 1.0];
    bg.write_region(Rect::new(0, 0, 1, 1), &red);
    bg.write_region(Rect::new(1000, 1000, 1001, 1001), &red);
    *crate::pixels_mut(&mut target.layers[0]).unwrap() = bg;
    // Reveal All's crop keeps the tiles past the canvas; a Canvas Size shrink cuts them (#14538).
    crop_keeping_background(&mut s, &json!({"x": 0, "y": 0, "width": 10, "height": 10, "deleteCroppedPixels": false})).unwrap();
    s.execute("image.canvasSize", json!({"width": 1024, "height": 1024, "anchor": "topLeft", "extensionColor": "#00ff00"})).unwrap();
    let d = doc(&s);
    let bg = d.layers[0].surface().unwrap();
    assert_eq!(bg.pixel(300, 300), vec![1.0, 1.0, 1.0, 1.0], "an empty tile still shows the default");
    assert_eq!(bg.pixel(1000, 1000), red.to_vec(), "a held tile shows its own pixels");
}

#[test]
fn canvas_size_anchors_and_extends_background() {
    let mut s = session();
    s.execute("image.canvasSize", json!({"width": 60, "height": 30, "anchor": "topLeft", "extensionColor": "#00ff00"})).unwrap();
    let d = doc(&s);
    assert_eq!(d.size, Size::new(60, 30));
    assert_eq!(d.layers[1].surface().unwrap().content_bounds(), Rect::new(10, 5, 20, 15));
    let bg = d.layers[0].surface().unwrap();
    assert_eq!(bg.pixel(50, 25), vec![0.0, 1.0, 0.0, 1.0]);
    assert_eq!(bg.pixel(5, 5), vec![1.0, 1.0, 1.0, 1.0]);
    let mut s = session();
    s.execute("image.canvasSize", json!({"width": 20, "height": 10, "relative": true, "anchor": "center"})).unwrap();
    assert_eq!(doc(&s).layers[1].surface().unwrap().content_bounds(), Rect::new(20, 10, 30, 20));
}

#[test]
fn canvas_size_anchor_offsets_and_rejects_unlisted() {
    // 64x48 -> 100x80: dx spans 36 and dy spans 32, so each anchor factor lands on a known
    // offset. All nine documented values must anchor exactly where they do today (#2946).
    let expected = [
        ("topLeft", [0, 0]),
        ("top", [18, 0]),
        ("topRight", [36, 0]),
        ("left", [0, 16]),
        ("center", [18, 16]),
        ("right", [36, 16]),
        ("bottomLeft", [0, 32]),
        ("bottom", [18, 32]),
        ("bottomRight", [36, 32]),
    ];
    for (anchor, off) in expected {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 64, "height": 48, "background": "white"})).unwrap();
        let r = s.execute("image.canvasSize", json!({"width": 100, "height": 80, "anchor": anchor})).unwrap();
        assert_eq!(r["offset"], json!(off), "anchor {anchor}");
    }
    // An omitted anchor still defaults to center.
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 64, "height": 48, "background": "white"})).unwrap();
    assert_eq!(s.execute("image.canvasSize", json!({"width": 100, "height": 80})).unwrap()["offset"], json!([18, 16]));
    // A misspelling or unknown value is a BadParams error naming `anchor`, never an anchor
    // between two of the nine (the old independent-axis matching produced top-centre etc.).
    for anchor in ["topleft", "TopLeft", "TOPLEFT", "bottomleft", "bottomright", "middle", "", "NOPE"] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 64, "height": 48, "background": "white"})).unwrap();
        let err = s.execute("image.canvasSize", json!({"width": 100, "height": 80, "anchor": anchor})).unwrap_err();
        assert!(matches!(err, EngineError::BadParams { .. }), "anchor {anchor:?} must be rejected, got {err:?}");
        assert!(err.to_string().contains("anchor"), "the error for {anchor:?} must name `anchor`: {err}");
    }
}

#[test]
fn crop_to_selection_and_trim() {
    let mut s = session();
    assert!(s.execute("image.crop", json!({})).is_err(), "no selection, no rect");
    s.execute("select.rect", json!({"x": 5, "y": 2, "width": 20, "height": 10})).unwrap();
    s.execute("image.crop", json!({})).unwrap();
    let d = doc(&s);
    assert_eq!(d.size, Size::new(20, 10));
    assert_eq!(d.selection.as_ref().unwrap().content_bounds(), d.bounds());
    assert_eq!(d.layers[1].surface().unwrap().content_bounds(), Rect::new(5, 3, 15, 10));
    // Trim transparent: hide the background, trim to the red square.
    let mut s = session();
    s.execute("layer.setProps", json!({"layer": doc(&s).layers[0].id.0, "visible": false})).unwrap();
    s.execute("image.trim", json!({"basedOn": "transparent"})).unwrap();
    // The red square (10×10) plus its drop shadow (distance 5, size 5).
    let size = doc(&s).size;
    assert!(size.width > 10 && size.width < 30 && size.height > 10 && size.height < 25, "{size:?}");
}

#[test]
fn crop_to_explicit_rect_can_extend_canvas() {
    let mut s = session();
    s.execute("image.crop", json!({"x": 10, "y": 5, "width": 10, "height": 10})).unwrap();
    assert_eq!(doc(&s).size, Size::new(10, 10));
    assert_eq!(doc(&s).layers[1].surface().unwrap().pixel(0, 0), vec![1.0, 0.0, 0.0, 1.0]);
    let mut s = session();
    s.execute("image.crop", json!({"x": -10, "y": 0, "width": 60, "height": 20})).unwrap();
    assert_eq!(doc(&s).size, Size::new(60, 20));
    assert_eq!(doc(&s).layers[1].surface().unwrap().pixel(20, 5), vec![1.0, 0.0, 0.0, 1.0]);
}

/// A rectangle that is passed but invalid is refused, not replaced by the selection (#9279).
#[test]
fn crop_refuses_a_bad_explicit_rect_instead_of_cropping_to_the_selection() {
    let bad = [
        json!({"x": 10, "y": 10, "width": 0, "height": 50}),
        json!({"x": 10, "y": 10, "width": 20, "height": 0}),
        json!({"x": 10, "y": 10, "width": -50, "height": 50}),
        json!({"x": 10, "y": 10, "width": "100", "height": 50}),
        json!({"x": 10, "y": 10, "width": true, "height": 50}),
        json!({"width": 20, "height": 10}),
        json!({"x": 1, "y": 1}),
        json!({"x": 1, "y": null, "width": 20, "height": 10}),
        json!({"height": 10}),
    ];
    for p in bad {
        for selection in [true, false] {
            let mut s = session();
            if selection {
                s.execute("select.rect", json!({"x": 5, "y": 2, "width": 20, "height": 10})).unwrap();
            }
            let (size, past) = (doc(&s).size, s.active().unwrap().history.past_len());
            let err = s.execute("image.crop", p.clone()).unwrap_err();
            assert!(matches!(err, EngineError::BadParams { .. }), "{p} (selection: {selection}): {err:?}");
            assert_eq!(doc(&s).size, size, "{p} (selection: {selection})");
            assert_eq!(doc(&s).selection.is_some(), selection, "{p}: the selection stays");
            assert_eq!(s.active().unwrap().history.past_len(), past, "{p} (selection: {selection})");
        }
    }
    // No rectangle at all (or every side null) still crops to the selection.
    for p in [json!({}), json!({"x": null, "y": null, "width": null, "height": null})] {
        let mut s = session();
        s.execute("select.rect", json!({"x": 5, "y": 2, "width": 20, "height": 10})).unwrap();
        s.execute("image.crop", p.clone()).unwrap();
        assert_eq!(doc(&s).size, Size::new(20, 10), "{p}");
    }
    // Whole-number floats, as the Crop tool sends them, are a valid rectangle.
    let mut s = session();
    s.execute("select.rect", json!({"x": 5, "y": 2, "width": 20, "height": 10})).unwrap();
    s.execute("image.crop", json!({"x": 1.0, "y": 1.0, "width": 30.0, "height": 15.0})).unwrap();
    assert_eq!(doc(&s).size, Size::new(30, 15));
    // Fractional pixels round, like the rectangle's `x`/`y` and every other pixel param
    // (`commands::int`); a side that rounds to 0 is refused.
    let mut s = session();
    s.execute("image.crop", json!({"x": 0.4, "y": 0.6, "width": 20.6, "height": 9.5})).unwrap();
    assert_eq!(doc(&s).size, Size::new(21, 10));
    let err = s.execute("image.crop", json!({"x": 0, "y": 0, "width": 0.4, "height": 5})).unwrap_err();
    assert!(matches!(err, EngineError::BadParams { .. }), "{err:?}");
    assert_eq!(doc(&s).size, Size::new(21, 10));
}

/// The explicit rectangle of #9279's edge cases, each with a selection elsewhere that a fallback
/// would crop to: `0` is a given origin, numeric strings are not numbers (refused, as `x`/`y`
/// already were), and a rectangle partly past the canvas is used as passed, never clamped.
#[test]
fn crop_rect_edge_cases_never_fall_back_to_the_selection() {
    let with_selection = || {
        let mut s = session();
        s.execute("select.rect", json!({"x": 5, "y": 2, "width": 20, "height": 10})).unwrap();
        s
    };
    // `x`/`y` of 0 count as given: the red square (10, 5)..(20, 15) stays where it was, where a
    // crop to the selection would have moved it to (5, 3).
    let mut s = with_selection();
    s.execute("image.crop", json!({"x": 0, "y": 0, "width": 15, "height": 10})).unwrap();
    assert_eq!(doc(&s).size, Size::new(15, 10));
    assert_eq!(doc(&s).layers[1].surface().unwrap().content_bounds(), Rect::new(10, 5, 15, 10));
    // Numeric strings are refused on every side, with or without a selection.
    for p in [
        json!({"x": "0", "y": "0", "width": "15", "height": "10"}),
        json!({"x": "0", "y": 0, "width": 15, "height": 10}),
        json!({"x": 0, "y": 0, "width": 15, "height": "10"}),
    ] {
        for mut s in [with_selection(), session()] {
            let err = s.execute("image.crop", p.clone()).unwrap_err();
            assert!(matches!(err, EngineError::BadParams { .. }), "{p}: {err:?}");
            assert_eq!(doc(&s).size, Size::new(40, 20), "{p}");
        }
    }
    // Partly outside the canvas: the canvas grows to the rectangle, not to its overlap with the
    // canvas or the selection.
    let mut s = with_selection();
    s.execute("image.crop", json!({"x": -10, "y": -5, "width": 30, "height": 40})).unwrap();
    assert_eq!(doc(&s).size, Size::new(30, 40));
    assert_eq!(doc(&s).layers[1].surface().unwrap().pixel(20, 10), vec![1.0, 0.0, 0.0, 1.0]);
    // Reveal All passes all four sides through the same check (here x = y = 0: the hidden pixels
    // are past the right and bottom edges), so a selection doesn't change what it reveals.
    let mut s = with_selection();
    s.execute("image.canvasSize", json!({"width": 12, "height": 8, "anchor": "topLeft"})).unwrap();
    s.execute("select.rect", json!({"x": 2, "y": 2, "width": 4, "height": 4})).unwrap();
    assert_eq!(s.execute("image.revealAll", json!({})).unwrap()["changed"], true);
    let size = doc(&s).size;
    assert!(size.width >= 20 && size.height >= 15, "{size:?}: the red square is revealed");
    assert_eq!(doc(&s).layers[1].surface().unwrap().pixel(19, 14), vec![1.0, 0.0, 0.0, 1.0]);
}

/// Delete Cropped Pixels deletes pixel-layer data only: type and smart objects keep what lies
/// outside the frame, so moving them later doesn't show them cut at the old edge.
#[test]
fn delete_cropped_pixels_keeps_type_and_smart_objects_whole() {
    let mut s = session();
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    s.execute("type.create", json!({"x": 10, "y": 15, "text": "Hi", "size": 12})).unwrap();
    let bounds = |s: &Session| -> Vec<Rect> { doc(s).layers[1..].iter().map(|l| l.surface().unwrap().content_bounds()).collect() };
    let before = bounds(&s);
    assert!(before.iter().all(|b| b.x0 < 15 && b.x1 > 15), "both cross the crop edge: {before:?}");
    s.execute("image.crop", json!({"x": 15, "y": 0, "width": 25, "height": 20})).unwrap();
    assert!(matches!(doc(&s).layers[1].content, LayerContent::Smart(_)) && matches!(doc(&s).layers[2].content, LayerContent::Text(_)));
    assert_eq!(bounds(&s), before.iter().map(|b| b.translate(-15, 0)).collect::<Vec<_>>());
}

/// A turned crop deleting pixels keeps type and smart objects whole too, also a smart object
/// whose source is unavailable (the rotation can't re-render it, so it keeps its cache): each
/// ends up exactly as the same turned crop with Delete Cropped Pixels off leaves it.
#[test]
fn turned_crop_deleting_pixels_keeps_type_and_smart_objects_whole() {
    let [deleted, kept] = [true, false].map(|delete| {
        let mut s = session();
        s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
        s.edit("unlink", |doc, active| {
            if let LayerContent::Smart(sm) = &mut doc.layer_mut(active.unwrap()).unwrap().content {
                sm.source = photocraft_doc::SmartSource::Linked { path: "missing-photocraft-test-source.psd".into() };
            }
            Ok(())
        })
        .unwrap();
        s.execute("type.create", json!({"x": 10, "y": 15, "text": "Hi", "size": 12})).unwrap();
        s.execute("image.crop", json!({"x": 20, "y": 0, "width": 20, "height": 20, "angle": 2.0, "deleteCroppedPixels": delete})).unwrap();
        s
    });
    let (a, b) = (doc(&deleted), doc(&kept));
    assert!(matches!(a.layers[1].content, LayerContent::Smart(_)) && matches!(a.layers[2].content, LayerContent::Text(_)));
    for i in [1, 2] {
        let (sa, sb) = (a.layers[i].surface().unwrap(), b.layers[i].surface().unwrap());
        let r = sb.content_bounds();
        assert!(r.x0 < 0, "layer {i} reaches past the crop's left edge: {r:?}");
        assert_eq!(sa.content_bounds(), r, "layer {i}");
        assert_eq!(sa.read_region(r), sb.read_region(r), "layer {i}");
    }
}

/// The Background keeps the pixels a crop with Delete Cropped Pixels off hid: extending the
/// canvas over them again (Reveal All, Canvas Size) shows them rather than painting them over
/// with the background colour (#7086).
#[test]
fn extending_the_canvas_keeps_the_backgrounds_hidden_pixels() {
    for depth in [8, 16, 32] {
        let hidden = |s: &mut Session| {
            s.execute("file.new", json!({"width": 100, "height": 100, "depth": depth, "background": "white"})).unwrap();
            s.edit("paint", |doc, _| {
                let bg = doc.background_mut().unwrap();
                bg.surface_mut().unwrap().fill_rect(Rect::new(0, 0, 50, 100), &[1.0, 0.0, 0.0, 1.0]);
                Ok(())
            })
            .unwrap();
            s.execute("image.crop", json!({"x": 50, "y": 0, "width": 50, "height": 100, "deleteCroppedPixels": false})).unwrap();
            // That crop makes the Background "Layer 0" now (#10867); a Background with pixels past
            // the canvas is still in documents saved before, so lock it back into one.
            s.edit("relock", |doc, _| {
                let l = doc.layers.first_mut().unwrap();
                l.name = "Background".into();
                l.locks.transparency = true;
                l.locks.position = true;
                Ok(())
            })
            .unwrap();
            assert!(doc(s).background().is_some());
            s.tools.background = [0.0, 0.0, 0.0, 1.0];
        };
        let mut s = crate::session();
        hidden(&mut s);
        s.execute("image.revealAll", json!({})).unwrap();
        let surf = doc(&s).background().unwrap().surface().unwrap();
        assert_eq!(doc(&s).size, Size::new(100, 100), "{depth}-bit");
        assert_eq!(surf.rgba(10, 50), [1.0, 0.0, 0.0, 1.0], "{depth}-bit: Reveal All shows the hidden red half");
        assert_eq!(surf.rgba(80, 50), [1.0, 1.0, 1.0, 1.0], "{depth}-bit");

        // Canvas Size wider than the hidden pixels: they show, the rest takes the colour.
        let mut s = crate::session();
        hidden(&mut s);
        s.execute("image.canvasSize", json!({"width": 120, "height": 100, "anchor": "right"})).unwrap();
        let surf = doc(&s).background().unwrap().surface().unwrap();
        assert_eq!(surf.rgba(5, 50), [0.0, 0.0, 0.0, 1.0], "{depth}-bit: past the hidden pixels the background colour");
        assert_eq!(surf.rgba(30, 50), [1.0, 0.0, 0.0, 1.0], "{depth}-bit: Canvas Size shows the hidden red half");
        assert_eq!(surf.rgba(100, 50), [1.0, 1.0, 1.0, 1.0], "{depth}-bit");
    }
}

/// A Background without an alpha channel (a Grayscale PSD import) has no hidden pixels to tell
/// from empty ones: the added area takes the colour, the kept area stays (#7086).
#[test]
fn an_alpha_less_background_extension_takes_the_colour() {
    let mut surf = Surface::new(photocraft_color::PixelFormat::GRAY8);
    surf.fill_rect(Rect::new(-50, 0, 100, 100), &[0.6]);
    let kept = surf.pixel(50, 50);
    fill_background_extension(&mut surf, Rect::new(-60, 0, 100, 100), Rect::new(0, 0, 100, 100), &[0.0]);
    assert_eq!(surf.pixel(-55, 50), vec![0.0], "past the old pixels the colour");
    assert_eq!(surf.pixel(-30, 50), vec![0.0], "no alpha: the added area takes the colour");
    assert_eq!(surf.pixel(50, 50), kept, "the kept area is unchanged");
}

/// A turned crop that deletes the cropped pixels turns only what lands in the frame; inside the
/// new canvas every layer, mask and channel is exactly what turning everything gives (the
/// frame spans several tiles, at several depths and angles).
#[test]
fn turned_crop_deleting_pixels_matches_turning_the_whole_canvas() {
    use photocraft_color::PixelFormat;
    for depth in [8, 16, 32] {
        for angle in [3.0, -7.5, 33.0, 181.0] {
            let (w, h) = if depth == 8 && angle == 33.0 { (700, 500) } else { (140, 100) };
            let scale = w / 140;
            let pixels = || (0..h).flat_map(|y| (0..w).map(move |x| (x, y)));
            let mut sessions = [true, false].map(|delete| {
                let mut s = crate::session();
                s.execute("file.new", json!({"width": w, "height": h, "depth": depth, "background": "white"})).unwrap();
                s.execute("layer.new.layer", json!({})).unwrap();
                s.edit("paint", |doc, active| {
                    let wave = |x: i32, y: i32, k: i32| ((x * 7 + y * 13 + k * 31) % 97) as f32 / 96.0;
                    let all = Rect::new(0, 0, w, h);
                    let rgba: Vec<f32> = pixels().flat_map(|(x, y)| [wave(x, y, 0), wave(x, y, 1), wave(x, y, 2), wave(y, x, 3)]).collect();
                    let gray: Vec<f32> = pixels().map(|(x, y)| wave(y, x, 4)).collect();
                    let l = doc.layer_mut(active.unwrap()).unwrap();
                    l.surface_mut().unwrap().write_region(all, &rgba);
                    let mut mask = photocraft_doc::LayerMask::reveal_all();
                    mask.surface.write_region(all, &gray);
                    l.mask = Some(mask);
                    let bg = doc.background_mut().unwrap().surface_mut().unwrap();
                    bg.write_region(all, &pixels().flat_map(|(x, y)| [wave(x, y, 5), wave(x, y, 6), wave(x, y, 7), 1.0]).collect::<Vec<_>>());
                    let fmt = PixelFormat::new(ColorMode::Grayscale, doc.pixel_format().sample, false);
                    let mut ch = Surface::new(fmt);
                    ch.write_region(all, &gray);
                    doc.channels.push(photocraft_doc::AlphaChannel::new("Alpha 1", ch));
                    Ok(())
                })
                .unwrap();
                let p = json!({"x": 30 * scale, "y": 24 * scale, "width": 66 * scale, "height": 58 * scale, "angle": angle, "deleteCroppedPixels": delete});
                s.execute("image.crop", p).unwrap();
                s
            });
            let [deleted, kept] = &mut sessions;
            let (a, b) = (doc(deleted), doc(kept));
            assert_eq!(a.size, b.size, "{depth} {angle}");
            let canvas = a.bounds();
            for (la, lb) in a.layers.iter().zip(&b.layers) {
                let (sa, sb) = (la.surface().unwrap(), lb.surface().unwrap());
                assert!(sa.to_interleaved(canvas) == sb.to_interleaved(canvas), "{depth} {angle}: layer {}", la.name);
                if let (Some(ma), Some(mb)) = (&la.mask, &lb.mask) {
                    assert!(ma.surface.to_interleaved(canvas) == mb.surface.to_interleaved(canvas), "{depth} {angle}: mask of {}", la.name);
                }
            }
            assert!(a.channels[0].surface.to_interleaved(canvas) == b.channels[0].surface.to_interleaved(canvas), "{depth} {angle}: alpha channel");
            // Deleting keeps nothing past the canvas.
            let layer = a.layers[1].surface().unwrap();
            assert!(canvas.contains_rect(&layer.content_bounds()), "{depth} {angle}: {:?}", layer.content_bounds());
        }
    }
}

#[test]
fn crop_refuses_a_canvas_side_past_the_new_document_limit() {
    // #960: an unbounded explicit crop left a canvas that a later Trim or Duplicate Merged
    // could only abort on allocating.
    for (w, h) in [(100_000_000, 100_000_000), (300_001, 10), (10, 300_001)] {
        let mut s = session();
        let (size, past) = (doc(&s).size, s.active().unwrap().history.past_len());
        let err = s.execute("image.crop", json!({"x": 0, "y": 0, "width": w, "height": h})).unwrap_err();
        assert!(err.to_string().contains("300000 px limit"), "{w} x {h}: {err}");
        assert_eq!((doc(&s).size, s.active().unwrap().history.past_len()), (size, past), "{w} x {h}: nothing changed");
    }
    // At the limit it still extends the canvas (the tiles stay lazy).
    let mut s = session();
    s.execute("image.crop", json!({"x": 0, "y": 0, "width": 300_000, "height": 2})).unwrap();
    assert_eq!(doc(&s).size, Size::new(300_000, 2));
}

/// #2443: the Crop tool's W x H x Resolution crops, resamples the cropped area to exactly the
/// target size and sets the resolution, in one undo step, at 8 and 16 bits.
#[test]
fn crop_to_a_target_size_and_resolution_is_one_step() {
    for depth in [8, 16] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 400, "height": 300, "resolution": 72, "depth": depth})).unwrap();
        s.execute("layer.new.layer", json!({})).unwrap();
        s.edit("paint", |doc, active| {
            doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(100, 100, 200, 225), &[1.0, 0.0, 0.0, 1.0]);
            Ok(())
        })
        .unwrap();
        let past = s.active().unwrap().history.past_len();
        // 4 x 5 in at 300 ppi from a 100 x 125 px frame.
        let r = s
            .execute("image.crop", json!({"x": 100, "y": 100, "width": 100, "height": 125, "targetWidth": 1200, "targetHeight": 1500, "resolution": 300}))
            .unwrap();
        assert_eq!((r["documentWidth"].as_u64(), r["documentHeight"].as_u64()), (Some(1200), Some(1500)), "{depth}: {r}");
        assert_eq!(r["resolution"].as_f64(), Some(300.0), "{depth}");
        let d = doc(&s);
        assert_eq!(d.size, Size::new(1200, 1500), "{depth}");
        assert_eq!(d.resolution_dpi, 300.0, "{depth}");
        assert_eq!(d.layers[0].surface().unwrap().format().sample, if depth == 8 { SampleType::U8 } else { SampleType::U16 });
        // The red frame filled the crop; it fills the result.
        let red = d.layers[1].surface().unwrap();
        for (x, y) in [(0, 0), (600, 750), (1199, 1499)] {
            assert_eq!(red.pixel(x, y), vec![1.0, 0.0, 0.0, 1.0], "{depth}: ({x}, {y})");
        }
        assert_eq!(s.active().unwrap().history.past_len(), past + 1, "{depth}: one history step");
        s.execute("edit.undo", json!({})).unwrap();
        assert_eq!((doc(&s).size, doc(&s).resolution_dpi), (Size::new(400, 300), 72.0), "{depth}: undo restores the original");
    }
}

#[test]
fn crop_target_resamples_after_a_turned_crop_and_resolution_alone_keeps_the_pixels() {
    let mut s = session();
    let past = s.active().unwrap().history.past_len();
    s.execute("image.crop", json!({"x": 10, "y": 0, "width": 10, "height": 20, "angle": 90, "targetWidth": 30, "targetHeight": 60, "resample": "nearest"}))
        .unwrap();
    assert_eq!(doc(&s).size, Size::new(30, 60));
    assert_eq!(s.active().unwrap().history.past_len(), past + 1, "rotate, crop and resample: one step");
    let mut s = session();
    s.execute("image.crop", json!({"x": 2, "y": 3, "width": 30, "height": 10, "resolution": 150})).unwrap();
    assert_eq!((doc(&s).size, doc(&s).resolution_dpi), (Size::new(30, 10), 150.0));
}

#[test]
fn crop_target_accepts_whole_number_floats() {
    // `json.dumps(100.0)` and many other JSON writers send whole numbers as floats.
    let mut s = session();
    s.execute("image.crop", json!({"x": 0, "y": 0, "width": 20, "height": 10, "targetWidth": 40.0, "targetHeight": 20.0})).unwrap();
    assert_eq!(doc(&s).size, Size::new(40, 20));
}

/// #9212: a non-deleting crop keeps the pixels outside the frame, and W x H resamples them
/// too. A 20 px frame of a 2000 px Background resampled to 2000 px scales its hidden pixels
/// x100, to 200000 px a side (160 GB at 8 bits, past the 8 GiB budget): refused before
/// allocating, like a target size past the budget.
#[test]
fn crop_target_budgets_the_hidden_pixels_it_resamples() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 2000, "height": 2000})).unwrap();
    s.execute("paint.setSymmetry", json!({"mode": "vertical", "center": [500, 700]})).unwrap();
    let symmetry = s.active().unwrap().symmetry.clone();
    let past = s.active().unwrap().history.past_len();
    let mut p = json!({"x": 0, "y": 0, "width": 20, "height": 20, "deleteCroppedPixels": false, "targetWidth": 2000, "targetHeight": 2000});
    for angle in [None, Some(90)] {
        let mut p = p.clone();
        if let Some(a) = angle {
            p["angle"] = json!(a);
        }
        let err = s.execute("image.crop", p).unwrap_err().to_string();
        // Since the crop turns the Background into Layer 0 (#10867), the turned layer is
        // resampled too; a quarter turn keeps its 2000 px a side (#17885), x100 to 200000.
        let want = "200000 x 200000 px is 40000 megapixels";
        assert!(err.contains(want) && err.contains("Delete Cropped Pixels"), "{angle:?}: {err}");
        assert_eq!(doc(&s).size, Size::new(2000, 2000), "{angle:?}: the document is unchanged");
        assert_eq!(s.active().unwrap().history.past_len(), past, "{angle:?}: no history step");
        // The turned crop rotates first: the painting symmetry turns back with the document.
        assert_eq!(s.active().unwrap().symmetry, symmetry, "{angle:?}: the painting symmetry stays");
    }
    // Deleting the cropped pixels leaves only the frame to resample.
    p["deleteCroppedPixels"] = json!(true);
    s.execute("image.crop", p).unwrap();
    assert_eq!(doc(&s).size, Size::new(2000, 2000));
    assert_eq!(s.active().unwrap().history.past_len(), past + 1);
}

/// #9212: Image Size resamples the pixels outside the canvas as well. After a non-deleting
/// crop to 10 px, 20000 px (400 MP, within the budget) scales the hidden 100 px Background x2000.
#[test]
fn image_size_budgets_the_hidden_pixels_it_resamples() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 100, "height": 100})).unwrap();
    s.execute("image.crop", json!({"x": 0, "y": 0, "width": 10, "height": 10, "deleteCroppedPixels": false})).unwrap();
    let past = s.active().unwrap().history.past_len();
    let err = s.execute("image.imageSize", json!({"width": 20000, "height": 20000})).unwrap_err().to_string();
    assert!(err.contains("200000 x 200000 px is 40000 megapixels"), "{err}");
    // The hidden pixels are a pixel layer's: Delete Cropped Pixels would clear them.
    assert!(err.contains("or delete them first (Crop with Delete Cropped Pixels)"), "{err}");
    assert_eq!((doc(&s).size, s.active().unwrap().history.past_len()), (Size::new(10, 10), past));
    // Without resampling only the resolution changes.
    s.execute("image.imageSize", json!({"resolution": 300, "resample": "none"})).unwrap();
    assert_eq!((doc(&s).size, doc(&s).resolution_dpi), (Size::new(10, 10), 300.0));
}

/// Delete Cropped Pixels clips pixel layers only: an alpha channel keeps its pixels outside the
/// crop, so the refusal doesn't send the user to an option that can't clear it.
#[test]
fn hidden_resample_budget_names_what_delete_cropped_pixels_keeps() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 100, "height": 100})).unwrap();
    s.edit("channel", |doc, _| {
        let fmt = photocraft_color::PixelFormat::new(ColorMode::Grayscale, doc.pixel_format().sample, false);
        let mut ch = Surface::new(fmt);
        ch.write_region(Rect::new(0, 0, 100, 100), &[1.0; 100 * 100]);
        doc.channels.push(photocraft_doc::AlphaChannel::new("Alpha 1", ch));
        Ok(())
    })
    .unwrap();
    s.execute("image.crop", json!({"x": 0, "y": 0, "width": 10, "height": 10, "deleteCroppedPixels": true})).unwrap();
    let err = s.execute("image.imageSize", json!({"width": 20000, "height": 20000})).unwrap_err().to_string();
    assert!(err.contains("200000 x 200000 px is 40000 megapixels"), "{err}");
    assert!(err.contains("channels") && !err.contains("delete them first"), "{err}");
    assert_eq!(doc(&s).size, Size::new(10, 10));
}

/// #17243: a generative layer's hidden variation is one of the pixels Delete Cropped Pixels
/// clips, so the refusal offers it, although the variations are still shared with the history
/// (the check detaches them before it tells them apart).
#[test]
fn hidden_resample_budget_offers_delete_cropped_pixels_for_a_generative_variation() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 100, "height": 100})).unwrap();
    s.execute("image.crop", json!({"x": 0, "y": 0, "width": 10, "height": 10, "deleteCroppedPixels": true})).unwrap();
    s.edit("Generative Fill", |doc, _| {
        let fmt = doc.pixel_format();
        let mut shown = Surface::new(fmt);
        shown.fill_rect(Rect::new(0, 0, 10, 10), &[1.0; 4]);
        let mut hidden = Surface::new(fmt);
        hidden.fill_rect(Rect::new(0, 0, 100, 100), &[1.0; 4]);
        let mut l = Layer::raster("a cloud", fmt);
        *l.surface_mut().ok_or(EngineError::Other("no pixels".into()))? = shown.clone();
        l.generative = Some(std::sync::Arc::new(photocraft_doc::Generative::new("a cloud", vec![shown, hidden])));
        doc.layers.push(l);
        Ok(())
    })
    .unwrap();
    let err = s.execute("image.imageSize", json!({"width": 20000, "height": 20000})).unwrap_err().to_string();
    assert!(err.contains("200000 x 200000 px is 40000 megapixels"), "{err}");
    assert!(err.contains("or delete them first (Crop with Delete Cropped Pixels)"), "{err}");
}

#[test]
fn crop_target_rejects_bad_params_without_changing_the_document() {
    let rect = json!({"x": 0, "y": 0, "width": 10, "height": 10});
    let bad_params = [
        json!({"targetWidth": 100}),
        json!({"targetHeight": 100}),
        json!({"targetWidth": 0, "targetHeight": 10}),
        json!({"targetWidth": -5, "targetHeight": 10}),
        json!({"targetWidth": 10.5, "targetHeight": 10}),
        json!({"targetWidth": -1.0, "targetHeight": 10}),
        json!({"targetWidth": 0.0, "targetHeight": 10}),
        json!({"targetWidth": 1e39, "targetHeight": 10}),
        json!({"targetWidth": 300_001.0, "targetHeight": 10}),
        json!({"targetWidth": "10", "targetHeight": 10}),
        json!({"targetWidth": 300_001, "targetHeight": 10}),
        json!({"targetWidth": 4_294_967_306_u64, "targetHeight": 10}),
        json!({"targetWidth": 300_000, "targetHeight": 300_000}),
        json!({"targetWidth": 10, "targetHeight": 10, "resample": "none"}),
        json!({"targetWidth": 10, "targetHeight": 10, "resample": 3}),
        json!({"resolution": 0}),
        json!({"resolution": -72}),
        json!({"resolution": 1e9}),
        json!({"resolution": "300"}),
    ];
    for extra in bad_params {
        let mut s = session();
        let (size, dpi, past) = (doc(&s).size, doc(&s).resolution_dpi, s.active().unwrap().history.past_len());
        let mut p = rect.clone();
        if let (Some(o), Some(e)) = (p.as_object_mut(), extra.as_object()) {
            o.extend(e.clone());
        }
        assert!(s.execute("image.crop", p.clone()).is_err(), "{p}");
        assert_eq!((doc(&s).size, doc(&s).resolution_dpi, s.active().unwrap().history.past_len()), (size, dpi, past), "{p}: nothing changed");
    }
}

#[test]
fn trim_based_on_top_left_colour() {
    let mut s = session();
    s.edit("no fx", |doc, _| {
        doc.layers[1].effects.items.clear();
        Ok(())
    })
    .unwrap();
    s.execute("image.trim", json!({"basedOn": "topLeft"})).unwrap();
    assert_eq!(doc(&s).size, Size::new(10, 10));
}

#[test]
fn trim_transparent_drops_alpha_that_rounds_to_zero_at_the_depth() {
    // A faint pixel at (0, 0) on a 40 % layer: alpha 1 step × 0.4 rounds to 0 at 8 and 16 bits
    // (the stored image is transparent there), so Trim keeps only the opaque square. A 1/255
    // pixel is 0.4 × 257 ≈ 103 steps at 16 bits and any alpha is content at 32 bits: kept.
    for (depth, faint, keeps) in [(8, 1.0 / 255.0, false), (16, 1.0 / 65535.0, false), (16, 1.0 / 255.0, true), (32, 1.0 / 65535.0, true)] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 100, "height": 100, "depth": depth, "background": "transparent"})).unwrap();
        s.edit("paint", |doc, _| {
            let surf = doc.layers[0].surface_mut().unwrap();
            surf.fill_rect(Rect::new(40, 40, 50, 50), &[1.0, 0.0, 0.0, 1.0]);
            surf.fill_rect(Rect::new(0, 0, 1, 1), &[1.0, 0.0, 0.0, faint]);
            Ok(())
        })
        .unwrap();
        s.execute("layer.setProps", json!({"layer": doc(&s).layers[0].id.0, "opacity": 0.4})).unwrap();
        let r = s.execute("image.trim", json!({"basedOn": "transparent"})).unwrap();
        let want = if keeps { json!({"x": 0, "y": 0, "width": 50, "height": 50}) } else { json!({"x": 40, "y": 40, "width": 10, "height": 10}) };
        assert_eq!(r, want, "{depth}-bit, faint alpha {faint}");
    }
}

#[test]
fn thirty_two_bit_holds_linear_light() {
    // Photoshop 27.11: an 8-bit sRGB grey 128 becomes 0.2159 in 32 bits (and 32 → 0.0144),
    // and comes back unchanged; alpha keeps its value.
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 4, "height": 1, "background": "white"})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("paint", |doc, active| {
        let l = doc.layer_mut(active.unwrap()).unwrap();
        l.surface_mut().unwrap().fill_rect(Rect::new(0, 0, 2, 1), &[128.0 / 255.0, 32.0 / 255.0, 1.0, 0.5]);
        Ok(())
    })
    .unwrap();
    s.execute("image.mode.bits32", json!({})).unwrap();
    let px = doc(&s).layers[1].surface().unwrap().pixel(0, 0);
    for (got, want) in px.iter().zip([0.2159, 0.0144, 1.0, 128.0 / 255.0]) {
        assert!((got - want).abs() < 2e-4, "{px:?}");
    }
    s.execute("image.mode.bits8", json!({})).unwrap();
    let px = doc(&s).layers[1].surface().unwrap().pixel(0, 0);
    for (got, want) in px.iter().zip([128.0 / 255.0, 32.0 / 255.0, 1.0, 128.0 / 255.0]) {
        assert!((got - want).abs() < 0.6 / 255.0, "{px:?}");
    }
}

#[test]
fn image_size_clears_ruler_line_for_resampled_and_resolution_only_changes() {
    for (params, redraw_end, want_len) in [
        (json!({"width": 320, "height": 240, "resolution": 72, "resample": "nearest"}), [116, 64], 25.0),
        (json!({"resolution": 144, "resample": "none"}), [66, 64], 12.5),
    ] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 160, "height": 120, "background": "white"})).unwrap();
        s.execute("image.analysis.setMeasurementScale", json!({"preset": "custom", "pixelLength": 20, "logicalLength": 5, "units": "mm"})).unwrap();
        s.execute("image.analysis.rulerTool", json!({"start": [16, 64], "end": [66, 64]})).unwrap();
        s.execute("image.analysis.recordMeasurements", json!({"source": "ruler"})).unwrap();

        s.execute("image.imageSize", params).unwrap();
        let info = s.execute("image.analysis.info", json!({})).unwrap();
        assert!(info["ruler"].is_null(), "Image Size must clear the active ruler line: {info}");
        assert_eq!(info["scale"]["units"].as_str(), Some("mm"), "calibration must be retained");
        assert!(s.execute("image.analysis.recordMeasurements", json!({"source": "ruler"})).is_err());
        let rows = s.execute("measurementLog.list", json!({})).unwrap();
        assert_eq!(rows["rows"].as_array().map(Vec::len), Some(1), "prior row stays, no new row added");

        // Drawing a fresh ruler works with the retained scale.
        s.execute("image.analysis.rulerTool", json!({"start": [16, 64], "end": redraw_end})).unwrap();
        s.execute("image.analysis.recordMeasurements", json!({"source": "ruler"})).unwrap();
        let rows = s.execute("measurementLog.list", json!({})).unwrap();
        assert_eq!(rows["rows"].as_array().map(Vec::len), Some(2));
        let len = rows["rows"][1]["values"]["length"].as_f64().unwrap();
        assert!((len - want_len).abs() < 1e-6, "redrawn ruler length {len} vs {want_len}");
    }
}

#[test]
fn thirty_two_bit_export_keeps_colour_in_exr_and_png() {
    // #16562: converting an 8-bit sRGB document (133/200/40) to 32-bit must tag it linear sRGB
    // so EXR doesn't linearise a second time (0.23455 -> 0.04491), PNG embeds linear sRGB
    // instead of sRGB over linear samples, and non-ICC / web exports encode back to sRGB.
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 4, "height": 4, "background": "white"})).unwrap();
    s.edit("paint", |doc, _| {
        doc.layers[0].surface_mut().unwrap().fill_rect(Rect::new(0, 0, 4, 4), &[133.0 / 255.0, 200.0 / 255.0, 40.0 / 255.0, 1.0]);
        Ok(())
    })
    .unwrap();
    s.execute("image.mode.bits32", json!({})).unwrap();
    let d = doc(&s);
    let icc = d.icc_profile.as_deref().expect("32-bit RGB document should carry a linear ICC profile");
    assert!(craft_cms::Profile::parse(icc).unwrap().same_colors(craft_cms::Builtin::LinearSrgb.profile()), "32-bit conversion should tag linear sRGB");

    // EXR export must hold the linear values once, not linearised twice.
    let exr = photocraft_io::export(d, "out.exr", &photocraft_io::ExportOptions::default()).unwrap();
    let exr_doc = photocraft_io::import("out.exr", &exr.bytes).unwrap().document;
    let exr_px = exr_doc.layers[0].surface().unwrap().pixel(0, 0);
    for (got, want) in exr_px.iter().zip([0.23455f32, 0.57758, 0.02122]) {
        assert!((got - want).abs() < 1e-3, "EXR pixel {exr_px:?} vs {want}");
    }

    // PNG export embeds the linear sRGB profile alongside its 16-bit linear samples, not sRGB.
    let png = photocraft_io::export(d, "out.png", &photocraft_io::ExportOptions::default()).unwrap();
    let png_doc = photocraft_io::import("out.png", &png.bytes).unwrap().document;
    let png_icc = png_doc.icc_profile.as_deref().expect("PNG export should embed linear sRGB");
    assert!(
        craft_cms::Profile::parse(png_icc).unwrap().same_colors(craft_cms::Builtin::LinearSrgb.profile()),
        "PNG export of a 32-bit document must embed linear sRGB, not sRGB"
    );
    let png_px = png_doc.layers[0].surface().unwrap().pixel(0, 0);
    for (got, want) in png_px.iter().zip([0.23455f32, 0.57758, 0.02122]) {
        assert!((got - want).abs() < 1e-3, "PNG pixel {png_px:?} vs {want}");
    }

    // Untagged / non-ICC export (BMP) converts from linear sRGB back to 8-bit sRGB 133/200/40.
    let bmp = photocraft_io::export(d, "out.bmp", &photocraft_io::ExportOptions::default()).unwrap();
    let bmp_doc = photocraft_io::import("out.bmp", &bmp.bytes).unwrap().document;
    let bmp_px = bmp_doc.layers[0].surface().unwrap().pixel(0, 0);
    for (got, want) in bmp_px.iter().zip([133.0 / 255.0, 200.0 / 255.0, 40.0 / 255.0]) {
        assert!((got - want).abs() <= 1.5 / 255.0, "BMP pixel {bmp_px:?} vs {want}");
    }

    // Narrowing back to 8-bit restores the sRGB profile and 133/200/40 values.
    s.execute("image.mode.bits8", json!({})).unwrap();
    let d8 = doc(&s);
    let icc8 = d8.icc_profile.as_deref().expect("narrowed 8-bit document should carry sRGB");
    assert!(
        craft_cms::Profile::parse(icc8).unwrap().same_colors(craft_cms::Builtin::Srgb.profile()),
        "narrowing 32-bit linear sRGB back to 8-bit should tag sRGB"
    );
    let px8 = d8.layers[0].surface().unwrap().pixel(0, 0);
    for (got, want) in px8.iter().zip([133.0 / 255.0, 200.0 / 255.0, 40.0 / 255.0]) {
        assert!((got - want).abs() <= 0.6 / 255.0, "8-bit pixel {px8:?} vs {want}");
    }
}

#[test]
fn thirty_two_bit_respects_non_srgb_gray_and_already_linear_profiles() {
    // 1. ProPhoto RGB (gamma 1.8) widens using its own TRC (~0.289 for 128/255), not sRGB (0.216).
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 2, "height": 2, "background": "white"})).unwrap();
    s.edit("setup", |doc, _| {
        doc.icc_profile = Some(craft_cms::Builtin::ProPhotoCompat.profile().to_bytes());
        doc.layers[0].surface_mut().unwrap().fill_rect(Rect::new(0, 0, 2, 2), &[128.0 / 255.0, 128.0 / 255.0, 128.0 / 255.0, 1.0]);
        Ok(())
    })
    .unwrap();
    s.execute("image.mode.bits32", json!({})).unwrap();
    let px = doc(&s).layers[0].surface().unwrap().pixel(0, 0);
    let want_prophoto = (128.0f32 / 255.0).powf(1.8);
    assert!((px[0] - want_prophoto).abs() < 2e-3, "ProPhoto 32-bit pixel {px:?} vs {want_prophoto}");

    // 2. sGray widens with its own sRGB TRC (~0.216 for 128/255, not Dot Gain ~0.302) and tags linear gray.
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 2, "height": 2, "mode": "grayscale", "background": "white"})).unwrap();
    s.edit("setup", |doc, _| {
        doc.icc_profile = Some(craft_cms::Builtin::SGray.profile().to_bytes());
        doc.layers[0].surface_mut().unwrap().fill_rect(Rect::new(0, 0, 2, 2), &[128.0 / 255.0, 1.0]);
        Ok(())
    })
    .unwrap();
    s.execute("image.mode.bits32", json!({})).unwrap();
    let d = doc(&s);
    let g_icc = d.icc_profile.as_deref().expect("32-bit gray should carry linear gray ICC");
    assert!(craft_cms::Profile::parse(g_icc).unwrap().same_colors(craft_cms::builtin::linear_gray()));
    let gpx = d.layers[0].surface().unwrap().pixel(0, 0);
    assert!((gpx[0] - 0.2159).abs() < 2e-3, "sGray 32-bit pixel {gpx:?}");
    let exr = photocraft_io::export(d, "g.exr", &photocraft_io::ExportOptions::default()).unwrap();
    let exr_doc = photocraft_io::import("g.exr", &exr.bytes).unwrap().document;
    let exr_g = exr_doc.layers[0].surface().unwrap().pixel(0, 0)[0];
    assert!((exr_g - 0.2159).abs() < 2e-3, "gray EXR pixel {exr_g} should not linearise twice");

    // 3. An already-linear 16-bit RGB document widens to 32-bit without linearising a second time.
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 2, "height": 2, "depth": 16, "background": "white"})).unwrap();
    s.edit("setup", |doc, _| {
        doc.icc_profile = Some(craft_cms::Builtin::LinearSrgb.profile().to_bytes());
        doc.layers[0].surface_mut().unwrap().fill_rect(Rect::new(0, 0, 2, 2), &[0.25, 0.5, 0.75, 1.0]);
        Ok(())
    })
    .unwrap();
    s.execute("image.mode.bits32", json!({})).unwrap();
    let lpx = doc(&s).layers[0].surface().unwrap().pixel(0, 0);
    for (got, want) in lpx.iter().zip([0.25f32, 0.5, 0.75]) {
        assert!((got - want).abs() < 1e-3, "already-linear 16-bit -> 32-bit pixel {lpx:?} vs {want}");
    }
}

fn description_of(d: &photocraft_doc::Document) -> String {
    craft_cms::Profile::parse(d.icc_profile.as_deref().expect("tagged")).unwrap().description
}

#[test]
fn thirty_two_bit_names_the_linear_profile_like_the_reference() {
    // #16585: sRGB, ProPhoto RGB and gray get "<Profile> (Linear RGB Profile)" / "Linear Grayscale Profile".
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 2, "height": 2, "background": "white"})).unwrap();
    s.execute("image.mode.bits32", json!({})).unwrap();
    assert_eq!(description_of(doc(&s)), "sRGB IEC61966-2.1 (Linear RGB Profile)");

    s.execute("image.mode.bits8", json!({})).unwrap();
    s.edit("tag", |doc, _| {
        doc.icc_profile = Some(craft_cms::Builtin::ProPhotoCompat.profile().to_bytes());
        Ok(())
    })
    .unwrap();
    s.execute("image.mode.bits32", json!({})).unwrap();
    assert_eq!(description_of(doc(&s)), format!("{} (Linear RGB Profile)", craft_cms::Builtin::ProPhotoCompat.description()));

    let mut g = crate::session();
    g.execute("file.new", json!({"width": 2, "height": 2, "mode": "grayscale", "background": "white"})).unwrap();
    g.execute("image.mode.bits32", json!({})).unwrap();
    assert_eq!(description_of(doc(&g)), "Linear Grayscale Profile");
}

#[test]
fn narrowing_linear_prophoto_converts_to_the_working_rgb() {
    // #16585: ProPhoto 128/64/200 goes to 32 bits and comes back as sRGB 155/52/223.
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 2, "height": 2, "background": "white"})).unwrap();
    s.edit("setup", |doc, _| {
        doc.icc_profile = Some(craft_cms::Builtin::ProPhotoCompat.profile().to_bytes());
        doc.layers[0].surface_mut().unwrap().fill_rect(Rect::new(0, 0, 2, 2), &[128.0 / 255.0, 64.0 / 255.0, 200.0 / 255.0, 1.0]);
        Ok(())
    })
    .unwrap();
    s.execute("image.mode.bits32", json!({})).unwrap();
    s.execute("image.mode.bits8", json!({})).unwrap();
    let d = doc(&s);
    let icc = craft_cms::Profile::parse(d.icc_profile.as_deref().unwrap()).unwrap();
    assert!(icc.same_colors(craft_cms::Builtin::Srgb.profile()), "narrowed to {}", icc.description);
    let px = d.layers[0].surface().unwrap().pixel(0, 0);
    for (got, want) in px.iter().zip([155.0, 52.0, 223.0]) {
        assert!((got * 255.0 - want).abs() <= 3.0, "{px:?}");
    }
}

#[test]
fn narrowing_linear_prophoto_converts_model_colours_with_the_pixels() {
    // #16585: a solid fill keeps no pixel cache, so its colour must follow the raster into the
    // working RGB; both carry the same ProPhoto 128/64/200 and must still agree afterwards.
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 2, "height": 2, "background": "white"})).unwrap();
    let rgb = [128.0 / 255.0, 64.0 / 255.0, 200.0 / 255.0];
    s.edit("setup", |doc, _| {
        doc.icc_profile = Some(craft_cms::Builtin::ProPhotoCompat.profile().to_bytes());
        doc.layers[0].surface_mut().unwrap().fill_rect(Rect::new(0, 0, 2, 2), &[rgb[0], rgb[1], rgb[2], 1.0]);
        let fill = Layer::new("Fill", LayerContent::Fill(photocraft_doc::Fill::Solid(photocraft_color::Color::rgba(rgb[0], rgb[1], rgb[2], 1.0))));
        let mut layers = doc.layers.to_vec();
        layers.push(fill);
        doc.layers = layers.into();
        Ok(())
    })
    .unwrap();
    s.execute("image.mode.bits32", json!({})).unwrap();
    s.execute("image.mode.bits8", json!({})).unwrap();
    let d = doc(&s);
    let px = d.layers[0].surface().unwrap().pixel(0, 0);
    let LayerContent::Fill(photocraft_doc::Fill::Solid(c)) = &d.layers[1].content else { panic!("fill layer") };
    for (k, (got, raster)) in c.c.iter().zip(px.iter()).enumerate().take(3) {
        assert!((got - raster).abs() <= 3.0 / 255.0, "channel {k}: fill {:?} vs raster {px:?}", c.c);
    }
}

#[test]
fn encoded_name_drops_either_linear_suffix() {
    // #16585: documents saved before the rename carry "<Profile> (Linear)".
    for linear in ["Wide RGB (Linear RGB Profile)", "Wide RGB (Linear)", "Wide RGB"] {
        assert_eq!(encoded_name(linear), "Wide RGB (sRGB-encoded)", "{linear}");
    }
}

#[test]
fn narrowing_linear_gray_converts_model_colours_with_the_pixels() {
    // #16585: a Dot Gain 20% document narrowed to a Gray Gamma 2.2 working gray re-encodes its
    // pixels; an uncached solid fill with the same value must follow them.
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 2, "height": 2, "mode": "grayscale", "background": "white"})).unwrap();
    s.edit("setup", |doc, _| {
        doc.icc_profile = Some(craft_cms::Builtin::DotGain20Compat.profile().to_bytes());
        doc.layers[0].surface_mut().unwrap().fill_rect(Rect::new(0, 0, 2, 2), &[128.0 / 255.0, 1.0]);
        let fill = Layer::new("Fill", LayerContent::Fill(photocraft_doc::Fill::Solid(photocraft_color::Color::gray(128.0 / 255.0))));
        let mut layers = doc.layers.to_vec();
        layers.push(fill);
        doc.layers = layers.into();
        Ok(())
    })
    .unwrap();
    let mut settings = crate::color_cmds::ColorExt::color(&s).settings.clone();
    settings.working_gray = craft_cms::Builtin::GrayGamma22.id().into();
    crate::color_cmds::ColorExt::color_mut(&mut s).settings = settings;
    s.execute("image.mode.bits32", json!({})).unwrap();
    s.execute("image.mode.bits8", json!({})).unwrap();
    let d = doc(&s);
    let raster = d.layers[0].surface().unwrap().pixel(0, 0)[0];
    let LayerContent::Fill(photocraft_doc::Fill::Solid(c)) = &d.layers[1].content else { panic!("fill layer") };
    assert!(raster * 255.0 > 140.0, "the raster is re-encoded: {raster}");
    assert!((c.c[0] - raster).abs() <= 3.0 / 255.0, "fill {:?} vs raster {raster}", c.c);
}

#[test]
fn narrowing_linear_gray_keeps_model_colours_of_the_documents_own_gray() {
    // #16585: the fill is in the document's own gray, not always Dot Gain 20%. Gray Gamma 2.2
    // document, same working gray: the raster comes back as it was, and so must the fill.
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 2, "height": 2, "mode": "grayscale", "background": "white"})).unwrap();
    s.edit("setup", |doc, _| {
        doc.icc_profile = Some(craft_cms::Builtin::GrayGamma22.profile().to_bytes());
        doc.layers[0].surface_mut().unwrap().fill_rect(Rect::new(0, 0, 2, 2), &[128.0 / 255.0, 1.0]);
        let fill = Layer::new("Fill", LayerContent::Fill(photocraft_doc::Fill::Solid(photocraft_color::Color::gray(128.0 / 255.0))));
        let mut layers = doc.layers.to_vec();
        layers.push(fill);
        doc.layers = layers.into();
        Ok(())
    })
    .unwrap();
    let mut settings = crate::color_cmds::ColorExt::color(&s).settings.clone();
    settings.working_gray = craft_cms::Builtin::GrayGamma22.id().into();
    crate::color_cmds::ColorExt::color_mut(&mut s).settings = settings;
    s.execute("image.mode.bits32", json!({})).unwrap();
    s.execute("image.mode.bits8", json!({})).unwrap();
    let d = doc(&s);
    let raster = d.layers[0].surface().unwrap().pixel(0, 0)[0];
    let LayerContent::Fill(photocraft_doc::Fill::Solid(c)) = &d.layers[1].content else { panic!("fill layer") };
    assert!((raster * 255.0 - 128.0).abs() <= 1.0, "raster {raster}");
    assert!((c.c[0] - raster).abs() <= 1.0 / 255.0, "fill {:?} vs raster {raster}", c.c);
}

#[test]
fn narrowing_linear_gray_with_the_default_working_gray_converts_model_colours_with_the_pixels() {
    // Default Color Settings (Dot Gain 20% working gray): the pixels go through the default
    // transfer and the document is tagged Dot Gain 20%, so the fill must follow them.
    for own in [craft_cms::Builtin::GrayGamma22, craft_cms::Builtin::GrayGamma18] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 2, "height": 2, "mode": "grayscale", "background": "white"})).unwrap();
        s.edit("setup", |doc, _| {
            doc.icc_profile = Some(own.profile().to_bytes());
            doc.layers[0].surface_mut().unwrap().fill_rect(Rect::new(0, 0, 2, 2), &[128.0 / 255.0, 1.0]);
            let fill = Layer::new("Fill", LayerContent::Fill(photocraft_doc::Fill::Solid(photocraft_color::Color::gray(128.0 / 255.0))));
            let mut layers = doc.layers.to_vec();
            layers.push(fill);
            doc.layers = layers.into();
            Ok(())
        })
        .unwrap();
        s.execute("image.mode.bits32", json!({})).unwrap();
        s.execute("image.mode.bits8", json!({})).unwrap();
        let d = doc(&s);
        let raster = d.layers[0].surface().unwrap().pixel(0, 0)[0];
        let LayerContent::Fill(photocraft_doc::Fill::Solid(c)) = &d.layers[1].content else { panic!("fill layer") };
        assert!((raster * 255.0 - 128.0).abs() > 2.0, "the raster is re-encoded: {raster}");
        assert!((c.c[0] - raster).abs() <= 3.0 / 255.0, "fill {:?} vs raster {raster}", c.c);
    }
}

#[test]
fn narrowing_linear_gray_tags_the_working_gray_and_keeps_the_value() {
    for working in [craft_cms::Builtin::DotGain20Compat, craft_cms::Builtin::GrayGamma22] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 2, "height": 2, "mode": "grayscale", "background": "white"})).unwrap();
        s.edit("setup", |doc, _| {
            doc.icc_profile = Some(working.profile().to_bytes());
            doc.layers[0].surface_mut().unwrap().fill_rect(Rect::new(0, 0, 2, 2), &[128.0 / 255.0, 1.0]);
            Ok(())
        })
        .unwrap();
        let mut settings = crate::color_cmds::ColorExt::color(&s).settings.clone();
        settings.working_gray = working.id().into();
        crate::color_cmds::ColorExt::color_mut(&mut s).settings = settings;
        s.execute("image.mode.bits32", json!({})).unwrap();
        s.execute("image.mode.bits8", json!({})).unwrap();
        let d = doc(&s);
        let icc = craft_cms::Profile::parse(d.icc_profile.as_deref().unwrap()).unwrap();
        assert!(icc.same_colors(working.profile()), "narrowed to {}", icc.description);
        let g = d.layers[0].surface().unwrap().pixel(0, 0)[0] * 255.0;
        assert!((g - 128.0).abs() <= 1.0, "{working:?}: {g}");
    }
}

#[test]
fn grayscale_conversion_matches_photoshop() {
    // Photoshop 27.11, default Color Settings (working gray Dot Gain 20 %): Image > Mode >
    // Grayscale turns sRGB 64 / 128 / 192 grey and pure red into 46 / 105 / 177 / 107.
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 4, "height": 1, "background": "white"})).unwrap();
    s.edit("paint", |doc, _| {
        let l = doc.layers.first_mut().unwrap();
        let surf = l.surface_mut().unwrap();
        for (x, c) in [[64.0, 64.0, 64.0], [128.0, 128.0, 128.0], [192.0, 192.0, 192.0], [255.0, 0.0, 0.0]].iter().enumerate() {
            surf.fill_rect(Rect::new(x as i32, 0, x as i32 + 1, 1), &[c[0] / 255.0, c[1] / 255.0, c[2] / 255.0, 1.0]);
        }
        Ok(())
    })
    .unwrap();
    s.execute("image.mode.grayscale", json!({})).unwrap();
    let surf = doc(&s).layers[0].surface().unwrap();
    for (x, want) in [46.0, 105.0, 177.0, 107.0].iter().enumerate() {
        let got = surf.pixel(x as i32, 0)[0] * 255.0;
        assert!((got - want).abs() <= 1.5, "pixel {x}: {got} vs {want}");
    }
}

#[test]
fn mode_and_depth_conversions() {
    let mut s = session();
    s.execute("image.mode.grayscale", json!({})).unwrap();
    assert_eq!(doc(&s).mode, ColorMode::Grayscale);
    assert_eq!(doc(&s).layers[1].surface().unwrap().format().mode, ColorMode::Grayscale);
    s.execute("image.mode.bits16", json!({})).unwrap();
    assert_eq!(doc(&s).depth, SampleType::U16);
    assert_eq!(doc(&s).layers[1].surface().unwrap().format().sample, SampleType::U16);
    assert_eq!(doc(&s).layers[1].mask.as_ref().unwrap().surface.format().sample, SampleType::U16);
    s.execute("image.mode.cmyk", json!({})).unwrap();
    s.execute("image.mode.lab", json!({})).unwrap();
    s.execute("image.mode.rgb", json!({})).unwrap();
    // CMYK and Lab have no 32 Bits/Channel (#25415): the depth changes in RGB.
    s.execute("image.mode.bits32", json!({})).unwrap();
    s.execute("image.mode.bits8", json!({})).unwrap();
    let d = doc(&s);
    assert_eq!((d.mode, d.depth), (ColorMode::Rgb, SampleType::U8));
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(doc(&s).depth, SampleType::F32);
    let revision = s.active().unwrap().revision;
    s.execute("image.mode.bits32", json!({})).unwrap();
    assert_eq!(s.active().unwrap().revision, revision, "an unchanged bit depth must preserve the history branch");
    assert!(s.redo(), "selecting the current depth must not discard the undone conversion");
    assert_eq!(doc(&s).depth, SampleType::U8);
}

/// Duplicate › Merged Layers Only gives one locked Background when the source has one and a
/// plain "Layer 1" (keeping transparency) when it doesn't, as Photoshop does.
#[test]
fn merged_duplicate_is_a_background_only_when_the_source_has_one() {
    let mut s = session();
    s.execute("image.duplicate", json!({"mergedOnly": true})).unwrap();
    let d = doc(&s);
    assert!(d.is_background(d.layers[0].id), "source has a Background: the merged copy is one");
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "background": "transparent"})).unwrap();
    s.execute("image.duplicate", json!({"mergedOnly": true})).unwrap();
    let d = doc(&s);
    assert!(d.background().is_none(), "transparent source: no Background in the copy");
    assert_eq!(d.layers[0].name, "Layer 1");
}

#[test]
fn duplicate_document() {
    let mut s = session();
    let r = s.execute("image.duplicate", json!({"mergedOnly": true})).unwrap();
    assert_eq!(r["document"], json!(1));
    assert_eq!(s.documents().len(), 2);
    assert_eq!(doc(&s).layers.len(), 1);
    assert!(doc(&s).name.ends_with("copy"));
}

/// #9212: a bicubic shrink stores the image between its two passes with one axis at its old
/// size. A Background whose kept pixels reach (69999, 69999), halved from 200 to 100 px, ends at
/// about 35000 x 35000 px (4.9 GB, within the 8 GiB budget) but passes through about
/// 35000 x 70000 px (9.8 GB): refused before allocating. Bilinear has one pass and fits. The
/// check alone runs, so nothing that large is allocated either way.
#[cfg(target_pointer_width = "64")]
#[test]
fn hidden_resample_budget_counts_the_image_between_bicubic_passes() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 200, "height": 200})).unwrap();
    let mut d = doc(&s).clone();
    let bg = d.background_mut().unwrap().surface_mut().unwrap();
    bg.fill_rect(Rect::new(69_999, 69_999, 70_000, 70_000), &[1.0, 0.0, 0.0, 1.0]);
    let err = check_hidden_resample_budget("image.imageSize", &mut d, 0.5, 0.5, Resample::Bicubic).unwrap_err().to_string();
    assert!(err.contains(" x 70000 px is "), "{err}");
    check_hidden_resample_budget("image.imageSize", &mut d, 0.5, 0.5, Resample::Bilinear).unwrap();
}

#[test]
fn trim_and_duplicate_merged_on_too_large_document_fail_gracefully_without_panic() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40000, "height": 30000, "background": "transparent"})).unwrap();
    let initial_layers = doc(&s).layers.len();
    let initial_bounds = doc(&s).bounds();
    let initial_rev = s.active().unwrap().revision;
    let initial_docs = s.documents().len();

    let trim_res = s.execute("image.trim", json!({"basedOn": "topLeft"}));
    assert!(trim_res.is_err(), "trim on too-large document must return error");
    let err = trim_res.unwrap_err().to_string();
    assert!(err.contains("too large to trim"), "error should explain document is too large: {err}");
    assert_eq!(doc(&s).layers.len(), initial_layers, "layer count unchanged after failed trim");
    assert_eq!(doc(&s).bounds(), initial_bounds, "canvas size unchanged after failed trim");
    assert_eq!(s.active().unwrap().revision, initial_rev, "revision unchanged after failed trim");

    let dup_res = s.execute("image.duplicate", json!({"mergedOnly": true}));
    assert!(dup_res.is_err(), "duplicate merged on too-large document must return error");
    let dup_err = dup_res.unwrap_err().to_string();
    assert!(dup_err.contains("too large to duplicate merged"), "error should explain document is too large: {dup_err}");
    assert_eq!(s.documents().len(), initial_docs, "document count unchanged after failed duplicate");
    assert_eq!(doc(&s).layers.len(), initial_layers, "layer count unchanged after failed duplicate");
    assert_eq!(doc(&s).bounds(), initial_bounds, "canvas size unchanged after failed duplicate");
    assert_eq!(s.active().unwrap().revision, initial_rev, "revision unchanged after failed duplicate");
}

/// #15176: each Image › Mode conversion names its history state after the menu item, not
/// "Mode Change" / "Bit Depth".
#[test]
fn mode_conversions_name_history_after_menu_item() {
    let mut s = session();
    s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    for (cmd, label) in [
        ("image.mode.grayscale", "Grayscale"),
        ("image.mode.rgb", "RGB Color"),
        ("image.mode.cmyk", "CMYK Color"),
        ("image.mode.lab", "Lab Color"),
        ("image.mode.multichannel", "Multichannel"),
        ("image.mode.rgb", "RGB Color"),
        ("image.mode.bits16", "16 Bits/Channel"),
        ("image.mode.bits32", "32 Bits/Channel"),
        ("image.mode.bits8", "8 Bits/Channel"),
    ] {
        s.execute(cmd, json!({})).unwrap();
        assert_eq!(s.active().unwrap().history.undo_label(), Some(label), "{cmd}");
    }
}

/// Image Size scales the whole appearance (pixels, effects, shape strokes). A feathered layer
/// mask's soft edge must shrink with the image too.
#[test]
fn image_size_scales_a_layer_masks_soft_edge() {
    // Pixels across row `y` whose red-over-white tint is partial: the width of the soft edge.
    let soft = |s: &Session, y: i32| {
        let d = doc(s);
        let img = photocraft_compose::render(d, d.bounds());
        (0..d.size.width as i32).filter(|&x| (0.05..0.95).contains(&img.get(x, y)[1])).count()
    };
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 200, "height": 100, "background": "white"})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("paint", |doc, active| {
        let l = doc.layer_mut(active.unwrap()).unwrap();
        l.surface_mut().unwrap().fill_rect(Rect::new(0, 0, 200, 100), &[1.0, 0.0, 0.0, 1.0]);
        let mut m = photocraft_doc::LayerMask::reveal_all();
        m.surface.fill_rect(Rect::new(0, 0, 100, 100), &[0.0]);
        m.feather = 12.0;
        l.mask = Some(m);
        Ok(())
    })
    .unwrap();
    let before = soft(&s, 50);
    s.execute("image.imageSize", json!({"width": 100, "height": 50})).unwrap();
    let after = soft(&s, 25);
    assert!(before > 4, "the feather makes a soft edge: {before}");
    assert!((after as f64) < before as f64 * 0.75, "half the image size, but the mask's soft edge kept its width: {before} px -> {after} px");
}

/// A pixel layer with a layer and a vector mask, a shape layer and a smart object with a filter
/// mask, every feather set to `feather`.
fn feathered_layers(feather: f32) -> Session {
    let mut s = session();
    s.execute("shape.create", json!({"kind": "rect", "rect": [5, 5, 20, 10], "fill": "#e07020"})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("paint", |doc, active| {
        doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(20, 5, 35, 15), &[0.0, 0.0, 1.0, 1.0]);
        Ok(())
    })
    .unwrap();
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    s.edit("feather", |doc, _| {
        let n = doc.layers.len();
        for l in &mut doc.layers[n - 3..] {
            match &mut l.content {
                LayerContent::Shape(sh) => sh.feather = feather,
                LayerContent::Smart(so) => so.filter_mask = Some(photocraft_doc::LayerMask { feather, ..photocraft_doc::LayerMask::reveal_all() }),
                _ => {
                    l.mask.as_mut().unwrap().feather = feather;
                    l.vector_mask = Some(photocraft_doc::VectorMask { feather, ..photocraft_doc::VectorMask::new(Default::default()) });
                }
            }
        }
        Ok(())
    })
    .unwrap();
    assert_eq!(feathers(&s).len(), 4, "every kind of feather is present");
    s
}

/// Layer mask, vector mask, shape and smart filter mask feathers, in that order.
fn feathers(s: &Session) -> Vec<f32> {
    let mut out = Vec::new();
    for l in &doc(s).layers {
        out.extend(l.mask.as_ref().filter(|_| !matches!(l.content, LayerContent::Smart(_) | LayerContent::Shape(_))).map(|m| m.feather));
        out.extend(l.vector_mask.as_ref().map(|m| m.feather));
        match &l.content {
            LayerContent::Shape(sh) => out.push(sh.feather),
            LayerContent::Smart(so) => out.extend(so.filter_mask.as_ref().map(|m| m.feather)),
            _ => {}
        }
    }
    out
}

/// Every mask feather is drawn in document pixels, so Image Size scales it with the pixels:
/// smaller when shrinking, larger (up to the 1000 px limit) when enlarging, untouched with
/// Resample off, and back to the original on undo.
#[test]
fn image_size_scales_every_mask_feather() {
    let mut s = feathered_layers(10.0);
    s.execute("image.imageSize", json!({"width": 20, "height": 10})).unwrap();
    let shrunk = feathers(&s);
    assert_eq!(shrunk, [5.0; 4], "half the size, half of every feather");
    s.undo();
    assert_eq!(feathers(&s), [10.0; 4], "undo restores every feather");

    let mut s = feathered_layers(10.0);
    s.execute("image.imageSize", json!({"width": 80, "height": 40})).unwrap();
    let grown = feathers(&s);
    assert_eq!(grown, [20.0; 4], "twice the size, twice every feather");

    let mut s = feathered_layers(800.0);
    s.execute("image.imageSize", json!({"width": 80, "height": 40})).unwrap();
    let capped = feathers(&s);
    assert_eq!(capped, [1000.0; 4], "feathers stop at the limit Properties allows");

    let mut s = feathered_layers(10.0);
    s.execute("image.imageSize", json!({"resolution": 144, "resample": "none"})).unwrap();
    assert_eq!(doc(&s).size.width, 40, "Resample off keeps the pixels");
    assert_eq!(feathers(&s), [10.0; 4], "Resample off changes no feather");
}
