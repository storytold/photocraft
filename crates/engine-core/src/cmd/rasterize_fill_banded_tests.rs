//! Rasterize Layer renders a fill layer's content in bands (#31501): the working memory follows
//! one band, not the canvas, and the bands give the pixels of one render over the whole canvas.

use super::*;

fn doc_with(w: u32, h: u32, extra: Value, fill: &str, params: Value) -> Session {
    let mut s = crate::session();
    let mut new = json!({"width": w, "height": h, "background": "transparent"});
    if let (Some(o), Value::Object(e)) = (new.as_object_mut(), extra) {
        o.extend(e);
    }
    s.execute("file.new", new).unwrap();
    s.execute(fill, params).unwrap();
    s
}

fn active_layer(s: &Session) -> &Layer {
    let st = s.active().unwrap();
    let id = st.active_layer().unwrap();
    st.doc.layer(id).unwrap()
}

/// The fill layer's content in bands of one tile row, and in one band over the whole canvas.
fn banded_and_whole(s: &Session) -> (photocraft_raster::Surface, photocraft_raster::Surface) {
    let doc = &s.active().unwrap().doc;
    let l = active_layer(s);
    assert!(matches!(l.content, LayerContent::Fill(_)));
    (content_pixels_in(doc, l, 1).unwrap(), content_pixels_in(doc, l, 1 << 16).unwrap())
}

/// The pixels the single render before bands gave: the layer alone over the whole canvas.
fn one_render(s: &Session) -> photocraft_raster::Surface {
    let doc = &s.active().unwrap().doc;
    let mut l = active_layer(s).clone();
    l.mask = None;
    let fmt = doc.pixel_format();
    let n = fmt.channels();
    let buf = photocraft_compose::render_layer(&l, doc.bounds());
    let mut data = vec![0.0f32; buf.px.len() * n];
    for (p, out) in buf.px.iter().zip(data.chunks_exact_mut(n)) {
        from_rgba_into(&fmt, *p, out);
    }
    let mut out = photocraft_raster::Surface::new(fmt);
    out.write_region(buf.rect, &data);
    out.prune();
    out
}

// On a 32-bit target its tiles (over 4 GiB) are past the 2 GiB layer budget: refused by the guard.
#[cfg(target_pointer_width = "64")]
#[test]
fn a_fill_layer_on_a_40000_by_30000_canvas_passes_the_size_guard_and_fails_cleanly() {
    let mut s = doc_with(40000, 30000, json!({}), "layer.newFillLayer.solidColor", json!({"color": "#3366cc"}));
    let st = s.active_mut().unwrap();
    st.saved_revision = st.revision;
    let steps = s.active().unwrap().history.past_len();
    // The first band's buffer fails as a real allocation failure would: no 40000 x 30000 px
    // render happens, and the error is the allocation's, not a refusal of the canvas size.
    crate::allocation::fail_next_for_test();
    let err = s.execute("layer.rasterize.layer", json!({})).unwrap_err().to_string();
    assert!(err.contains("not enough memory for Rasterize Layer"), "{err}");
    assert!(err.contains("the document was not changed"), "{err}");
    assert!(!err.contains("working memory"), "{err}");
    assert!(matches!(active_layer(&s).content, LayerContent::Fill(_)));
    assert_eq!(s.active().unwrap().history.past_len(), steps);
    assert!(!s.active().unwrap().is_dirty());
}

#[test]
fn the_guard_counts_the_new_layers_tiles_not_one_dense_canvas() {
    let rgb8 = photocraft_color::PixelFormat::new(ColorMode::Rgb, SampleType::U8, true);
    let rgb32 = photocraft_color::PixelFormat::new(ColorMode::Rgb, SampleType::F32, true);
    // 1.2 gigapixels: past the compositor's one-render cap. Allowed exactly when its tiles fit the
    // layer budget of the target: at any depth on a 64-bit one.
    let big = Rect::new(0, 0, 40000, 30000);
    for fmt in [rgb8, rgb32] {
        let fits = photocraft_raster::tile_storage_bytes(big, &fmt) <= crate::allocation::MAX_LAYER_BYTES;
        assert_eq!(check_content_area(big, &fmt).is_ok(), fits, "{fmt:?}");
        assert!(fits || cfg!(target_pointer_width = "32"), "{fmt:?}");
    }
    // The largest canvas would need hundreds of gigabytes of tiles: refused before any render.
    let err = check_content_area(Rect::new(0, 0, 300000, 300000), &rgb8).unwrap_err().to_string();
    assert!(err.contains("Rasterize Layer") && err.contains("the document was not changed"), "{err}");
}

