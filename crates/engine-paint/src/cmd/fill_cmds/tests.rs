use super::*;
use serde_json::json;

fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 30, "background": "transparent"})).unwrap();
    s
}

fn px(s: &Session, x: i32, y: i32) -> [f32; 4] {
    let st = s.active().unwrap();
    let l = st.doc.layer(st.active_layer.unwrap()).unwrap();
    l.surface().unwrap().rgba(x, y)
}

fn close(a: [f32; 4], b: [f32; 4]) -> bool {
    a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1.5 / 255.0)
}

#[test]
fn partial_cmyk_fill_blends_native_inks_and_alpha() {
    let inks = [0.6_f32, 0.4, 0.4, 1.0];
    let initial = [0.1_f32, 0.2, 0.3, 0.0];
    for depth in [8, 16, 32] {
        for alpha in [0.0_f32, 0.5, 1.0] {
            for preserve in [false, true] {
                let mut s = crate::session();
                s.execute("file.new", json!({"width": 4, "height": 4, "mode": "cmyk", "depth": depth, "background": "transparent"})).unwrap();
                s.edit("seed", |doc, _| {
                    let surf = doc.layers[0].surface_mut().unwrap();
                    surf.write_pixel(1, 1, &[initial[0], initial[1], initial[2], initial[3], alpha]);
                    let mut selection = Surface::new(photocraft_color::PixelFormat::GRAY8);
                    selection.write_pixel(1, 1, &[0.5]);
                    doc.selection = Some(selection);
                    Ok(())
                })
                .unwrap();
                let before = s.active().unwrap().doc.layers[0].surface().unwrap().read_region(Rect::new(1, 1, 2, 2));
                s.execute(CMD, json!({"contents": "color", "color": [0.0, 0.0, 0.0], "colorCmyk": inks, "opacity": 50, "preserveTransparency": preserve}))
                    .unwrap();
                let got = s.active().unwrap().doc.layers[0].surface().unwrap().read_region(Rect::new(1, 1, 2, 2));
                let coverage = (128.0_f32 / 255.0) * 0.5;
                let out_alpha = coverage + before[4] * (1.0 - coverage);
                let weight = if preserve { coverage } else { coverage / out_alpha };
                let tolerance = if depth == 8 { 0.005 } else { 0.0001 };
                for i in 0..4 {
                    let expected = before[i] * (1.0 - weight) + inks[i] * weight;
                    // Preserving fully transparent pixels leaves them untouched.
                    if !preserve || before[4] > 0.0 {
                        assert!((got[i] - expected).abs() < tolerance, "depth {depth}, alpha {alpha}, preserve {preserve}: {got:?}");
                    }
                }
                assert!((got[4] - if preserve { before[4] } else { out_alpha }).abs() < tolerance);
                assert!(s.undo());
                assert_eq!(s.active().unwrap().doc.layers[0].surface().unwrap().read_region(Rect::new(1, 1, 2, 2)), before);
            }
        }
    }
}

#[test]
fn history_fill_reads_only_the_selection_inside_the_canvas() {
    let mut s = session();
    s.edit("selection", |doc, _| {
        let mut selection = Surface::new(photocraft_color::PixelFormat::GRAY8);
        selection.write_pixel(-2_000_000_000, -2_000_000_000, &[1.0]);
        selection.write_pixel(4, 4, &[1.0]);
        doc.selection = Some(selection);
        Ok(())
    })
    .unwrap();
    // Reading the full sparse selection rectangle overflows the allocation size;
    // only its intersection with this small canvas is meaningful to Fill.
    s.execute(CMD, json!({"contents": "history"})).unwrap();
    assert!(s.undo());
    assert!(s.active().unwrap().doc.selection.as_ref().unwrap().sample_channel(4, 4, 0) > 0.0);
}

