use super::*;
use photocraft_geom::Rect;

fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 48, "height": 32})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("pattern", |doc, active| {
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        for y in 0..32 {
            for x in 0..48 {
                let v = ((x * 5 + y * 3) % 17) as f32 / 16.0;
                surf.write_pixel(x, y, &[v, 1.0 - v, (x % 3) as f32 / 2.0, 1.0]);
            }
        }
        Ok(())
    })
    .unwrap();
    s
}

/// Recorded Lens Flare centers can be beyond the canvas, without clipping to its edge.
#[test]
fn lens_flare_keeps_off_canvas_centers_and_native_defaults() {
    let Some(FilterParams::LensFlare { center_x, center_y, .. }) = params_for("filter.render.lensFlare", &json!({"centerX": 5.0, "centerY": -5.0})) else {
        panic!("Lens Flare")
    };
    assert_eq!((center_x, center_y), (5.0, -5.0));
    let Some(FilterParams::LensFlare { center_x, center_y, .. }) = params_for("filter.render.lensFlare", &json!({})) else { panic!("Lens Flare") };
    assert_eq!((center_x, center_y), (0.5, 0.5));
}

/// Extreme centers and malformed inputs remain bounded command executions with finite pixels.
#[test]
fn lens_flare_extreme_centers_do_not_panic_or_corrupt_pixels() {
    for lens in ["zoom", "prime35", "prime105", "moviePrime"] {
        for p in [
            json!({"centerX": 1e300, "centerY": -1e300, "lens": lens}),
            json!({"centerX": 1e38, "centerY": -1e38, "lens": lens}),
            json!({"centerX": null, "centerY": [], "lens": lens}),
            json!({"centerX": 5, "centerY": -5, "brightness": -100, "lens": lens}),
        ] {
            let mut s = session();
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| s.execute("filter.render.lensFlare", p.clone())));
            assert!(result.is_ok(), "{p}");
            assert!(pixels(&s).iter().all(|v| v.is_finite()), "non-finite pixels for {p}");
        }
    }
}

fn pixels(s: &Session) -> Vec<f32> {
    let d = s.active().unwrap();
    d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap().read_region(Rect::new(0, 0, 48, 32))
}

const IDS: [&str; 34] = [
    "filter.pixelate.colorHalftone",
    "filter.pixelate.crystallize",
    "filter.pixelate.facet",
    "filter.pixelate.fragment",
    "filter.pixelate.mezzotint",
    "filter.pixelate.pointillize",
    "filter.stylize.diffuse",
    "filter.stylize.extrude",
    "filter.stylize.oilPaint",
    "filter.stylize.tiles",
    "filter.stylize.traceContour",
    "filter.stylize.wind",
    "filter.distort.shear",
    "filter.distort.zigZag",
    "filter.render.fibers",
    "filter.render.lensFlare",
    "filter.render.lightingEffects",
    "filter.render.relight",
    "filter.noise.reduceNoise",
    "filter.blur.smartBlur",
    "filter.blur.lensBlur",
    "filter.blur.shapeBlur",
    "filter.blurGallery.tiltShift",
    "filter.blurGallery.irisBlur",
    "filter.blurGallery.fieldBlur",
    "filter.blurGallery.spinBlur",
    "filter.blurGallery.pathBlur",
    "filter.other.custom",
    "filter.other.hsbHsl",
    "filter.video.deInterlace",
    "filter.video.ntscColors",
    "filter.stylize.wind",
    "filter.distort.zigZag",
    "filter.blur.smartBlur",
];

fn test_params(id: &str) -> Value {
    match id {
        "filter.distort.shear" => json!({"amount": 40}),
        "filter.extrude" => json!({}),
        "filter.stylize.extrude" => json!({"size": 6, "depth": 40}),
        "filter.stylize.tiles" => json!({"count": 4, "maxOffset": 30}),
        "filter.blur.shapeBlur" => json!({"radius": 5, "shape": "star"}),
        "filter.blur.lensBlur" => json!({"radius": 4}),
        "filter.blurGallery.tiltShift" => json!({"blur": 6}),
        "filter.blurGallery.irisBlur" => json!({"blur": 6}),
        "filter.blurGallery.fieldBlur" => json!({"blur": 4}),
        "filter.blurGallery.pathBlur" => json!({"speed": 8}),
        "filter.other.custom" => json!({"kernel": [0,0,0,0,0, 0,0,-1,0,0, 0,-1,5,-1,0, 0,0,-1,0,0, 0,0,0,0,0]}),
        "filter.blur.smartBlur" => json!({"threshold": 60}),
        _ => json!({}),
    }
}