#[test]
fn a_band_is_about_band_pixels_of_whole_tile_rows() {
    let tile = photocraft_geom::TILE_SIZE as u64;
    for width in [1u32, 400, 14000, 40000, 300000] {
        let rows = band_tiles(width) as u64 * tile;
        assert!(rows >= tile, "{width}");
        // One tile row more than BAND_PIXELS allows only when one row of tiles is past it.
        assert!(rows * u64::from(width) <= photocraft_compose::BAND_PIXELS.max(tile * u64::from(width)), "{width}");
    }
    assert_eq!(band_tiles(40000), 1);
}

#[test]
fn a_solid_fill_in_bands_covers_the_canvas_in_one_shared_tile() {
    // 3 x 3 whole tiles (a tile past the canvas edge holds clear pixels too, so it isn't shared).
    let s = doc_with(768, 768, json!({}), "layer.newFillLayer.solidColor", json!({"color": "#3366cc"}));
    let (banded, whole) = banded_and_whole(&s);
    assert!(banded.same_pixels(&whole));
    assert!(banded.same_pixels(&one_render(&s)));
    // Every tile holds the same pixel: all one tile.
    assert_eq!(banded.tile_count(), 9);
    let first = banded.tiles().next().map(|(_, t)| t.clone()).unwrap();
    assert!(banded.tiles().all(|(_, t)| std::sync::Arc::ptr_eq(t, &first)));
    for (x, y) in [(0, 0), (767, 767)] {
        let [r, g, b, a] = banded.rgba(x, y);
        assert_eq!([(r * 255.0).round(), (g * 255.0).round(), (b * 255.0).round(), a], [51.0, 102.0, 204.0, 1.0]);
    }
}

#[test]
fn rasterizing_a_solid_fill_makes_one_pixel_layer_over_the_canvas_in_one_step() {
    let mut s = doc_with(600, 700, json!({}), "layer.newFillLayer.solidColor", json!({"color": "#3366cc"}));
    let steps = s.active().unwrap().history.past_len();
    s.execute("layer.rasterize.layer", json!({})).unwrap();
    assert_eq!(s.active().unwrap().history.past_len(), steps + 1);
    let LayerContent::Raster(px) = &active_layer(&s).content else { panic!("a pixel layer") };
    assert_eq!(px.content_bounds(), Rect::new(0, 0, 600, 700));
    for (x, y) in [(0, 0), (599, 699)] {
        let [r, g, b, _] = px.rgba(x, y);
        assert_eq!([(r * 255.0).round(), (g * 255.0).round(), (b * 255.0).round()], [51.0, 102.0, 204.0]);
    }
}

#[test]
fn gradient_bands_match_one_render_with_no_seams() {
    for depth in [8, 16, 32] {
        for dither in [false, true] {
            let s = doc_with(
                300,
                700,
                json!({"depth": depth}),
                "layer.newFillLayer.gradient",
                json!({"from": "#ff0000", "to": "#0000ff", "angle": 60, "dither": dither, "method": "classic"}),
            );
            let (banded, whole) = banded_and_whole(&s);
            assert!(banded.same_pixels(&whole), "{depth} bit, dither {dither}");
            assert!(banded.same_pixels(&one_render(&s)), "{depth} bit, dither {dither}");
            // The rows either side of a band edge differ like any other two rows: no seam.
            let row = |y| banded.read_region(Rect::new(0, y, 300, y + 1));
            let step = |a: &[f32], b: &[f32]| a.iter().zip(b).map(|(a, b)| (a - b).abs()).fold(0.0f32, f32::max);
            let inner = step(&row(100), &row(101));
            assert!(step(&row(255), &row(256)) <= inner + 2.0 / 255.0, "{depth} bit, dither {dither}");
        }
    }
}

