//! Calculations, Apply Image and Load Luminosity read their sources in bands of rows, into buffers
//! that may be refused, and no pixel changes.

use super::{ChanRef, check_canvas, from_rgba_into, gray_plane, native_pixels, ref_planes, source_rows};
use crate::Session;
use crate::cmd::channel_cmds::planes::{color_count, edit_mode, luminosity, tone};
use photocraft_doc::LayerId;
use photocraft_geom::Rect;
use serde_json::{Value, json};

const W: u32 = 11;

/// Rows `from..to` of one picture: a Background, a half-transparent layer over it, a selection and a
/// saved channel, all different in every row.
fn picture(mode: &str, depth: u32, from: u32, to: u32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": W, "height": to - from, "mode": mode, "depth": depth, "background": "white"})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("setup", |doc, _| {
        let area = doc.bounds();
        let noise = |seed: u32, n: usize| -> Vec<f32> {
            (from..to).flat_map(|y| (0..W * n as u32).map(move |x| ((y * 131 + x * 29 + seed) * 7919 % 256) as f32 / 255.0)).collect()
        };
        for (i, l) in doc.layers.iter_mut().enumerate() {
            let surf = l.surface_mut().unwrap();
            let mut px = noise(i as u32 * 17, surf.channels());
            if i == 0 {
                px.chunks_exact_mut(surf.channels()).for_each(|p| *p.last_mut().unwrap() = 1.0);
            }
            surf.write_region(area, &px);
        }
        let mut sel = photocraft_raster::Surface::new(photocraft_color::PixelFormat::GRAY8);
        sel.write_region(area, &noise(5, 1));
        doc.selection = Some(sel);
        Ok(())
    })
    .unwrap();
    s.execute("select.saveSelection", json!({"name": "Saved"})).unwrap();
    s
}

/// Past one band of a picture this wide.
fn tall() -> u32 {
    source_rows(W) as u32 + 40
}

const MODES: [(&str, u32); 7] = [("rgb", 8), ("rgb", 16), ("rgb", 32), ("cmyk", 8), ("cmyk", 16), ("gray", 8), ("lab", 16)];

#[test]
fn sources_read_in_bands_are_the_whole_canvas_read_at_once() {
    for (mode, depth) in MODES {
        let s = picture(mode, depth, 0, tall());
        let doc = &s.active().unwrap().doc;
        let (fmt, area) = (doc.pixel_format(), doc.bounds());
        let n = fmt.channels();
        let top = &doc.layers[1];
        let whole: Vec<f32> = photocraft_compose::render(doc, area)
            .px
            .iter()
            .flat_map(|p| {
                let mut px = vec![0.0; n];
                from_rgba_into(&fmt, *p, &mut px);
                px
            })
            .collect();
        for (layer, want) in [(None, whole), (Some(top.id), top.surface().unwrap().read_region(area))] {
            let what = format!("{mode} {depth}, layer {:?}", layer.map(|l: LayerId| l.0));
            assert!(native_pixels(doc, layer).unwrap() == (want.clone(), n), "{what}: samples");
            // An 8-bit RGB source goes to gray through the colour engine, measured elsewhere.
            if (mode, depth) != ("rgb", 8) && color_count(doc) > 1 {
                let gray = want.chunks_exact(n).map(|p| {
                    let mut opaque = p.to_vec();
                    *opaque.last_mut().unwrap() = 1.0;
                    luminosity(photocraft_raster::to_rgba(&fmt, &opaque))
                });
                assert!(gray_plane(doc, layer, None, ChanRef::Composite).unwrap().into_iter().eq(gray), "{what}: gray");
            }
            let planes = ref_planes(doc, layer, None, ChanRef::Composite).unwrap();
            assert_eq!(planes.len(), color_count(doc));
            for (k, plane) in planes.iter().enumerate() {
                assert!(plane.iter().eq(want.chunks_exact(n).map(|p| &p[k])), "{what}: plane {k}");
                let toned: Vec<f32> = plane.iter().map(|v| tone(edit_mode(doc), *v)).collect();
                assert!(ref_planes(doc, layer, None, ChanRef::Color(k)).unwrap() == [toned], "{what}: colour channel {k}");
            }
        }
    }
}