#[test]
fn ids_match_the_menu_catalog_and_are_unique() {
    crate::install().unwrap();
    let all = crate::command_specs();
    for id in IDS {
        assert!(crate::commands::find(id).is_some(), "{id} not registered");
        assert_eq!(all.iter().filter(|c| c.id == id).count(), 1, "{id} registered twice");
        assert!(params_for(id, &Value::Null).is_some(), "{id} has no params mapping");
    }
    assert!(crate::commands::find("filter.distort.displace").is_some());
}

#[test]
fn every_new_filter_runs_changes_pixels_and_undoes_in_one_step() {
    for id in IDS {
        let mut s = session();
        let before = pixels(&s);
        let depth = s.active().unwrap().history.past_len();
        let r = s.execute(id, test_params(id)).unwrap_or_else(|e| panic!("{id}: {e}"));
        assert!(r.get("filter").is_some(), "{id}");
        assert_ne!(pixels(&s), before, "{id} changed nothing");
        assert_eq!(s.active().unwrap().history.past_len(), depth + 1, "{id} is one history step");
        s.execute("edit.undo", json!({})).unwrap();
        assert_eq!(pixels(&s), before, "{id} undo");
    }
}

#[test]
fn new_filters_work_at_16_and_32_bit() {
    for (depth, mode) in [(16, "rgb"), (32, "rgb"), (8, "cmyk"), (16, "lab"), (8, "gray")] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 24, "height": 16, "depth": depth, "mode": mode})).unwrap();
        s.execute("layer.new.layer", json!({})).unwrap();
        // A wash written directly: `edit.fill` belongs to another engine crate.
        s.edit("wash", |doc, active| {
            let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
            let mut px = vec![0.4f32; surf.channels()];
            px[0] = 0.2;
            *px.last_mut().unwrap() = 1.0;
            for y in 0..16 {
                for x in 0..24 {
                    surf.write_pixel(x, y, &px);
                }
            }
            Ok(())
        })
        .unwrap();
        for id in IDS {
            // #32466: Wind is refused in 16-bit and 32-bit RGB documents.
            if mode == "rgb" && id == "filter.stylize.wind" {
                continue;
            }
            if id == "filter.blur.smartBlur" && depth != 8 {
                assert!(!s.is_enabled(id));
                continue;
            }
            // Reduce Noise is refused in RGB 32-bit documents (#31762); reduce_noise_modes_tests covers it.
            if id == "filter.noise.reduceNoise" && depth == 32 && mode == "rgb" {
                continue;
            }
            // Refused in these documents (#30255 and the like); `filter_document_modes_tests` checks where.
            let refused = match id {
                "filter.stylize.extrude" => depth > 8,
                "filter.stylize.tiles" => mode == "rgb" && depth > 8,
                "filter.other.hsbHsl" => mode != "rgb" || depth == 32,
                "filter.render.lensFlare" | "filter.stylize.oilPaint" | "filter.video.ntscColors" => mode != "rgb",
                // CMYK documents refuse De-Interlace (#28024, `deinterlace_modes_tests`).
                "filter.video.deInterlace" => mode == "cmyk",
                _ => false,
            };
            if !refused {
                s.execute(id, test_params(id)).unwrap_or_else(|e| panic!("{id} at {depth}-bit {mode}: {e}"));
            }
        }
    }
}

#[test]
fn disabled_without_pixel_layer() {
    let mut s = crate::session();
    for id in IDS {
        assert!(!s.is_enabled(id), "{id}");
    }
    s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    s.execute("layer.newAdjustmentLayer.invert", json!({})).unwrap();
    assert!(!s.is_enabled("filter.stylize.oilPaint"));
}

#[test]
fn selection_limits_new_filters() {
    let mut s = session();
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 12, "height": 12})).unwrap();
    let before = pixels(&s);
    s.execute("filter.pixelate.crystallize", json!({"cellSize": 4})).unwrap();
    let after = pixels(&s);
    let far = (28 * 48 + 40) * 4;
    assert_eq!(after[far..far + 4], before[far..far + 4]);
    assert_ne!(after[..12 * 4], before[..12 * 4]);
}

