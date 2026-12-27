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
    let mut s = session(vec![tile("t1", &a, 300, 0, 300, 300), tile("far", &b, 300, 0, 300, 300)]);
    let r = s.execute("file.automate.photomerge", json!({"useOpenDocuments": true})).unwrap();
    assert_eq!(r["warning"], json!(PHOTOMERGE_UNALIGNED), "{r}");
    assert_eq!((r["width"].as_u64(), r["height"].as_u64()), (Some(610), Some(300)), "300 + 300 + 10, the tallest: {r}");
    let mut failed: Vec<&str> = r["failed"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
    failed.sort_unstable();
    assert_eq!(failed, ["far", "t1"]);
    let size = s.active().unwrap().doc.size;
    assert_eq!((size.width, size.height), (610, 300));
    let got = layers(&s);
    assert_eq!(got.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>(), ["t1", "far"], "every source a layer, the first on top");
    // Each layer is its source unmoved: its top-left pixel is the source's.
    assert!(near(got[0].1, a[0]) && near(got[1].1, b[0]), "{got:?}");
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

/// Nothing aligned: no blend and no fill is made, so the History step is not named for them, and the result says so.
#[test]
fn nothing_aligned_names_no_blend_or_fill_step_and_says_neither_ran() {
    for params in [json!({}), json!({"contentAwareFill": true}), json!({"blend": false})] {
        let (a, b) = (noise(300, 300, 11), noise(300, 300, 23));
        let mut s = session(vec![tile("t1", &a, 300, 0, 300, 300), tile("far", &b, 300, 0, 300, 300)]);
        let mut p = json!({"useOpenDocuments": true});
        p.as_object_mut().unwrap().extend(params.as_object().unwrap().clone());
        let r = s.execute("file.automate.photomerge", p).unwrap();
        assert_eq!((r["blended"].as_bool(), r["filled"].as_bool()), (Some(false), Some(false)), "{r}");
        assert_eq!(s.active().unwrap().history.entries(), ["Move"], "{params}");
        assert_eq!(s.active().unwrap().doc.layers.len(), 2, "{params}: no fill layer");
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
