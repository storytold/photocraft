//! Part of #35277: banded `image.calculations` handles >1 GP documents without hitting the
//! fixed 8 GiB `check_dense` working-memory limit, while matching whole-image blending across
//! chunk seams, blending modes, source kinds, masks, and all three result targets.

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_doc::{AlphaChannel, Document, Layer, LayerMask};
use photocraft_geom::{Rect, Size};
use photocraft_raster::Surface;
use serde_json::{Value, json};

use super::super::refs::{Blending, mask_plane, resolve_source, source_spec};
use crate::Session;

fn make_gigapixel_session() -> Session {
    let mut s = crate::session();
    let mut doc = Document::new("gigapixel", Size::new(40_000, 30_000), ColorMode::Rgb, SampleType::U8);
    let fmt = doc.pixel_format();

    let mut base = Layer::raster("Base", fmt);
    let base_surf = base.surface_mut().unwrap();
    base_surf.fill_rect(Rect::new(100, 100, 200, 200), &[0.8, 0.4, 0.2, 1.0]);
    base_surf.fill_rect(Rect::new(39_800, 29_800, 39_900, 29_900), &[0.6, 0.5, 0.4, 1.0]);

    let mut top = Layer::raster("Top", fmt);
    let top_surf = top.surface_mut().unwrap();
    top_surf.fill_rect(Rect::new(100, 100, 200, 200), &[0.5, 0.6, 0.9, 1.0]);
    top_surf.fill_rect(Rect::new(39_800, 29_800, 39_900, 29_900), &[0.25, 0.75, 0.5, 1.0]);

    let mut mask_surf = Surface::new(PixelFormat::GRAY8);
    mask_surf.fill_rect(Rect::new(100, 100, 150, 150), &[1.0]);
    mask_surf.fill_rect(Rect::new(39_800, 29_800, 39_900, 29_900), &[0.5]);
    doc.channels.push(AlphaChannel::new("MaskChan", mask_surf));

    doc.layers.push(base);
    doc.layers.push(top);
    s.add_document(doc, None);
    s
}

#[derive(Clone, Copy, Debug)]
enum TestResultKind {
    NewChannel,
    Selection,
    NewDocument,
}

impl TestResultKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::NewChannel => "newChannel",
            Self::Selection => "selection",
            Self::NewDocument => "newDocument",
        }
    }
}

#[test]
fn gigapixel_sparse_document_succeeds_across_all_results() {
    for kind in [TestResultKind::NewChannel, TestResultKind::Selection, TestResultKind::NewDocument] {
        let result_kind = kind.as_str();
        let mut s = make_gigapixel_session();
        let params = json!({
            "source1": {"layer": "Top", "channel": "red"},
            "source2": {"layer": "Base", "channel": "red"},
            "blending": "multiply",
            "opacity": 100,
            "mask": {"channel": "MaskChan"},
            "result": result_kind,
        });
        let res = s.execute("image.calculations", params).unwrap_or_else(|e| panic!("{result_kind} failed on 40000x30000: {e}"));

        // Expected values:
        // At (120, 120): s2=0.8, s1=0.5, mask=1.0 -> multiply = 0.4
        // At (170, 170): s2=0.8, s1=0.5, mask=0.0 -> unchanged s2 = 0.8
        // At (39850, 29850): s2=0.6, s1=0.25, mask=0.5 -> 0.6 + (0.15 - 0.6) * 0.5 = 0.375
        // At (20000, 15000): s2=0.0, s1=0.0, mask=0.0 -> 0.0
        let expected = [((120, 120), 0.4f32), ((170, 170), 0.8), ((39_850, 29_850), 0.375), ((20_000, 15_000), 0.0)];

        let doc = &s.active().unwrap().doc;
        let (surface, invert) = match kind {
            TestResultKind::NewChannel => {
                let idx = res["channel"].as_u64().unwrap() as usize;
                (&doc.channels[idx].surface, false)
            }
            TestResultKind::Selection => {
                assert_eq!(res["selected"], json!(true));
                (doc.selection.as_ref().unwrap(), false)
            }
            TestResultKind::NewDocument => {
                assert_eq!(doc.mode, ColorMode::Multichannel);
                (&doc.channels[0].surface, true)
            }
        };

        for ((x, y), want) in expected {
            let raw = surface.sample_channel(x, y, 0);
            let got = if invert { 1.0 - raw } else { raw };
            assert!((got - want).abs() <= 1.5 / 255.0, "{result_kind} at ({x}, {y}): got {got}, want {want}");
        }

        // Sparse document should not materialize thousands of empty tiles for newChannel/selection.
        if !matches!(kind, TestResultKind::NewDocument) {
            assert!(surface.tile_count() < 16, "{result_kind} materialized {} tiles for a 2-rect sparse doc", surface.tile_count());
        }
    }
}