#[test]
fn last_filter_repeats_new_filters() {
    let mut s = session();
    s.execute("filter.stylize.diffuse", json!({"seed": 3})).unwrap();
    let once = pixels(&s);
    assert!(s.is_enabled("filter.lastFilter"));
    s.execute("filter.lastFilter", json!({})).unwrap();
    assert_ne!(pixels(&s), once);
}

#[test]
fn colour_filters_use_and_record_tool_colours() {
    let mut s = session();
    s.tools.foreground = [1.0, 0.0, 0.0, 1.0];
    s.tools.background = [0.0, 0.0, 1.0, 1.0];
    let r = s.execute("filter.render.fibers", json!({"seed": 1})).unwrap();
    assert_eq!(r["filter"]["foreground"], json!([1.0, 0.0, 0.0, 1.0]));
    let px = pixels(&s);
    for p in px.as_chunks::<4>().0 {
        assert!(p[1] < 1e-2 && (p[0] + p[2] - 1.0).abs() < 2e-2, "{p:?}");
    }
}

#[test]
fn fibers_fill_an_empty_layer() {
    // #5241: Fibers renders from the colours, not the layer's pixels, so an empty layer fills
    // like in Photoshop (and can be transformed afterwards).
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 48, "height": 32})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("filter.render.fibers", json!({"seed": 3})).unwrap();
    let px = pixels(&s);
    assert!(px.as_chunks::<4>().0.iter().all(|p| p[3] == 1.0), "every pixel is rendered opaque");
    s.execute("edit.transform.flipHorizontal", json!({})).unwrap();

    // With a selection only the selection fills.
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("select.rect", json!({"x": 4, "y": 4, "width": 10, "height": 6})).unwrap();
    s.execute("filter.render.fibers", json!({"seed": 3})).unwrap();
    let d = s.active().unwrap();
    let surf = d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap();
    assert_eq!(surf.content_bounds(), Rect::new(4, 4, 14, 10));
}

#[test]
fn displace_reads_another_document() {
    // Map documents: a flat colour that shifts 3 px right at 25 % (see the algo test): on an 8-bit
    // map level 140, 12 over Photoshop's zero; on a 32-bit one 3/64 over half.
    for (depth, v) in [(8, 140.0 / 255.0), (32, 0.5 + 3.0 / 64.0)] {
        let mut s = session();
        s.execute("file.new", json!({"width": 8, "height": 8, "depth": depth})).unwrap();
        s.edit("map", |doc, _| {
            let bg = doc.layers[0].id;
            doc.layer_mut(bg).unwrap().surface_mut().unwrap().fill_rect(Rect::new(0, 0, 8, 8), &[v, 0.5, 0.5, 1.0]);
            Ok(())
        })
        .unwrap();
        s.set_active(0);
        let before = pixels(&s);
        assert!(s.execute("filter.distort.displace", json!({})).is_err(), "needs a map");
        s.execute("filter.distort.displace", json!({"mapDocument": 1, "horizontal": 25, "vertical": 0, "fit": "tile", "undefinedAreas": "wrap"})).unwrap();
        let after = pixels(&s);
        let at = |v: &[f32], x: usize, y: usize| v[(y * 48 + x) * 4];
        for x in 5..40 {
            assert!((at(&after, x, 10) - at(&before, x + 3, 10)).abs() < 1e-2, "{depth}-bit map, x={x}");
        }
    }
}

/// A map's zero: level 128 on an 8-bit map, as Photoshop's, and half on a 16- or 32-bit one,
/// which has no level 128. Read as level 127.5 of 255, half moved 0.5 px at 100 %.
#[test]
fn displace_map_zero_follows_its_depth() {
    for (depth, v) in [(8, 128.0 / 255.0), (16, 0.5), (32, 0.5)] {
        let mut s = session();
        s.execute("file.new", json!({"width": 8, "height": 8, "depth": depth})).unwrap();
        s.edit("map", |doc, _| {
            let bg = doc.layers[0].id;
            doc.layer_mut(bg).unwrap().surface_mut().unwrap().fill_rect(Rect::new(0, 0, 8, 8), &[v, v, v, 1.0]);
            Ok(())
        })
        .unwrap();
        s.set_active(0);
        let before = pixels(&s);
        s.execute("filter.distort.displace", json!({"mapDocument": 1, "horizontal": 100, "vertical": 100, "fit": "stretch", "undefinedAreas": "wrap"}))
            .unwrap();
        let after = pixels(&s);
        let worst = before.iter().zip(&after).map(|(a, b)| (a - b).abs()).fold(0.0f32, f32::max);
        assert!(worst < 1e-2, "{depth}-bit map at its zero moved pixels: off by {worst}");
    }
}