#[test]
fn every_constant_contents() {
    let mut s = session();
    s.execute("tools.setColors", json!({"foreground": [1.0, 0.0, 0.0, 1.0], "background": [0.0, 0.0, 1.0, 1.0]})).unwrap();
    for (c, want) in [
        ("foreground", [1.0, 0.0, 0.0, 1.0]),
        ("background", [0.0, 0.0, 1.0, 1.0]),
        ("black", [0.0, 0.0, 0.0, 1.0]),
        ("gray", [128.0 / 255.0, 128.0 / 255.0, 128.0 / 255.0, 1.0]),
        ("white", [1.0; 4]),
    ] {
        s.execute(CMD, json!({"contents": c})).unwrap();
        assert!(close(px(&s, 5, 5), want), "{c}: {:?}", px(&s, 5, 5));
    }
    s.execute(CMD, json!({"contents": "color", "color": "#00ff00"})).unwrap();
    assert!(close(px(&s, 5, 5), [0.0, 1.0, 0.0, 1.0]));
    // The old form: a colour, or the foreground.
    s.execute(CMD, json!({"color": "#ffff00"})).unwrap();
    assert!(close(px(&s, 5, 5), [1.0, 1.0, 0.0, 1.0]));
}

#[test]
fn opacity_mode_and_preserve_transparency() {
    let mut s = session();
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 20, "height": 30})).unwrap();
    s.execute(CMD, json!({"contents": "white"})).unwrap();
    s.execute("select.deselect", json!({})).unwrap();
    // Preserve Transparency: the empty right half stays empty.
    s.execute(CMD, json!({"contents": "black", "opacity": 50, "preserveTransparency": true})).unwrap();
    assert!(close(px(&s, 5, 5), [0.5, 0.5, 0.5, 1.0]), "{:?}", px(&s, 5, 5));
    assert_eq!(px(&s, 30, 5)[3], 0.0);
    // Multiply with white leaves the grey.
    s.execute(CMD, json!({"contents": "white", "mode": "multiply", "preserveTransparency": true})).unwrap();
    assert!(close(px(&s, 5, 5), [0.5, 0.5, 0.5, 1.0]));
    // Without it, the transparent half is filled.
    s.execute(CMD, json!({"contents": "white", "opacity": 100})).unwrap();
    assert_eq!(px(&s, 30, 5), [1.0; 4]);
    // Dissolve paints whole pixels only.
    s.execute(CMD, json!({"contents": "black", "mode": "dissolve", "opacity": 50})).unwrap();
    let st = s.active().unwrap();
    let surf = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap();
    let blacks = (0..40).flat_map(|x| (0..30).map(move |y| (x, y))).filter(|&(x, y)| surf.rgba(x, y)[0] < 0.01).count();
    assert!(blacks > 300 && blacks < 900, "{blacks}");
    assert!((0..40).all(|x| {
        let v = surf.rgba(x, 3)[0];
        v.is_finite() && !(0.01..=0.99).contains(&v)
    }));
}

#[test]
fn opaque_dissolve_fill_covers_the_largest_noise_sample_at_every_depth() {
    // (8, 246) hashes to the largest noise sample: it must still be below full coverage.
    for depth in [8, 16, 32] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 9, "height": 247, "depth": depth, "background": "transparent"})).unwrap();
        s.execute(CMD, json!({"contents": "white", "mode": "dissolve", "opacity": 0})).unwrap();
        assert_eq!(px(&s, 8, 246)[3], 0.0, "{depth}-bit zero-opacity fill");

        s.execute(CMD, json!({"contents": "white", "mode": "dissolve", "opacity": 100})).unwrap();
        assert_eq!(px(&s, 8, 246), [1.0; 4], "{depth}-bit opaque fill at the largest noise sample");
        assert_eq!(px(&s, 0, 0), [1.0; 4], "{depth}-bit opaque fill at an ordinary sample");
        assert!(s.undo());
        assert_eq!(px(&s, 8, 246)[3], 0.0, "{depth}-bit undo");
        assert!(s.redo());
        assert_eq!(px(&s, 8, 246), [1.0; 4], "{depth}-bit redo");
    }
}