/// A layer stores only the tiles it has pixels in. Tiles missing from one band read as blank, not
/// as what the band before held.
#[test]
fn a_layer_with_pixels_in_one_band_reads_blank_in_the_others() {
    let h = source_rows(W) as u32 * 2 + 300;
    let (high, low) = (Rect::new(1, 3, 9, 20), Rect::new(2, h as i32 - 30, 8, h as i32 - 4));
    for (mode, depth) in [("rgb", 16), ("rgb", 32), ("cmyk", 8), ("gray", 16)] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": W, "height": h, "mode": mode, "depth": depth, "background": "white"})).unwrap();
        for _ in 0..4 {
            s.execute("layer.new.layer", json!({})).unwrap();
        }
        for r in [high, low] {
            s.execute("shape.create", json!({"kind": "rect", "rect": [r.x0, r.y0, r.width(), r.height()], "fill": "#cc3333"})).unwrap();
        }
        s.edit("setup", |doc, _| {
            let fmt = doc.pixel_format();
            let other = fmt.with_sample(if depth == 8 { photocraft_color::SampleType::U16 } else { photocraft_color::SampleType::U8 });
            for (l, (format, r)) in doc.layers.iter_mut().skip(1).zip([(fmt, high), (fmt, low), (other, high), (other, low)]) {
                let mut surf = photocraft_raster::Surface::new(format);
                let len = r.width() as usize * r.height() as usize * format.channels();
                surf.write_region(r, &(0..len).map(|i| (i * 37 % 200 + 56) as f32 / 255.0).collect::<Vec<_>>());
                *l.surface_mut().unwrap() = surf;
            }
            for l in doc.layers.iter_mut().skip(5) {
                let photocraft_doc::LayerContent::Shape(shape) = &mut l.content else { panic!("a shape layer") };
                shape.cache = None;
            }
            Ok(())
        })
        .unwrap();
        let doc = &s.active().unwrap().doc;
        let (fmt, area) = (doc.pixel_format(), doc.bounds());
        let n = fmt.channels();
        assert_eq!(doc.layers.len(), 7);
        for (i, l) in doc.layers.iter().enumerate() {
            let what = format!("{mode} {depth}, layer {i}");
            let drawn;
            let surf = match &l.content {
                photocraft_doc::LayerContent::Shape(shape) => {
                    drawn = photocraft_compose::shape_paint::render_shape(doc, shape, fmt, area);
                    &drawn
                }
                _ => l.surface().unwrap(),
            };
            let sf = surf.format();
            let mut want = surf.read_region(area);
            assert!(want.iter().any(|v| *v > 0.0), "{what}: has pixels");
            if sf != fmt {
                want = want.chunks_exact(sf.channels()).flat_map(|p| photocraft_raster::from_rgba(&fmt, photocraft_raster::to_rgba(&sf, p))).collect();
            }
            assert!(native_pixels(doc, Some(l.id)).unwrap() == (want.clone(), n), "{what}: samples");
            for (k, plane) in ref_planes(doc, Some(l.id), None, ChanRef::Composite).unwrap().iter().enumerate() {
                assert!(plane.iter().eq(want.chunks_exact(n).map(|p| &p[k])), "{what}: plane {k}");
            }
            let gray: Vec<f32> = want
                .chunks_exact(n)
                .map(|p| {
                    let mut opaque = p.to_vec();
                    opaque[n - 1] = 1.0;
                    if color_count(doc) == 1 { p[0] } else { luminosity(photocraft_raster::to_rgba(&fmt, &opaque)) }
                })
                .collect();
            assert!(gray_plane(doc, Some(l.id), None, ChanRef::Composite).unwrap() == gray, "{what}: gray");
        }
    }
}