#[test]
fn lens_blur_uses_the_layer_mask_as_depth() {
    let mut s = session();
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    let before = pixels(&s);
    // Reveal-all mask = depth 1 everywhere; focal distance 255 puts it all in focus.
    s.execute("filter.blur.lensBlur", json!({"radius": 6, "depthMap": "layerMask", "focalDistance": 255})).unwrap();
    assert_eq!(pixels(&s), before);
    s.execute("filter.blur.lensBlur", json!({"radius": 6, "depthMap": "layerMask", "focalDistance": 0})).unwrap();
    assert_ne!(pixels(&s), before);
}

/// #7400: an alpha channel is a Lens Blur depth source, by name or index, as Photoshop lists
/// the document's channels in Depth Map › Source. A missing channel is an error that changes
/// nothing, and on a Smart Object (whose smart filters re-render without the channels) it is
/// refused instead of silently blurring without depth.
#[test]
fn lens_blur_reads_an_alpha_channel_as_depth() {
    let mut s = session();
    // A white channel: depth 1 everywhere. Creating it targets it; the filter is for the layer.
    s.execute("channel.new", json!({"name": "Depth Map", "fill": "white"})).unwrap();
    s.execute("channel.target", json!({"channel": "composite"})).unwrap();
    let before = pixels(&s);
    for channel in [json!("Depth Map"), json!(0)] {
        let p = |focal: f64| json!({"radius": 6, "depthMap": "channel", "depthChannel": channel, "focalDistance": focal});
        // Focal distance 255 puts depth 1 in focus: nothing blurs.
        s.execute("filter.blur.lensBlur", p(255.0)).unwrap();
        assert_eq!(pixels(&s), before, "{channel}: in focus");
        s.execute("filter.blur.lensBlur", p(0.0)).unwrap();
        assert_ne!(pixels(&s), before, "{channel}: out of focus blurs");
        s.execute("edit.undo", json!({})).unwrap();
        assert_eq!(pixels(&s), before);
    }
    for bad in [
        json!({"radius": 6, "depthMap": "channel"}),
        json!({"radius": 6, "depthMap": "channel", "depthChannel": "Nope"}),
        json!({"radius": 6, "depthMap": "channel", "depthChannel": 7}),
    ] {
        let doc = s.active().unwrap().doc.clone();
        let past = s.active().unwrap().history.past_len();
        let e = s.execute("filter.blur.lensBlur", bad.clone()).unwrap_err().to_string();
        assert!(e.contains("Lens Blur"), "{bad}: {e}");
        assert_eq!(pixels(&s), before, "{bad}: nothing changed");
        let st = s.active().unwrap();
        assert!(std::sync::Arc::ptr_eq(&doc, &st.doc), "{bad}: the document was replaced");
        assert_eq!(st.history.past_len(), past, "{bad}: a history step was recorded");
    }
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    let doc = s.active().unwrap().doc.clone();
    let past = s.active().unwrap().history.past_len();
    let e = s.execute("filter.blur.lensBlur", json!({"radius": 6, "depthMap": "channel", "depthChannel": "Depth Map"})).unwrap_err().to_string();
    assert!(e.contains("Smart Object"), "{e}");
    let st = s.active().unwrap();
    assert!(std::sync::Arc::ptr_eq(&doc, &st.doc), "no smart filter was added");
    assert_eq!(st.history.past_len(), past, "no history step");
}