#[test]
fn preserve_transparency_blends_source_atop_on_semi_transparent_pixels() {
    // White at 50%, then black at 50% keeping alpha: Photoshop gives (127,127,127,128), the
    // colour moved halfway, at every depth and in non-Normal modes too (#5783).
    for depth in [8, 16, 32] {
        for mode in ["normal", "multiply"] {
            let mut s = crate::session();
            s.execute("file.new", json!({"width": 8, "height": 8, "depth": depth, "background": "transparent"})).unwrap();
            s.execute(CMD, json!({"contents": "white", "opacity": 50})).unwrap();
            s.execute(CMD, json!({"contents": "black", "opacity": 50, "mode": mode, "preserveTransparency": true})).unwrap();
            assert!(close(px(&s, 3, 3), [0.5, 0.5, 0.5, 0.5]), "{depth} {mode} {:?}", px(&s, 3, 3));
        }
    }
}

#[test]
fn history_pattern_and_content_aware() {
    let mut s = session();
    s.execute(CMD, json!({"contents": "white"})).unwrap();
    s.execute(CMD, json!({"contents": "black"})).unwrap();
    // History: back to state 1 (after the white fill).
    s.execute(CMD, json!({"contents": "history", "state": 1})).unwrap();
    assert_eq!(px(&s, 5, 5), [1.0; 4]);
    // The default source is the open snapshot, the document as opened (the empty layer; #12845).
    s.execute(CMD, json!({"contents": "history"})).unwrap();
    assert_eq!(px(&s, 5, 5)[3], 0.0);
    assert!(s.execute(CMD, json!({"contents": "history", "state": 999})).is_err());
    let r = s.execute(CMD, json!({"contents": "pattern", "pattern": "Diagonal Lines"})).unwrap();
    assert!(r["pattern"].is_string());
    assert!(px(&s, 5, 5)[3] > 0.0);
    // Content-Aware fills the hole from what is around it.
    s.execute(CMD, json!({"contents": "color", "color": "#336699"})).unwrap();
    s.execute("select.rect", json!({"x": 15, "y": 10, "width": 6, "height": 6})).unwrap();
    s.execute(CMD, json!({"contents": "white"})).unwrap();
    s.execute(CMD, json!({"contents": "contentAware", "colorAdaptation": false})).unwrap();
    assert!(close(px(&s, 17, 12), [0x33 as f32 / 255.0, 0x66 as f32 / 255.0, 0x99 as f32 / 255.0, 1.0]), "{:?}", px(&s, 17, 12));
}

#[test]
fn content_aware_fill_rejects_an_all_transparent_sampling_area() {
    let mut s = session();
    s.execute("select.rect", json!({"x": 15, "y": 10, "width": 6, "height": 6})).unwrap();

    let error = s.execute(CMD, json!({"contents": "contentAware", "colorAdaptation": false})).unwrap_err().to_string();
    assert!(error.contains("needs pixels outside the area to fill to sample from"), "{error}");
}

#[test]
fn content_aware_fill_with_one_opaque_sample_uses_it_in_the_fallback() {
    let mut s = session();
    s.edit("seed", |doc, active| {
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        surf.write_pixel(14, 12, &[1.0, 0.0, 0.0, 1.0]);
        Ok(())
    })
    .unwrap();
    s.execute("select.rect", json!({"x": 15, "y": 10, "width": 6, "height": 6})).unwrap();
    s.execute(CMD, json!({"contents": "contentAware", "colorAdaptation": true})).unwrap();
    assert_eq!(px(&s, 17, 12), [1.0, 0.0, 0.0, 1.0]);
}

#[test]
fn content_aware_fill_keeps_unmeasured_sixteen_bit_fallback() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 3, "height": 3, "depth": 16, "background": "transparent"})).unwrap();
    s.edit("seed", |doc, active| {
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        surf.write_pixel(0, 0, &[1.0, 0.0, 0.0, 1.0]);
        Ok(())
    })
    .unwrap();
    s.execute("select.rect", json!({"x": 1, "y": 1, "width": 1, "height": 1})).unwrap();
    s.execute(CMD, json!({"contents": "contentAware", "colorAdaptation": true})).unwrap();
    assert_eq!(px(&s, 1, 1), [0.0; 4]);
}