/// A shape that has no pixels yet is refused at the canvas size its colour planes no longer fit at.
#[test]
fn a_shape_without_pixels_counts_its_colour_planes() {
    let mut s = picture("rgb", 8, 0, 20);
    let id = LayerId(s.execute("shape.create", json!({"kind": "rect", "rect": [1, 1, 4, 4]})).unwrap()["layer"].as_u64().unwrap());
    let mut doc = (*s.active().unwrap().doc).clone();
    let photocraft_doc::LayerContent::Shape(shape) = &mut doc.layer_mut(id).unwrap().content else { panic!("a shape layer") };
    shape.cache = None;
    // Native samples and colour planes: 28 bytes a pixel within the budget, then past it.
    let rows = |bytes: u64| (crate::allocation::MAX_DENSE_BYTES / bytes / 10_000) as u32;
    doc.size = photocraft_geom::Size::new(10_000, rows(28));
    assert!(check_canvas(&doc, Some(id)).is_ok());
    doc.size = photocraft_geom::Size::new(10_000, rows(28) + 1);
    assert!(check_canvas(&doc, Some(id)).is_err_and(|e| e.to_string().contains("working memory")));
}

/// The CMYK profile in use belongs to the calling thread; the rows converted on other threads use it too.
#[test]
fn every_row_converts_through_the_callers_cmyk_profile() {
    use photocraft_color::convert::{CmykSpace, with_cmyk_space};
    let params = craft_cms::synth::CmykParams { tvi: [0.26, 0.26, 0.26, 0.3], grid_a2b: 5, grid_b2a: 9, ..Default::default() };
    let icc = craft_cms::synth::cmyk_profile(&params).unwrap().to_bytes();
    let space = CmykSpace::for_profile(Some(&icc)).unwrap();
    let s = picture("cmyk", 8, 0, 300);
    let doc = &s.active().unwrap().doc;
    let fmt = doc.pixel_format();
    let read = || (native_pixels(doc, None).unwrap().0, gray_plane(doc, None, None, ChanRef::Composite).unwrap());
    let (px, gray) = with_cmyk_space(Some(&space), read);
    let (want_px, want_gray) = with_cmyk_space(Some(&space), || {
        let px: Vec<f32> = photocraft_compose::render(doc, doc.bounds()).px.iter().flat_map(|p| photocraft_raster::from_rgba(&fmt, *p)).collect();
        let gray: Vec<f32> = px.as_chunks().0.iter().map(|&[c, m, y, k, _]| luminosity(photocraft_raster::to_rgba(&fmt, &[c, m, y, k, 1.0]))).collect();
        (px, gray)
    });
    assert!(px == want_px, "samples");
    assert!(gray == want_gray, "gray");
    assert!(read() != (px, gray), "the profile changes the values");
}

/// The luminosity converts each pixel of the composite to the working gray, whatever rows it is read in.
#[test]
fn luminosity_is_the_whole_composite_converted_at_once() {
    use crate::color_cmds::{ColorExt, document_profile};
    for depth in [8, 16, 32] {
        let mut s = picture("rgb", depth, 0, tall());
        let doc = s.active().unwrap().doc.clone();
        let (px, n) = native_pixels(&doc, None).unwrap();
        let rgb: Vec<f32> = px.chunks_exact(n).flat_map(|p| [p[0], p[1], p[2]]).collect();
        let settings = s.color().settings.clone();
        let options = craft_cms::TransformOptions { intent: settings.intent(), bpc: settings.bpc, ..Default::default() };
        let gray = s.color().working(photocraft_color::ColorMode::Grayscale);
        let mut want = vec![0.0; rgb.len() / 3];
        craft_cms::cached(&document_profile(&doc), &gray, options).unwrap().convert_f32(&rgb, 3, &mut want, 1, false).unwrap();
        s.execute("select.loadLuminosity", json!({})).unwrap();
        let got = s.active().unwrap().doc.selection.as_ref().unwrap().read_region(doc.bounds());
        let want = photocraft_algo::selection::combine(None, &want, doc.bounds(), photocraft_algo::selection::SelectionMode::Replace).unwrap();
        assert!(got == want.read_region(doc.bounds()), "{depth} bit");
    }
}