/// Lens Blur reads its depth channel densely over the whole canvas: a canvas whose channel would
/// take more than Memory Usage is refused before the read, and the document is left as it was.
#[test]
fn lens_blur_refuses_a_depth_channel_past_the_memory_budget() {
    let mut s = crate::session();
    // 2600 × 2600 one-channel floats: 27 MB, past the 20 MB the unit tests allow.
    s.execute("file.new", json!({"width": 2600, "height": 2600})).unwrap();
    s.execute("channel.new", json!({"name": "Depth Map", "fill": "white"})).unwrap();
    s.execute("channel.target", json!({"channel": "composite"})).unwrap();
    let p = json!({"radius": 6, "depthMap": "channel", "depthChannel": "Depth Map"});
    let mut fp = params_for("filter.blur.lensBlur", &p).unwrap();
    let e = resolve(&s, &mut fp, &p).unwrap_err().to_string();
    assert!(e.contains("Lens Blur") && e.contains("Memory Usage") && e.contains("the document was not changed"), "{e}");
    assert!(matches!(fp, FilterParams::LensBlur { depth_map: None, .. }), "nothing was read");
    // The same channel on a canvas within the budget is read.
    let mut small = session();
    small.execute("channel.new", json!({"name": "Depth Map", "fill": "white"})).unwrap();
    let mut fp = params_for("filter.blur.lensBlur", &p).unwrap();
    resolve(&small, &mut fp, &p).unwrap();
    assert!(matches!(fp, FilterParams::LensBlur { depth_map: Some(_), .. }));
}

/// A Blur Gallery pin or path list past 256 entries is refused, by a new call and by a stored
/// filter's replay alike, rather than rendered with entries dropped; other filters' lists (Shear's
/// curve points) keep every entry.
#[test]
fn blur_gallery_pin_lists_past_the_limit_are_refused_not_cut() {
    let pins = |n: usize| (0..n).map(|i| json!({"x": (i % 16) as f64 / 16.0, "y": (i / 16) as f64 / 32.0, "blur": 2})).collect::<Vec<_>>();
    let mut s = session();
    let before = pixels(&s);
    let past = s.active().unwrap().history.past_len();
    for (id, key) in [
        ("filter.blurGallery.fieldBlur", "pins"),
        ("filter.blurGallery.irisBlur", "pins"),
        ("filter.blurGallery.spinBlur", "pins"),
        ("filter.blurGallery.pathBlur", "paths"),
    ] {
        let p = json!({ key: pins(257) });
        let e = s.execute(id, p.clone()).unwrap_err().to_string();
        assert!(e.contains("too many") && e.contains("256"), "{id}: {e}");
        let surf = s.active().unwrap().doc.layer(s.active().unwrap().active_layer.unwrap()).unwrap().surface().unwrap().clone();
        let replay = crate::filters::apply_filter_to_surface(id, &p, &surf, Rect::new(0, 0, 48, 32), None, Rect::new(0, 0, 48, 32));
        assert!(replay.is_err_and(|e| e.to_string().contains("too many")), "{id}: a stored list past the limit renders nothing short");
    }
    assert_eq!(pixels(&s), before, "nothing changed");
    assert_eq!(s.active().unwrap().history.past_len(), past, "no history step");
    // At the limit the call runs with every pin.
    let Some(FilterParams::FieldBlur { pins: kept }) = params_for("filter.blurGallery.fieldBlur", &json!({"pins": pins(256)})) else { panic!("Field Blur") };
    assert_eq!(kept.len(), 256);
    s.execute("filter.blurGallery.fieldBlur", json!({"pins": pins(256)})).unwrap();
    // Shear's points are not Blur Gallery pins: a 257-point curve keeps its last bend.
    let mut points: Vec<[f32; 2]> = (0..256).map(|j| [j as f32 / 256.0, 0.0]).collect();
    points.push([1.0, 0.5]);
    let Some(FilterParams::Shear { points: kept, .. }) = params_for("filter.distort.shear", &json!({"points": points})) else { panic!("Shear") };
    assert_eq!(kept.len(), 257);
    assert_eq!(kept.last(), Some(&[1.0, 0.5]));
}

#[test]
fn params_map_to_algorithm_units() {
    assert_eq!(params_for("filter.pixelate.crystallize", &json!({"cellSize": 1})), Some(FilterParams::Crystallize { cell_size: 3.0, seed: 0 }));
    assert_eq!(
        params_for("filter.stylize.traceContour", &json!({"level": 300, "edge": "upper"})),
        Some(FilterParams::TraceContour { level: 255.0, upper: true })
    );
    let Some(FilterParams::IrisBlur { pins }) = params_for("filter.blurGallery.irisBlur", &json!({"pins": [{"x": 0.2, "blur": 30}, {"x": 0.8}]})) else {
        panic!()
    };
    assert_eq!(pins.len(), 2);
    assert_eq!(pins[0].blur, 30.0);
    assert_eq!(pins[1].blur, IrisPin::default().blur);
    let Some(FilterParams::Shear { points, .. }) = params_for("filter.distort.shear", &json!({"points": [[0, 0.1], [1, -0.1]]})) else { panic!() };
    assert_eq!(points, vec![[0.0, 0.1], [1.0, -0.1]]);
    assert!(params_for("filter.nope", &json!({})).is_none());
    assert_eq!(
        params_for("filter.render.relight", &json!({})),
        Some(FilterParams::Relight { angle: 45.0, elevation: 40.0, intensity: 40.0, ambient: 55.0, warmth: 0.0, softness: 25.0 })
    );
}