#[test]
fn content_aware_fill_on_mixed_transparency_uses_opaque_surroundings() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 400, "height": 300, "background": "transparent"})).unwrap();
    s.edit("seed", |doc, active| {
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        surf.fill_rect(Rect::new(0, 0, 200, 150), &[1.0, 0.0, 0.0, 1.0]);
        surf.fill_rect(Rect::new(200, 0, 400, 150), &[0.0, 128.0 / 255.0, 1.0, 128.0 / 255.0]);
        Ok(())
    })
    .unwrap();
    s.execute("select.rect", json!({"x": 120, "y": 60, "width": 160, "height": 180})).unwrap();
    s.execute(CMD, json!({"contents": "contentAware", "colorAdaptation": true})).unwrap();
    let mut min_red = 1.0_f32;
    let mut max_other = 0.0_f32;
    let mut min_alpha = 1.0_f32;
    for y in 60..240 {
        for x in 120..280 {
            let got = px(&s, x, y);
            min_red = min_red.min(got[0]);
            max_other = max_other.max(got[1]).max(got[2]);
            min_alpha = min_alpha.min(got[3]);
        }
    }
    assert!(min_red >= 245.0 / 255.0 && max_other <= 10.0 / 255.0 && min_alpha > 0.99, "min red {min_red}, max other {max_other}, min alpha {min_alpha}");
    for y in 60..150 {
        for x in 120..200 {
            let got = px(&s, x, y);
            assert_eq!(got, [1.0, 0.0, 0.0, 1.0], "({x},{y})");
        }
    }
    assert_eq!(px(&s, 100, 100), [1.0, 0.0, 0.0, 1.0]);
    assert_eq!(px(&s, 300, 100), [0.0, 128.0 / 255.0, 1.0, 128.0 / 255.0]);
    assert_eq!(px(&s, 300, 200), [0.0; 4]);
}

/// Whether the active layer has its pixels locked.
fn pixel_lock(s: &Session) -> bool {
    let st = s.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().locks.pixels
}

#[test]
fn history_fill_reads_a_source_when_its_pixels_were_locked() {
    // Given a white layer locked in history state 1, then unlocked and filled red.
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 16, "background": "white"})).unwrap();
    // Set the locks directly: the Lock Layers dialog preserves the Background's locks (#30758).
    s.execute("layer.setProps", json!({"locks": {"pixels": true}})).unwrap();
    assert!(pixel_lock(&s));
    s.execute("layer.setProps", json!({"locks": {"pixels": false}})).unwrap();
    assert!(!pixel_lock(&s));
    s.execute(CMD, json!({"color": "#ff0000"})).unwrap();

    // When Fill reads the locked historical pixels.
    let result = s.execute(CMD, json!({"contents": "history", "state": 1}));

    // Then it restores white; the historical lock limits edits, not reads.
    assert!(result.is_ok(), "{result:?}");
    assert!(close(px(&s, 8, 8), [1.0; 4]), "{:?}", px(&s, 8, 8));
}

#[test]
fn history_fill_refuses_a_locked_destination_when_source_is_unlocked() {
    // Given an unlocked white source and a red, currently locked destination.
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 16, "background": "white"})).unwrap();
    s.execute(CMD, json!({"color": "#ff0000"})).unwrap();
    s.execute("layer.setProps", json!({"locks": {"pixels": true}})).unwrap();
    assert!(pixel_lock(&s));

    // When Fill reads the unlocked source and attempts to write to the locked destination.
    let result = s.execute(CMD, json!({"contents": "history", "state": 0}));

    // Then the destination lock still rejects the edit and preserves red pixels.
    assert!(result.is_err());
    assert!(close(px(&s, 8, 8), [1.0, 0.0, 0.0, 1.0]), "{:?}", px(&s, 8, 8));
}

/// `cargo test -p photocraft-engine --release --lib fill_cmds::tests::timing_24mp -- --ignored --nocapture`
#[test]
#[ignore]
fn timing_24mp() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 6000, "height": 4000, "background": "white"})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute(CMD, json!({"contents": "white"})).unwrap();
    let time = |s: &mut Session, label: &str, p: Value| {
        let mut v = Vec::new();
        for i in 0..5 {
            let mut p = p.clone();
            if p.get("contents").is_none() {
                p["color"] = json!(if i % 2 == 0 { "#336699" } else { "#996633" });
            }
            let t = std::time::Instant::now();
            s.execute(CMD, p).unwrap();
            v.push(t.elapsed().as_secs_f64() * 1000.0);
        }
        v.sort_by(f64::total_cmp);
        println!("{label:<48} median {:>8.1} ms  min {:>8.1} ms", v[2], v[0]);
    };
    time(&mut s, "colour, no selection", json!({}));
    time(&mut s, "colour, preserve transparency", json!({"preserveTransparency": true}));
    time(&mut s, "colour 50% multiply", json!({"opacity": 50, "mode": "multiply"}));
    s.execute("select.rect", json!({"x": 100, "y": 100, "width": 5000, "height": 3000})).unwrap();
    time(&mut s, "colour, 15 MP rectangle selection", json!({}));
}