fn commands() -> [(&'static str, Value); 4] {
    let saved = json!({"channel": {"name": "Saved"}});
    [
        (
            "image.calculations",
            json!({"source1": {"channel": "composite"}, "source2": {"channel": {"color": 0}}, "blending": "multiply", "opacity": 70, "mask": saved}),
        ),
        ("image.applyImage", json!({"source": {"layer": "merged"}, "blending": "multiply", "opacity": 60, "mask": saved})),
        ("select.loadLuminosity", json!({})),
        ("select.loadSelection", json!({"channel": "composite", "operation": "add"})),
    ]
}

/// The last rows of a picture taller than a band come out as they do in a picture of only those rows.
#[test]
fn rows_past_the_first_band_match_a_picture_of_only_those_rows() {
    for (mode, depth) in MODES {
        for (id, p) in commands() {
            let from = tall() - 60;
            let run = |a, b| {
                let mut s = picture(mode, depth, a, b);
                s.execute(id, p.clone()).unwrap_or_else(|e| panic!("{id} in {mode} {depth}: {e}"));
                let doc = &s.active().unwrap().doc;
                let rows = Rect::new(0, (from - a) as i32, W as i32, (b - a) as i32);
                [doc.layers[1].surface(), doc.channels.last().map(|c| &c.surface), doc.selection.as_ref()].map(|x| x.unwrap().read_region(rows))
            };
            assert!(run(0, tall()) == run(from, tall()), "{id} in {mode} {depth}");
        }
    }
}

/// Without the memory for a source the command is refused and the document stays as it was.
#[test]
fn a_source_that_does_not_fit_in_memory_is_refused() {
    for (id, p) in commands() {
        let mut s = picture("rgb", 8, 0, 20);
        let before = (s.active().unwrap().doc.clone(), s.active().unwrap().history.past_len());
        crate::allocation::fail_next_for_test();
        let e = s.execute(id, p.clone()).expect_err(id).to_string();
        assert!(e.contains("not enough memory"), "{id}: {e}");
        let st = s.active().unwrap();
        assert!(std::sync::Arc::ptr_eq(&before.0, &st.doc) && before.1 == st.history.past_len(), "{id}: the document changed");
        s.execute(id, p).unwrap();
    }
}

/// Whichever buffer is refused, before or inside the edit, the document and its history stay as they were.
#[test]
fn a_refusal_at_any_step_changes_nothing() {
    let saved = json!({"channel": {"name": "Saved"}});
    let onto = |target: Value| json!({"source": {"layer": "merged"}, "blending": "multiply", "opacity": 60, "mask": saved, "target": target});
    let cases = [
        ("image.applyImage", onto(json!("pixels")), "applying the image"),
        ("image.applyImage", onto(json!("mask")), "applying the image"),
        ("image.applyImage", onto(json!({"channel": 0})), "applying the image"),
        ("image.calculations", json!({"source1": {"channel": "composite"}, "source2": {"channel": {"color": 0}}}), "the new channel"),
    ];
    for (id, p, inside) in cases {
        // Two bands, so an edit can fail with its first band written.
        let mut s = picture("rgb", 16, 0, tall());
        s.execute("layer.layerMask.revealAll", json!({})).unwrap();
        let before = (s.active().unwrap().doc.clone(), s.active().unwrap().history.past_len());
        let mut refused = Vec::new();
        loop {
            crate::allocation::fail_after_for_test(refused.len());
            let Err(e) = s.execute(id, p.clone()) else { break };
            let st = s.active().unwrap();
            assert!(std::sync::Arc::ptr_eq(&before.0, &st.doc) && before.1 == st.history.past_len(), "{id}: the document changed");
            refused.push(e.to_string());
            assert!(refused.len() < 100, "{id}: never succeeds");
        }
        crate::allocation::fail_after_for_test(usize::MAX);
        assert!(refused.iter().all(|e| e.contains("not enough memory")), "{id}: {refused:?}");
        assert!(refused.iter().any(|e| e.contains(inside)), "{id} is refused inside its edit too: {refused:?}");
        assert!(s.active().unwrap().doc != before.0, "{id} works once memory is there");
    }
}
