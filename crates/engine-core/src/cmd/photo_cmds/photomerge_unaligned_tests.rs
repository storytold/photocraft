//! #14095: when images cannot be aligned, Photomerge warns "Some images could not be automatically aligned" and still
//! builds the result with every source as a layer. With none aligned it uses the unaligned layout: the canvas as wide
//! as the sources side by side with a 10 px gap between each two, as tall as the tallest, every layer at 0,0. With some
//! aligned, the ones that failed still get a layer. The result keeps listing the failed images in `failed`.

#![cfg(not(target_arch = "wasm32"))]

use super::*;

/// An RGB document `name` of `w`x`h` cut at `x0` from a `sw`-wide image `sc`.
fn tile(name: &str, sc: &[[f32; 4]], sw: usize, x0: usize, w: usize, h: usize) -> Document {
    let mut d = Document::new(name, Size::new(w as u32, h as u32), ColorMode::Rgb, SampleType::U8);
    let fmt = d.pixel_format();
    let n = fmt.channels();
    let mut data = vec![0.0f32; w * h * n];
    for (i, o) in data.chunks_exact_mut(n).enumerate() {
        photocraft_raster::from_rgba_into(&fmt, sc[(i / w) * sw + x0 + i % w], o);
    }
    let mut surf = Surface::new(fmt);
    surf.write_region(Rect::new(0, 0, w as i32, h as i32), &data);
    d.layers.push(Layer::new("Background", LayerContent::Raster(surf)));
    d
}

/// A deterministic pseudo-random sequence in 0..1.
fn rng(seed: u64) -> impl FnMut() -> f32 {
    let mut z = seed;
    move || {
        z = z.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((z >> 33) as f64 / (1u64 << 31) as f64) as f32
    }
}

/// A textured scene: a gradient with scattered squares, so overlapping cuts of it align.
fn scene(w: usize, h: usize) -> Vec<[f32; 4]> {
    let mut rnd = rng(7);
    let mut px: Vec<[f32; 4]> = (0..w * h).map(|i| [0.3 + 0.2 * (i % w) as f32 / w as f32, 0.35, 0.4, 1.0]).collect();
    for _ in 0..(w * h / 600) {
        let (cx, cy, r) = ((rnd() * w as f32) as usize, (rnd() * h as f32) as usize, 2 + (rnd() * 8.0) as usize);
        let col = [rnd(), rnd(), rnd(), 1.0];
        for y in cy.saturating_sub(r)..(cy + r).min(h) {
            for x in cx.saturating_sub(r)..(cx + r).min(w) {
                px[y * w + x] = col;
            }
        }
    }
    px
}

/// Per-pixel noise that matches nothing.
fn noise(w: usize, h: usize, seed: u64) -> Vec<[f32; 4]> {
    let mut rnd = rng(seed);
    (0..w * h).map(|_| [rnd(), rnd(), rnd(), 1.0]).collect()
}

/// A session with `docs` open.
fn session(docs: Vec<Document>) -> Session {
    let mut s = crate::session();
    for d in docs {
        s.add_document(d, None);
    }
    s
}

/// The result document's layers, top first: (name, pixel at 0,0 of the layer's surface).
fn layers(s: &Session) -> Vec<(String, [f32; 4])> {
    let doc = &s.active().unwrap().doc;
    doc.layers
        .iter()
        .rev()
        .map(|l| {
            let LayerContent::Raster(px) = &l.content else { panic!("{} is a pixel layer", l.name) };
            (l.name.clone(), px.rgba(0, 0))
        })
        .collect()
}

fn near(a: [f32; 4], b: [f32; 4]) -> bool {
    a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1.0 / 255.0 + 1e-6)
}