#[test]
fn bad_params_are_errors() {
    let mut s = session();
    for p in [
        json!({"contents": "plaid"}),
        json!({"contents": 3}),
        json!({"mode": "sideways"}),
        json!({"mode": "passThrough"}),
        json!({"opacity": "lots"}),
        json!({"preserveTransparency": "yes"}),
        json!({"contents": "contentAware"}),
        json!({"contents": "pattern", "pattern": "no such pattern"}),
        json!({"contents": "history", "state": -1}),
        json!({"contents": "contentAware", "colorAdaptation": 1}),
    ] {
        assert!(s.execute(CMD, p.clone()).is_err(), "{p}");
    }
    // Everything selected leaves nothing to sample from.
    s.execute("select.all", json!({})).unwrap();
    assert!(s.execute(CMD, json!({"contents": "contentAware"})).is_err());
    // Out-of-range opacity is clamped.
    s.execute(CMD, json!({"contents": "white", "opacity": 1e300})).unwrap();
}

/// A session whose canvas is `size` and whose selection is the given (sparse) rectangles, as
/// a loaded `.pcraft` can declare (#963): the canvas size is not capped on load and the
/// selection tiles can lie far apart. Nothing here allocates more than a few tiles.
fn huge_selection(size: (u32, u32), rects: &[Rect]) -> Session {
    let mut s = session();
    s.execute(CMD, json!({"contents": "color", "color": "#336699"})).unwrap();
    let st = s.active_mut().unwrap();
    let doc = std::sync::Arc::make_mut(st.doc_mut());
    doc.size = photocraft_geom::Size::new(size.0, size.1);
    let mut sel = Surface::new(photocraft_color::PixelFormat::GRAY8);
    for r in rects {
        sel.fill_rect(*r, &[1.0]);
    }
    doc.selection = Some(sel);
    s
}