fn paint_shaded_disc(s: &mut Session, size: i32) {
    s.edit("disc", |doc, active| {
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let cx = size as f32 / 2.0;
        let rad = size as f32 * 0.42;
        for y in 0..size {
            for x in 0..size {
                let dx = x as f32 + 0.5 - cx;
                let dy = y as f32 + 0.5 - cx;
                let d2 = dx * dx + dy * dy;
                let px = if d2 <= rad * rad {
                    let nz = (rad * rad - d2).max(0.0).sqrt() / rad;
                    let sh = 0.22 + 0.78 * nz;
                    [0.55 * sh, 0.55 * sh, 0.55 * sh, 1.0]
                } else {
                    [0.18, 0.18, 0.18, 1.0]
                };
                surf.write_pixel(x, y, &px);
            }
        }
        Ok(())
    })
    .unwrap();
}

fn relight_session(w: i32, h: i32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": w, "height": h})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    paint_shaded_disc(&mut s, w.min(h));
    s
}

#[test]
fn relight_command_exists_and_toggles_with_document() {
    crate::install().unwrap();
    let spec = crate::commands::find("filter.render.relight").expect("registered");
    assert_eq!(spec.menu, &["Filter", "Render"]);
    assert_eq!(spec.label, "Relight…");
    assert!(spec.journal);
    let mut s = crate::session();
    assert!(!s.is_enabled("filter.render.relight"));
    s.execute("file.new", json!({"width": 32, "height": 32})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    assert!(s.is_enabled("filter.render.relight"));
    s.execute("type.create", json!({"x": 8, "y": 16, "text": "Hi", "size": 12})).unwrap();
    assert!(!s.is_enabled("filter.render.relight"));
}

#[test]
fn relight_is_disabled_on_a_pixel_locked_layer() {
    let mut s = relight_session(32, 32);
    assert!(s.is_enabled("filter.render.relight"));
    s.execute("layer.setProps", json!({"locks": {"pixels": true}})).unwrap();
    assert!(!s.is_enabled("filter.render.relight"));
    assert!(s.execute("filter.render.relight", json!({})).is_err());
}

#[test]
fn relight_defaults_change_a_shaded_disc_and_undo() {
    let mut s = relight_session(48, 48);
    let before = {
        let d = s.active().unwrap();
        d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap().read_region(Rect::new(0, 0, 48, 48))
    };
    let depth = s.active().unwrap().history.past_len();
    s.execute("filter.render.relight", json!({})).unwrap();
    let after = {
        let d = s.active().unwrap();
        d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap().read_region(Rect::new(0, 0, 48, 48))
    };
    assert_ne!(after, before);
    assert_eq!(s.active().unwrap().history.past_len(), depth + 1);
    s.execute("edit.undo", json!({})).unwrap();
    let undone = {
        let d = s.active().unwrap();
        d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap().read_region(Rect::new(0, 0, 48, 48))
    };
    assert_eq!(undone, before);
}

#[test]
fn relight_records_a_smart_filter_and_can_be_hidden() {
    let mut s = relight_session(32, 32);
    let before = {
        let d = s.active().unwrap();
        d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap().read_region(Rect::new(0, 0, 32, 32))
    };
    s.execute("filter.convertForSmartFilters", json!({})).unwrap();
    s.execute("filter.render.relight", json!({"angle": 180, "intensity": 70})).unwrap();
    let (is_relight, lit) = {
        let d = s.active().unwrap();
        let layer = d.doc.layer(d.active_layer.unwrap()).unwrap();
        let photocraft_doc::LayerContent::Smart(sm) = &layer.content else { panic!("expected a smart object") };
        let ok = sm.smart_filters.iter().any(|f| f.command == "filter.render.relight");
        (ok, layer.surface().unwrap().read_region(Rect::new(0, 0, 32, 32)))
    };
    assert!(is_relight);
    assert_ne!(lit, before);
    s.execute("layer.smartFilter.setVisible", json!({"index": 0, "visible": false})).unwrap();
    let restored = {
        let d = s.active().unwrap();
        d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap().read_region(Rect::new(0, 0, 32, 32))
    };
    assert_eq!(restored, before);
}

#[test]
fn relight_rejects_bad_params() {
    let mut s = relight_session(16, 16);
    assert!(s.execute("filter.render.relight", json!({"intensity": 999})).is_err());
    assert!(s.execute("filter.render.relight", json!({"elevation": -3})).is_err());
    assert!(s.execute("filter.render.relight", json!({"angle": "east"})).is_err());
    assert!(s.execute("filter.render.relight", json!({"softness": 0})).is_err());
    assert!(s.execute("filter.render.relight", json!(null)).is_err());
}

#[test]
fn relight_honours_the_selection() {
    let mut s = relight_session(48, 32);
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 12, "height": 12})).unwrap();
    let before = pixels(&s);
    s.execute("filter.render.relight", json!({"angle": 180, "intensity": 70})).unwrap();
    let after = pixels(&s);
    let far = (28 * 48 + 40) * 4;
    assert_eq!(after[far..far + 4], before[far..far + 4]);
    assert_ne!(after[..12 * 4], before[..12 * 4]);
}