#[test]
fn cmyk_gradient_bands_match_one_band_over_the_canvas() {
    let s = doc_with(
        300,
        600,
        json!({"mode": "cmyk", "depth": 8}),
        "layer.newFillLayer.gradient",
        json!({"from": "#ff0000", "to": "#0000ff", "angle": 45, "dither": false, "method": "classic"}),
    );
    let (banded, whole) = banded_and_whole(&s);
    assert_eq!(banded.format().mode, ColorMode::Cmyk);
    assert!(banded.has_content());
    assert!(banded.same_pixels(&whole));
}

#[test]
fn pattern_bands_from_the_fill_cache_match_one_render() {
    // A pattern fill read from a PSD carries Photoshop's rendering of it: the cache, read band by
    // band. (Without a cache the layer-alone render has no pattern resources at all.)
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 7, "height": 5, "depth": 8, "background": "white"})).unwrap();
    crate::tests::fill_active(&mut s, Some(Rect::new(0, 0, 3, 5)), "#336699");
    s.execute("edit.definePattern", json!({"name": "Stripe"})).unwrap();
    s.execute("file.new", json!({"width": 300, "height": 600, "depth": 8, "background": "transparent"})).unwrap();
    s.execute("layer.newFillLayer.pattern", json!({"pattern": "Stripe"})).unwrap();
    let doc = &s.active().unwrap().doc;
    let (fmt, canvas) = (doc.pixel_format(), doc.bounds());
    let (w, h) = (canvas.width(), canvas.height());
    let data: Vec<f32> = (0..w * h)
        .flat_map(|i| {
            let (x, y) = (i % w, i / w);
            let on = (x / 7 + y / 5) % 2 == 0;
            [if on { 0.2 } else { 1.0 }, 0.4, (y % 256) as f32 / 255.0, 1.0]
        })
        .collect();
    let mut cached = photocraft_raster::Surface::new(fmt);
    cached.write_region(canvas, &data);
    let surface = cached.clone();
    s.edit("setup", move |doc, active| {
        let l = doc.layer_mut(active.unwrap()).unwrap();
        let LayerContent::Fill(fill) = &l.content else { panic!("a fill layer") };
        l.fill_cache = Some(photocraft_doc::FillCache { fill: fill.clone(), surface });
        Ok(())
    })
    .unwrap();
    let (banded, whole) = banded_and_whole(&s);
    assert!(banded.has_content());
    assert!(banded.same_pixels(&whole));
    assert!(banded.same_pixels(&one_render(&s)));
    assert!(banded.same_pixels(&cached));
}

#[test]
fn a_cmyk_cache_without_alpha_keeps_its_opaque_pixels() {
    // A loaded document may carry a CMYK fill cache without alpha: every pixel of it is opaque,
    // also where the surface holds no tile and its default pixel stands for it.
    let mut s = doc_with(300, 600, json!({"mode": "cmyk", "depth": 8}), "layer.newFillLayer.solidColor", json!({"color": "#3366cc"}));
    let fmt = photocraft_color::PixelFormat::new(ColorMode::Cmyk, SampleType::U8, false);
    let mut cached = photocraft_raster::Surface::new(fmt);
    cached.fill_rect(Rect::new(0, 0, 100, 100), &[0.1, 0.2, 0.3, 0.4]);
    s.edit("setup", move |doc, active| {
        let l = doc.layer_mut(active.unwrap()).unwrap();
        let LayerContent::Fill(fill) = &l.content else { panic!("a fill layer") };
        l.fill_cache = Some(photocraft_doc::FillCache { fill: fill.clone(), surface: cached });
        Ok(())
    })
    .unwrap();
    let (banded, whole) = banded_and_whole(&s);
    for surface in [&banded, &whole] {
        assert_eq!(surface.format().mode, ColorMode::Cmyk);
        let at = |x, y| surface.read_region(Rect::new(x, y, x + 1, y + 1));
        let ink = at(10, 10);
        assert!((ink[0] - 0.1).abs() < 0.01 && (ink[3] - 0.4).abs() < 0.01 && ink[4] == 1.0, "{ink:?}");
        // Past the cache's one tile: its default, white paper, opaque.
        assert_eq!(at(299, 599), vec![0.0, 0.0, 0.0, 0.0, 1.0]);
    }
}