/// Content-Aware fill on a selection whose extent overflows the sampling-window arithmetic
/// (#963) returns the size error and leaves the document and history untouched.
#[test]
fn content_aware_huge_extent_is_an_error() {
    // Largest extent whose `ext * 3` still fits in u32.
    const EDGE: i32 = (u32::MAX / 3) as i32;
    let max = i32::MAX;
    let cases: [(&str, (u32, u32), Vec<Rect>); 7] = [
        // The issue's repro: a second selection tile 5 600 000 tiles to the right.
        ("issue repro", (2_000_000_000, 2_000_000_000), vec![Rect::new(0, 0, 8, 8), Rect::new(5_600_000 * TILE_SIZE, 0, 5_600_000 * TILE_SIZE + 8, 8)]),
        ("wide, just above", (2_000_000_000, 2_000_000_000), vec![Rect::new(0, 0, 1, 1), Rect::new(EDGE, 0, EDGE + 1, 1)]),
        ("tall, just above", (2_000_000_000, 2_000_000_000), vec![Rect::new(0, 0, 1, 1), Rect::new(0, EDGE, 1, EDGE + 1)]),
        ("wide, just below", (2_000_000_000, 2_000_000_000), vec![Rect::new(0, 0, 1, 1), Rect::new(EDGE - 1, 0, EDGE, 1)]),
        ("tall, just below", (2_000_000_000, 2_000_000_000), vec![Rect::new(0, 0, 1, 1), Rect::new(0, EDGE - 1, 1, EDGE)]),
        // The largest canvas a Rect can hold, selected corner to corner, plus a piece off the
        // canvas at the most negative coordinate.
        (
            "extreme coordinates",
            (max as u32, max as u32),
            vec![Rect::new(i32::MIN, i32::MIN, i32::MIN + 1, i32::MIN + 1), Rect::new(0, 0, 1, 1), Rect::new(max - 2, max - 2, max - 1, max - 1)],
        ),
        // A canvas wider than a Rect can hold is treated as empty, never as a panic.
        ("canvas beyond i32", (u32::MAX, u32::MAX), vec![Rect::new(0, 0, 1, 1), Rect::new(max - 2, 0, max - 1, 1)]),
    ];
    for (name, size, rects) in cases {
        let mut s = huge_selection(size, &rects);
        let before = s.active().unwrap().doc.clone();
        let past = s.active().unwrap().history.past_len();
        let r = s.execute(CMD, json!({"contents": "contentAware", "colorAdaptation": false}));
        let err = r.expect_err(name).to_string();
        assert!(!err.contains("internal error"), "{name}: {err}");
        if name != "canvas beyond i32" {
            assert!(err.contains("too large for Content-Aware fill"), "{name}: {err}");
        }
        let st = s.active().unwrap();
        assert!(std::sync::Arc::ptr_eq(&before, &st.doc), "{name}: the document changed");
        assert_eq!(st.history.past_len(), past, "{name}: a history step was recorded");
        assert!(close(px(&s, 5, 5), [0x33 as f32 / 255.0, 0x66 as f32 / 255.0, 0x99 as f32 / 255.0, 1.0]), "{name}");
    }
    // Control: an ordinary selection still fills from its surroundings.
    let mut s = huge_selection((40, 30), &[Rect::new(15, 10, 21, 16)]);
    s.execute(CMD, json!({"contents": "white"})).unwrap();
    s.execute(CMD, json!({"contents": "contentAware", "colorAdaptation": false})).unwrap();
    assert!(close(px(&s, 17, 12), [0x33 as f32 / 255.0, 0x66 as f32 / 255.0, 0x99 as f32 / 255.0, 1.0]), "{:?}", px(&s, 17, 12));
}

/// A Stroke, Fill or Clear inside a selection keeps the tiles the selection doesn't reach as
/// they were (shared with the history), instead of storing a copy of each (#4517).
#[test]
fn unselected_tiles_stay_shared() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 1024, "height": 1024, "background": "white"})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("edit.fill", json!({"color": "#336699"})).unwrap();
    let id = s.active().unwrap().active_layer.unwrap();
    let surf = |s: &Session| s.active().unwrap().doc.layer(id).unwrap().surface().unwrap().clone();
    for (cmd, params) in
        [("edit.fill", json!({"color": "#ff0000"})), ("edit.stroke", json!({"width": 4, "color": "#00ff00", "location": "inside"})), ("edit.clear", json!({}))]
    {
        // Two small selections in opposite corners (256 px tiles): the selection's bounds
        // span every tile, but only the two corner tiles have anything selected.
        s.execute("select.rect", json!({"x": 20, "y": 20, "width": 100, "height": 100})).unwrap();
        s.execute("select.rect", json!({"x": 900, "y": 900, "width": 100, "height": 100, "mode": "add"})).unwrap();
        let before = surf(&s);
        s.execute(cmd, params).unwrap();
        let after = surf(&s);
        let corners = [photocraft_geom::Rect::new(0, 0, 256, 256), photocraft_geom::Rect::new(768, 768, 1024, 1024)];
        let mut kept = 0;
        for (c, t) in before.tiles() {
            if corners.iter().all(|r| c.rect().intersect(r).is_empty()) {
                assert!(after.tile(*c).is_some_and(|a| std::sync::Arc::ptr_eq(a, t)), "{cmd}: unselected tile {c:?} was copied");
                kept += 1;
            }
        }
        assert_eq!(kept, 14, "{cmd}: the 14 tiles between the corners");
        for r in corners {
            assert_ne!(before.read_region(r), after.read_region(r), "{cmd} changed the selected corner {r:?}");
        }
        s.execute("select.deselect", json!({})).unwrap();
    }
}