#[test]
fn with_no_image_aligned_the_merge_uses_the_unaligned_layout_and_warns() {
    let (a, b) = (noise(300, 300, 11), noise(300, 300, 23));
    for blend in [false, true] {
        let mut s = session(vec![tile("t1", &a, 300, 0, 300, 300), tile("far", &b, 300, 0, 300, 300)]);
        let r = s.execute("file.automate.photomerge", json!({"useOpenDocuments": true, "blend": blend})).unwrap();
        assert_eq!(r["warning"], json!(PHOTOMERGE_UNALIGNED), "{r}");
        assert_eq!((r["width"].as_u64(), r["height"].as_u64()), (Some(610), Some(300)), "300 + 300 + 10, the tallest: {r}");
        let mut failed: Vec<&str> = r["failed"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
        failed.sort_unstable();
        assert_eq!(failed, ["far", "t1"]);
        let doc = &s.active().unwrap().doc;
        assert_eq!((doc.size.width, doc.size.height), (610, 300));
        let got = layers(&s);
        assert_eq!(got.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>(), ["t1", "far"], "every source a layer, the first on top");
        // Each layer retains its original source pixels, including the masked-away layer.
        assert!(near(got[0].1, a[0]) && near(got[1].1, b[0]), "{got:?}");
        if blend {
            let top = doc.layers[1].mask.as_ref().expect("top layer has a blend mask");
            assert!(top.surface.read_region(Rect::new(0, 0, 300, 300)).iter().all(|&v| v == 0.0));
            assert_eq!(doc.layers[0].mask.as_ref().unwrap().value(0, 0), 1.0);
        } else {
            assert!(doc.layers.iter().all(|l| l.mask.is_none()));
        }
        let visible = photocraft_compose::render(doc, Rect::new(0, 0, 1, 1)).px[0];
        assert!(near(visible, if blend { b[0] } else { a[0] }), "{visible:?}");
    }
}

#[test]
fn unaligned_blending_keeps_earlier_pixels_where_later_sources_do_not_cover_them() {
    let a = noise(300, 300, 11);
    let mut b = noise(260, 280, 23);
    for y in 40..56 {
        for x in 40..56 {
            b[y * 260 + x][3] = 0.0;
        }
    }
    b[60 * 260 + 60][3] = 0.5;
    let mut s = session(vec![tile("wide", &a, 300, 0, 300, 300), tile("narrow", &b, 260, 0, 260, 280)]);
    let r = s.execute("file.automate.photomerge", json!({"useOpenDocuments": true})).unwrap();
    assert_eq!(r["aligned"], json!(false), "{r}");
    let doc = &s.active().unwrap().doc;
    let top = doc.layers[1].mask.as_ref().unwrap();
    let visible = photocraft_compose::render(doc, doc.bounds());
    let pixel = |x: usize, y: usize| visible.px[y * doc.size.width as usize + x];
    assert!(near(pixel(0, 0), b[0]));
    assert_eq!(top.value(0, 0), 0.0);
    for (x, y) in [(45, 45), (60, 60), (290, 10), (30, 290)] {
        assert_eq!(top.value(x as i32, y as i32), 1.0, "{x},{y}");
        assert!(near(pixel(x, y), a[y * 300 + x]), "{x},{y}: {:?}", pixel(x, y));
    }
}

#[test]
fn three_tiles_side_by_side_count_two_gaps() {
    let (a, b, c) = (noise(300, 300, 3), noise(300, 280, 5), noise(300, 260, 9));
    let mut s = session(vec![tile("a", &a, 300, 0, 300, 300), tile("b", &b, 300, 0, 300, 280), tile("c", &c, 300, 0, 300, 260)]);
    let r = s.execute("file.automate.photomerge", json!({"useOpenDocuments": true, "blend": false})).unwrap();
    assert_eq!((r["width"].as_u64(), r["height"].as_u64()), (Some(920), Some(300)), "{r}");
    assert_eq!(layers(&s).len(), 3);
}

#[test]
fn an_image_that_fails_beside_aligned_ones_still_gets_its_layer() {
    let (sw, h) = (700usize, 300usize);
    let sc = scene(sw, h);
    let far = noise(300, 300, 41);
    let docs = vec![tile("t1", &sc, sw, 0, 300, h), tile("t2", &sc, sw, 200, 300, h), tile("t3", &sc, sw, 400, 300, h), tile("far", &far, 300, 0, 300, 300)];
    let mut s = session(docs);
    let r = s.execute("file.automate.photomerge", json!({"useOpenDocuments": true, "layout": "reposition"})).unwrap();
    assert_eq!(r["failed"], json!(["far"]), "{r}");
    assert_eq!(r["warning"], json!(PHOTOMERGE_UNALIGNED));
    let got = layers(&s);
    let names: Vec<&str> = got.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(names, ["t1", "t2", "t3", "far"], "no source is missing, the first on top");
    assert!(near(got[3].1, far[0]), "the failed image is its source at 0,0: {:?}", got[3].1);
}

#[test]
fn a_merge_that_aligns_everything_has_no_warning() {
    let (sw, h) = (500usize, 300usize);
    let sc = scene(sw, h);
    let mut s = session(vec![tile("t1", &sc, sw, 0, 300, h), tile("t2", &sc, sw, 200, 300, h)]);
    let r = s.execute("file.automate.photomerge", json!({"useOpenDocuments": true, "layout": "reposition"})).unwrap();
    assert!(r["failed"].as_array().unwrap().is_empty() && r["warning"].is_null(), "{r}");
    assert_eq!(layers(&s).len(), 2);
}

#[test]
fn the_blend_allowance_leaves_room_for_the_unplaced_sources() {
    // Without unplaced sources the allowance is as before: the budget less the fixed buffers.
    assert_eq!(blend_band_budget(1000, 300, 0), 700);
    // Retained unplaced sources stay allocated during the blend, so they come off the allowance too.
    assert_eq!(blend_band_budget(1000, 300, 200), 500);
    // Never negative.
    assert_eq!(blend_band_budget(1000, 900, 200), 0);
}

/// CodeRabbit on #16071: a sliver of a source still occupies whole tiles, and the memory estimate charges them.
#[test]
fn an_unplaced_source_is_charged_whole_tiles() {
    let bpp = 4;
    let sliver = unplaced_source_bytes([(1usize, 30_000usize)].into_iter(), bpp);
    assert!(sliver > 30_000 * bpp * 100, "a 1 x 30000 source occupies far more than its pixels: {sliver}");
    assert_eq!(sliver, surface_bytes(1, 30_000, bpp));
    // A tile-aligned source is charged as before, and the sum saturates.
    let side = TILE_SIZE as usize;
    assert_eq!(unplaced_source_bytes([(side, side)].into_iter(), bpp), side * side * bpp);
    assert_eq!(unplaced_source_bytes([(usize::MAX, usize::MAX), (side, side)].into_iter(), bpp), usize::MAX);
}

/// Loading many small sources may fit while their additional blend masks do not. Refuse the
/// blend before opening a document, while the same budget still permits the unmasked layout.
#[test]
fn an_unaligned_blend_accounts_for_its_masks() {
    let count = 12;
    let docs: Vec<_> = (0..count).map(|k| tile(&format!("t{k}"), &noise(24, 24, k as u64 + 100), 24, 0, 24, 24)).collect();
    let bpp = docs[0].pixel_format().bytes_per_pixel();
    let source_bytes = surface_bytes(24, 24, bpp);
    let budget = SourceLoad::new(None).needed(&docs[0], bpp, 0) + (count - 1) * source_bytes;
    let mut s = session(docs);
    let r = s.execute("file.automate.photomerge", json!({"useOpenDocuments": true, "memoryBudget": budget}));
    assert!(matches!(r, Err(ref err) if err.to_string().contains("unaligned blend needs")), "{r:?}");
    assert_eq!(s.documents().len(), count);
    let r = s.execute("file.automate.photomerge", json!({"useOpenDocuments": true, "memoryBudget": budget, "blend": false})).unwrap();
    assert_eq!((r["aligned"].as_bool(), r["blended"].as_bool()), (Some(false), Some(false)), "{r}");
    assert_eq!(s.active().unwrap().doc.layers.len(), count);
}

/// CodeRabbit on #16071: with nothing aligned, a cancelled inline call stops instead of opening a panorama.
#[test]
fn a_cancelled_inline_call_opens_no_panorama_when_nothing_aligns() {
    let (a, b) = (noise(300, 300, 11), noise(300, 300, 23));
    let mut s = session(vec![tile("t1", &a, 300, 0, 300, 300), tile("far", &b, 300, 0, 300, 300)]);
    let before = s.documents().len();
    let ctx = crate::jobs::JobCtx::new();
    ctx.cancel();
    s.set_inline_job_ctx(Some(ctx));
    let r = s.execute("file.automate.photomerge", json!({"useOpenDocuments": true}));
    assert!(matches!(r, Err(EngineError::Cancelled)), "{r:?}");
    assert_eq!(s.documents().len(), before, "no panorama was opened");
}

/// The history and first snapshot reflect the masks that were actually created; no fill runs.
#[test]
fn nothing_aligned_names_the_actual_blend_step_and_says_fill_did_not_run() {
    for (params, blend) in [(json!({}), true), (json!({"contentAwareFill": true}), true), (json!({"blend": false}), false)] {
        let (a, b) = (noise(300, 300, 11), noise(300, 300, 23));
        let mut s = session(vec![tile("t1", &a, 300, 0, 300, 300), tile("far", &b, 300, 0, 300, 300)]);
        let mut p = json!({"useOpenDocuments": true});
        p.as_object_mut().unwrap().extend(params.as_object().unwrap().clone());
        let r = s.execute("file.automate.photomerge", p).unwrap();
        assert_eq!((r["blended"].as_bool(), r["filled"].as_bool()), (Some(blend), Some(false)), "{r}");
        let st = s.active().unwrap();
        assert_eq!(st.history.entries(), [if blend { "Auto-Blend Layers" } else { "Move" }], "{params}");
        assert_eq!(st.doc.layers.len(), 2, "{params}: no fill layer");
        assert_eq!(st.selected_layers().len(), if blend { 2 } else { 1 });
        if blend {
            let ids: Vec<_> = st.doc.layers.iter().map(|l| l.id).collect();
            s.execute("history.selectSnapshot", json!({"snapshot": 0})).unwrap();
            let st = s.active().unwrap();
            assert!(st.doc.layers.iter().all(|l| l.mask.is_none()));
            assert_eq!(st.doc.layers.iter().map(|l| l.id).collect::<Vec<_>>(), ids);
            let visible = photocraft_compose::render(&st.doc, Rect::new(0, 0, 1, 1)).px[0];
            assert!(near(visible, a[0]));
            s.execute("history.undo", json!({})).unwrap();
            assert!(s.active().unwrap().doc.layers.iter().all(|l| l.mask.is_some()));
        }
    }
}

/// Nothing aligned and the side-by-side canvas over the size limit: the error says the images did not align and why the
/// fallback is refused, not to try another layout (which cannot change this canvas).
#[test]
fn a_too_wide_unaligned_canvas_is_not_blamed_on_the_layout() {
    let docs: Vec<Document> = (0..5u64).map(|k| tile(&format!("w{k}"), &noise(6000, 4, 50 + k), 6000, 0, 6000, 4)).collect();
    let mut s = session(docs);
    let e = s.execute("file.automate.photomerge", json!({"useOpenDocuments": true})).unwrap_err().to_string();
    assert!(e.contains("couldn't find enough matching detail") && e.contains("30040×4"), "{e}");
    assert!(!e.contains("another layout"), "{e}");
}