/// Build a 2300 x 2200 document that crosses the 2048 px chunk boundary in both X and Y.
fn make_multi_band_session() -> Session {
    let mut s = crate::session();
    let mut doc = Document::new("multiband", Size::new(2300, 2200), ColorMode::Rgb, SampleType::U8);
    let fmt = doc.pixel_format();

    let mut bg = Layer::raster("Background", fmt);
    let bg_s = bg.surface_mut().unwrap();
    bg_s.fill_rect(Rect::new(1900, 1900, 2300, 2200), &[0.8, 0.3, 0.5, 1.0]);
    bg_s.fill_rect(Rect::new(0, 0, 200, 200), &[0.2, 0.7, 0.9, 1.0]);

    let mut top = Layer::raster("Top", fmt);
    let top_s = top.surface_mut().unwrap();
    top_s.fill_rect(Rect::new(1950, 1950, 2250, 2150), &[0.4, 0.9, 0.2, 0.75]);
    let mut lm = LayerMask::hide_all();
    lm.surface.fill_rect(Rect::new(2000, 2000, 2200, 2120), &[0.6]);
    top.mask = Some(lm);

    let mut alpha = Surface::new(PixelFormat::GRAY8);
    alpha.fill_rect(Rect::new(2020, 2020, 2100, 2100), &[0.85]);
    doc.channels.push(AlphaChannel::new("A1", alpha));

    let mut sel_surf = Surface::new(PixelFormat::GRAY8);
    sel_surf.fill_rect(Rect::new(2030, 2030, 2150, 2150), &[0.5]);
    doc.selection = Some(sel_surf);

    let top_id = top.id;
    doc.layers.push(bg);
    doc.layers.push(top);
    s.add_document(doc, None);
    s.edit("select top", |_, active| {
        *active = Some(top_id);
        Ok(())
    })
    .unwrap();
    s
}

/// Reference whole-image calculation using `ResolvedSource::planes` directly, for equivalence checks.
fn whole_image_reference(s: &Session, p: &Value) -> Vec<f32> {
    let cmd = "image.calculations";
    let blending = Blending::parse(p).unwrap();
    let opacity = p.get("opacity").and_then(Value::as_f64).unwrap_or(100.0).clamp(0.0, 100.0) as f32 / 100.0;
    let spec1 = source_spec(p, "source1", "source1").unwrap_or_else(|| json!({}));
    let spec2 = source_spec(p, "source2", "source2").unwrap_or_else(|| json!({}));
    let s1 = resolve_source(s, &spec1, cmd, true).unwrap().planes(cmd).unwrap().remove(0);
    let s2 = resolve_source(s, &spec2, cmd, true).unwrap().planes(cmd).unwrap().remove(0);
    let mask = mask_plane(s, p, cmd).unwrap();
    s2.iter()
        .zip(&s1)
        .enumerate()
        .map(|(i, (&b, &t))| (b + (blending.apply(b, t) - b) * opacity * mask.as_ref().map_or(1.0, |m| m[i])).clamp(0.0, 1.0))
        .collect()
}

#[test]
fn multi_band_matches_whole_image_across_modes_sources_and_results() {
    let cases = [
        (
            TestResultKind::NewChannel,
            json!({
                "source1": {"layer": "merged", "channel": "composite"},
                "source2": {"layer": "Background", "channel": "red"},
                "blending": "multiply",
                "opacity": 80,
                "result": "newChannel",
            }),
        ),
        (
            TestResultKind::Selection,
            json!({
                "source1": {"layer": "Top", "channel": "transparency", "invert": true},
                "source2": {"layer": "Top", "channel": "mask"},
                "blending": "add",
                "scale": 2.0,
                "offset": 10,
                "mask": {"channel": "A1"},
                "result": "selection",
            }),
        ),
        (
            TestResultKind::NewDocument,
            json!({
                "source1": {"channel": "selection"},
                "source2": {"layer": "Background", "channel": "green"},
                "blending": "subtract",
                "scale": 1.5,
                "offset": 64,
                "result": "newDocument",
            }),
        ),
    ];

    // Probe points straddling the 2048 px seam in X and Y, plus origin and far edge.
    let probes = [(50, 50), (2047, 2047), (2048, 2047), (2047, 2048), (2048, 2048), (2100, 2100), (2299, 2199)];

    for (idx, (kind, params)) in cases.iter().enumerate() {
        let mut s = make_multi_band_session();
        let w = s.active().unwrap().doc.size.width as usize;
        let expected = whole_image_reference(&s, params);
        let res = s.execute("image.calculations", params.clone()).unwrap();
        let doc = &s.active().unwrap().doc;
        let (surface, invert) = match kind {
            TestResultKind::NewChannel => (&doc.channels[res["channel"].as_u64().unwrap() as usize].surface, false),
            TestResultKind::Selection => (doc.selection.as_ref().unwrap(), false),
            TestResultKind::NewDocument => (&doc.channels[0].surface, true),
        };
        for (x, y) in probes {
            let want = expected[y as usize * w + x as usize];
            let raw = surface.sample_channel(x, y, 0);
            let got = if invert { 1.0 - raw } else { raw };
            assert!((got - want).abs() <= 1.0 / 255.0 + 1e-5, "case {idx} at ({x}, {y}): got {got}, want {want}");
        }
    }
}