/// A surface of `fmt` whose every sample over `r` differs from its neighbours' (deterministic).
fn noise(fmt: photocraft_color::PixelFormat, r: Rect, seed: u32) -> Surface {
    let n = fmt.channels();
    let mut px = Vec::with_capacity(r.width() as usize * r.height() as usize * n);
    for y in r.y0..r.y1 {
        for x in r.x0..r.x1 {
            for c in 0..n as u32 {
                let h = (x as u32).wrapping_mul(73_856_093) ^ (y as u32).wrapping_mul(19_349_663) ^ (c + seed).wrapping_mul(83_492_791);
                px.push((h % 1001) as f32 / 1000.0);
            }
        }
    }
    let mut s = Surface::new(fmt);
    s.write_region(r, &px);
    s
}

/// #9332: Fill › History reads the history state a tile at a time, with the same result as
/// reading the whole selected area first, at each depth, through a soft selection, in a blend
/// mode at part opacity.
#[test]
fn history_fill_per_tile_matches_the_area_buffer() {
    for depth in [8, 16, 32] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 700, "height": 520, "depth": depth, "background": "white"})).unwrap();
        s.execute("layer.new.layer", json!({})).unwrap();
        let id = s.active().unwrap().active_layer.unwrap();
        let fmt = s.active().unwrap().doc.layer(id).unwrap().surface().unwrap().format();
        s.edit("noise", |doc, _| {
            *doc.layer_mut(id).unwrap().surface_mut().unwrap() = noise(fmt, Rect::new(0, 0, 700, 520), 4);
            Ok(())
        })
        .unwrap();
        let state = s.active().unwrap().history.past_len();
        s.execute(CMD, json!({"color": "#c04020"})).unwrap();
        s.execute("select.rect", json!({"x": 41, "y": 19, "width": 590, "height": 470, "ellipse": true, "feather": 12})).unwrap();
        let st = s.active().unwrap();
        let sel = st.doc.selection.clone().unwrap();
        let area = sel.content_bounds().intersect(&st.doc.bounds());
        let source = crate::history_source::paint_source(st, &json!({"state": state}), CMD).unwrap();
        let mut px = vec![[0.0f32; 4]; area.width() as usize * area.height() as usize];
        source.layer(id).unwrap().surface().unwrap().read_rgba_into(area, &mut px);
        let mut expected = st.doc.layer(id).unwrap().surface().unwrap().clone();
        let b = Blend { mode: BlendMode::Multiply, opacity: 0.6, keep_alpha: false, restore: true, threshold: false, mask_target: false, opacity_steps: false };
        blend_into(&mut expected, area, &Source::Pixels(area, px), Some(&sel), b).unwrap();

        s.execute(CMD, json!({"contents": "history", "state": state, "mode": "multiply", "opacity": 60})).unwrap();
        let got = s.active().unwrap().doc.layer(id).unwrap().surface().unwrap().clone();
        let all = Rect::new(0, 0, 700, 520);
        assert_eq!(got.read_region(all), expected.read_region(all), "{depth}-bit");
    }
}

#[test]
fn injected_fill_result_reservation_failure_keeps_pixels_and_history() {
    let mut s = session();
    let st = s.active().unwrap();
    let id = st.active_layer.unwrap();
    let before = st.doc.layer(id).unwrap().surface().unwrap().clone();
    let revision = st.revision;
    let history_len = st.history.past_len();

    crate::allocation::fail_next_for_test();
    let result = s.execute("edit.fill", json!({"color": "#00ff00"}));

    assert!(result.as_ref().is_err_and(|e| e.to_string().contains("not enough memory for blending pixels")));
    let st = s.active().unwrap();
    assert_eq!(st.doc.layer(id).unwrap().surface(), Some(&before));
    assert_eq!(st.revision, revision);
    assert_eq!(st.history.past_len(), history_len);
}

/// With no selection a pattern fill covers the layer's pixels off the canvas too, rendered in one
/// buffer: a layer reaching far past the canvas is refused with a reason instead of aborting the
/// app on the allocation, and the layer is left as it was.
#[test]
fn a_pattern_fill_too_large_to_render_is_refused() {
    let mut s = session();
    let far = 1_000_000_000;
    s.edit("seed", |doc, _| {
        let surf = doc.layers[0].surface_mut().unwrap();
        surf.write_pixel(-far, -far, &[1.0, 0.0, 0.0, 1.0]);
        surf.write_pixel(far, far, &[1.0, 0.0, 0.0, 1.0]);
        Ok(())
    })
    .unwrap();
    let e = s.execute(CMD, json!({"contents": "pattern", "pattern": "Diagonal Lines"})).unwrap_err();
    assert!(e.to_string().contains("working memory"), "{e}");
    assert_eq!(px(&s, 0, 0), [0.0; 4]);
}