const CLOUDS: [&str; 2] = ["filter.render.clouds", "filter.render.differenceClouds"];

/// Clouds with no seed, or seed 0, draw a new pattern on every run, as in Photoshop; an explicit
/// seed still draws the same clouds every time (#11338).
#[test]
fn clouds_resolve_seed_zero_to_a_fresh_seed_and_keep_explicit_seeds() {
    for id in CLOUDS {
        let mut seen = Vec::new();
        for p in [json!({}), json!({"seed": 0}), json!({"seed": 0.0}), json!({}), json!({"seed": 0})] {
            let mut p = p;
            resolve_render_seed(id, &mut p);
            let seed = p["seed"].as_u64().unwrap_or_else(|| panic!("{id}: {p}"));
            assert_ne!(seed, 0, "{id}");
            assert!(!seen.contains(&seed), "{id}: seed {seed} drawn twice");
            seen.push(seed);
        }
        for seed in [1, 42, u32::MAX as u64] {
            let mut p = json!({"seed": seed, "foreground": "#ff0000"});
            resolve_render_seed(id, &mut p);
            assert_eq!(p, json!({"seed": seed, "foreground": "#ff0000"}), "{id}");
        }
    }
    // Other seeded filters keep seed 0 as a seed: Photoshop records and replays theirs.
    for id in ["filter.render.fibers", "filter.stylize.diffuse"] {
        let mut p = json!({});
        resolve_render_seed(id, &mut p);
        assert_eq!(p, json!({}), "{id}");
    }
    // Malformed params are left to the schema check.
    let mut p = json!(null);
    resolve_render_seed("filter.render.clouds", &mut p);
    assert_eq!(p, json!(null));
}

/// The menu item, Last Filter (Ctrl+F) and a played action step each draw new clouds, and the
/// journal keeps the step without a seed, so Save Actions still writes Photoshop's empty step.
#[test]
fn clouds_without_a_seed_draw_new_clouds_on_every_run() {
    use crate::actions_cmds::{Action, ActionStep, ActionsExt};
    for id in CLOUDS {
        let mut s = session();
        s.execute(id, json!({})).unwrap();
        let first = pixels(&s);
        assert_eq!(s.journal.last(), Some(&(id.to_string(), json!({}))), "{id}");
        s.execute("filter.lastFilter", json!({})).unwrap();
        let again = pixels(&s);
        assert_ne!(again, first, "{id}: Last Filter repeated the same clouds");
        s.actions_mut().list.push(Action::new("Render", vec![ActionStep::new(id, json!({"seed": 0}))])).unwrap();
        s.execute("actions.play", json!({"action": "Render"})).unwrap();
        let played = pixels(&s);
        s.execute("actions.play", json!({"action": "Render"})).unwrap();
        assert_ne!(pixels(&s), played, "{id}: the action step repeated the same clouds");
        assert_ne!(played, again, "{id}");
    }
}

/// An explicit seed is reproducible: two runs on the same pixels give the same clouds.
#[test]
fn clouds_with_an_explicit_seed_repeat() {
    for id in CLOUDS {
        let mut s = session();
        s.execute(id, json!({"seed": 42})).unwrap();
        let once = pixels(&s);
        s.execute("edit.undo", json!({})).unwrap();
        s.execute(id, json!({"seed": 42})).unwrap();
        assert_eq!(pixels(&s), once, "{id}");
    }
}