#[test]
fn allocation_failure_leaves_document_unchanged() {
    let mut s = make_gigapixel_session();
    let before = s.active().unwrap().doc.clone();
    let history_before = s.active().unwrap().history.entries();
    crate::allocation::fail_next_for_test();
    let err = s.execute(
        "image.calculations",
        json!({
            "source1": {"layer": "Top", "channel": "red"},
            "source2": {"layer": "Base", "channel": "red"},
            "blending": "multiply",
            "result": "newChannel",
        }),
    );
    assert!(err.is_err(), "simulated allocation failure must return an error");
    assert_eq!(s.active().unwrap().doc, before, "failed calculations must leave document unchanged");
    assert_eq!(s.active().unwrap().history.entries(), history_before, "failed calculations must not add a history step");
}

#[test]
fn oversized_canvas_is_refused_before_allocating() {
    let mut s = crate::session();
    let mut doc = Document::new("huge", Size::new(300_000, 300_000), ColorMode::Rgb, SampleType::U8);
    doc.layers.push(Layer::raster("Base", doc.pixel_format()));
    s.add_document(doc, None);
    let before = s.active().unwrap().doc.clone();
    let err = s.execute(
        "image.calculations",
        json!({
            "source1": {"layer": "Base", "channel": "red"},
            "source2": {"layer": "Base", "channel": "green"},
            "blending": "multiply",
            "result": "newChannel",
        }),
    );
    assert!(err.is_err(), "300000x300000 output channel exceeds MAX_LAYER_BYTES and must be refused");
    assert_eq!(s.active().unwrap().doc, before, "refused calculations must leave document unchanged");
}

#[test]
fn visible_adjustment_layer_matches_whole_image_across_empty_and_populated_chunks() {
    use photocraft_doc::{Adjustment, LayerContent};

    let mut s = crate::session();
    // 2300 x 2200 crosses the 2048 px chunk boundary; the raster layer only populates the
    // top-left chunk (0..2048, 0..2048), leaving the other 3 chunks empty of raster tiles.
    let mut doc = Document::new("adj-multiband", Size::new(2300, 2200), ColorMode::Rgb, SampleType::U8);
    let mut base = Layer::raster("Base", doc.pixel_format());
    base.surface_mut().unwrap().fill_rect(Rect::new(100, 100, 200, 200), &[0.2, 0.4, 0.6, 1.0]);
    doc.layers.push(base);
    doc.layers.push(Layer::new("Invert", LayerContent::Adjustment(Adjustment::Invert)));
    s.add_document(doc, None);

    let probes = [(150, 150), (500, 500), (2047, 500), (2048, 500), (500, 2048), (2200, 2100)];
    for channel in ["composite", "red"] {
        let params = json!({
            "source1": {"layer": "merged", "channel": channel},
            "source2": {"layer": "merged", "channel": channel},
            "blending": "normal",
            "result": "newChannel",
        });
        let w = s.active().unwrap().doc.size.width as usize;
        let expected = whole_image_reference(&s, &params);
        let res = s.execute("image.calculations", params).unwrap();
        let idx = res["channel"].as_u64().unwrap() as usize;
        let surface = &s.active().unwrap().doc.channels[idx].surface;
        for (x, y) in probes {
            let want = expected[y as usize * w + x as usize];
            let got = surface.sample_channel(x, y, 0);
            assert!((got - want).abs() <= 1.0 / 255.0 + 1e-5, "{channel} at ({x}, {y}): got {got}, want {want}");
        }
        if channel == "red" {
            // Populated pixel (red 0.2) must be inverted to 0.8; transparent pixel stays 0.0.
            assert!((surface.sample_channel(150, 150, 0) - 0.8).abs() <= 1.0 / 255.0);
            assert!(surface.sample_channel(2200, 2100, 0).abs() <= 1.0 / 255.0);
        }
    }
}