/// The layer of #22563: 20,000 x 20,000 px of content (6.4 GB rendered) is under the dense budget
/// of other commands but too much for the one buffer a pattern fill renders into.
#[test]
fn a_pattern_fill_over_the_render_budget_is_refused_below_the_dense_budget() {
    let mut s = session();
    s.edit("seed", |doc, _| {
        let surf = doc.layers[0].surface_mut().unwrap();
        surf.write_pixel(0, 0, &[1.0, 0.0, 0.0, 1.0]);
        surf.write_pixel(19_999, 19_999, &[1.0, 0.0, 0.0, 1.0]);
        Ok(())
    })
    .unwrap();
    for p in [json!({"contents": "pattern", "pattern": "Diagonal Lines"}), json!({"contents": "pattern", "pattern": "Diagonal Lines", "script": "brickFill"})] {
        let e = s.execute(CMD, p).unwrap_err();
        assert!(e.to_string().contains("working memory"), "{e}");
    }
    assert_eq!(px(&s, 0, 0), [1.0, 0.0, 0.0, 1.0]);
}

/// On wasm32 the dense budget is 2 GiB and one allocation holds 2 GiB - 1: a pattern area the 4 GiB
/// render budget admits there (16384 x 12288 px, 3 GiB) would abort in the render's allocation
/// instead of being refused.
#[test]
fn the_pattern_render_budget_fits_one_allocation_of_the_target() {
    use photocraft_io::memory::{MAX_SINGLE_ALLOCATION, WASM_MAX_SINGLE_ALLOCATION};
    assert_eq!(pattern_render_limit(2 << 30, WASM_MAX_SINGLE_ALLOCATION), WASM_MAX_SINGLE_ALLOCATION);
    assert_eq!(pattern_render_limit(8 << 30, i64::MAX as u64), 4 << 30);
    assert!(MAX_PATTERN_RENDER_BYTES <= MAX_SINGLE_ALLOCATION.min(crate::allocation::MAX_DENSE_BYTES));
}

/// A pattern fill refused over its render budget while a piece floats leaves the piece floating:
/// the drop that runs before the fill goes back with the refusal, which says the document was not
/// changed, instead of leaving the moved pixels and a Move step behind it.
#[test]
fn a_refused_pattern_fill_leaves_a_floating_piece_floating() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 20_000, "height": 20_000, "background": "transparent"})).unwrap();
    s.edit("seed", |doc, _| {
        let surf = doc.layers[0].surface_mut().unwrap();
        surf.write_pixel(10, 10, &[1.0, 0.0, 0.0, 1.0]);
        surf.write_pixel(19_980, 19_980, &[1.0, 0.0, 0.0, 1.0]);
        Ok(())
    })
    .unwrap();
    s.execute("select.rect", json!({"x": 8, "y": 8, "width": 4, "height": 4})).unwrap();
    s.execute("select.rect", json!({"x": 19_978, "y": 19_978, "width": 4, "height": 4, "mode": "add"})).unwrap();
    s.execute("select.float", json!({"dx": 1, "dy": 0})).unwrap();
    let st = s.active().unwrap();
    assert!(st.floating.is_some(), "the piece floats");
    let (doc, selection, history) = (st.doc.clone(), st.doc.selection.clone(), st.history.past_len());
    let e = s.execute(CMD, json!({"contents": "pattern", "pattern": "Diagonal Lines"})).unwrap_err();
    assert!(e.to_string().contains("the document was not changed"), "{e}");
    let st = s.active().unwrap();
    assert!(st.floating.is_some(), "the piece still floats");
    assert!(std::sync::Arc::ptr_eq(&st.doc, &doc), "the document is unchanged");
    assert_eq!(st.doc.selection, selection);
    assert_eq!(st.history.past_len(), history, "no Move step");
}