/// Rendering Clouds into the colour channels one by one gives each channel its own clouds (the
/// issue's test case), in RGB and CMYK; in Lab, two runs into Lightness differ. (Black and white
/// share Lab's a and b, so clouds drawn between them leave those channels flat either way.)
#[test]
fn clouds_in_each_colour_channel_differ() {
    let read = |s: &Session| {
        let d = s.active().unwrap();
        d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap().read_region(Rect::new(0, 0, 32, 24))
    };
    let plane = |px: &[f32], c: usize, n: usize| px.iter().skip(c).step_by(n).copied().collect::<Vec<f32>>();
    for (mode, channels) in [("rgb", 3), ("cmyk", 4)] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 32, "height": 24, "mode": mode})).unwrap();
        for c in 0..channels {
            s.execute("filter.render.clouds", json!({"target": {"color": c}})).unwrap();
        }
        let px = read(&s);
        let n = px.len() / 32 / 24;
        for c in 1..channels {
            assert_ne!(plane(&px, c - 1, n), plane(&px, c, n), "{mode}: channels {} and {c} got the same clouds", c - 1);
        }
    }
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 32, "height": 24, "mode": "lab"})).unwrap();
    s.execute("filter.render.clouds", json!({"target": {"color": 0}})).unwrap();
    let once = read(&s);
    s.execute("filter.render.clouds", json!({"target": {"color": 0}})).unwrap();
    assert_ne!(read(&s), once, "lab: Lightness got the same clouds twice");
}

/// A smart filter keeps the seed it was drawn with, so re-rendering the object (or saving and
/// reopening it) shows the same clouds.
#[test]
fn clouds_smart_filter_records_the_seed_it_drew() {
    for id in CLOUDS {
        let mut s = session();
        s.execute("filter.convertForSmartFilters", json!({})).unwrap();
        let r = s.execute(id, json!({})).unwrap();
        let drawn = r["filter"]["seed"].as_u64().unwrap();
        assert_ne!(drawn, 0, "{id}");
        let d = s.active().unwrap();
        let photocraft_doc::LayerContent::Smart(sm) = &d.doc.layer(d.active_layer.unwrap()).unwrap().content else { panic!("{id}: not smart") };
        assert_eq!(sm.smart_filters[0].params["seed"].as_u64(), Some(drawn), "{id}");
        assert_eq!(s.journal.last(), Some(&(id.to_string(), json!({}))), "{id}: the step stays random");
    }
}

/// A seed Clouds can't take is refused, not drawn as a fresh seed, and leaves the pixels alone.
#[test]
fn clouds_refuse_seeds_out_of_range() {
    for id in CLOUDS {
        let mut s = session();
        let before = pixels(&s);
        for p in [json!({"seed": -1}), json!({"seed": 4_294_967_296_u64}), json!({"seed": "0"}), json!({"seed": null}), json!({"seed": [0]})] {
            assert!(s.execute(id, p.clone()).is_err(), "{id}: {p}");
        }
        assert_eq!(pixels(&s), before, "{id}");
    }
}

/// Only new ZigZag runs round their inputs. Re-rendering a saved smart filter still reads its fractions (#32476).
#[test]
fn zigzag_runs_and_records_the_whole_values_without_changing_saved_filters() {
    const ID: &str = "filter.distort.zigZag";
    for amount in [12.5_f64, -12.5] {
        let fractional = json!({"amount": amount, "ridges": 2.5});
        let whole = json!({"amount": amount.round(), "ridges": 3});
        let mut actual = session();
        let mut expected = session();
        actual.execute(ID, fractional.clone()).unwrap();
        expected.execute(ID, whole.clone()).unwrap();
        assert_eq!(pixels(&actual), pixels(&expected));
        let (_, recorded) = crate::filters::last_filter(&actual).unwrap();
        for key in ["amount", "ridges"] {
            assert_eq!(recorded[key].as_f64(), whole[key].as_f64());
        }
        let Some(FilterParams::ZigZag { amount: saved, ridges, .. }) = params_for(ID, &fractional) else { panic!("saved ZigZag") };
        assert_eq!((saved, ridges), (amount as f32, 2.5));
    }
}
