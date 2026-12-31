//! #35277: Shadows/Highlights processes large surfaces in horizontal bands so documents past the
//! 8 GiB dense working-memory limit succeed with zero seams, while impossible budgets or mid-run
//! allocation failures still fail cleanly and leave the document unchanged.

use photocraft_algo::tone::{self, ShadowsHighlights};
use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::{Surface, to_rgba};
use serde_json::json;

use super::process_shadows_highlights_surface_with;

fn paint_pattern(surf: &mut Surface, w: u32, h: u32) {
    let fmt = surf.format();
    let n = fmt.channels();
    let mut raw = Vec::with_capacity((w * h) as usize * n);
    let mut enc = [0.0f32; 8];
    for y in 0..h {
        for x in 0..w {
            let r = ((x * 7 + y * 11) % 256) as f32 / 255.0;
            let g = if y < h / 2 { 0.15 + (x as f32 / w as f32) * 0.35 } else { 0.65 + (y as f32 / h as f32) * 0.35 };
            let b = (((x * 5) ^ (y * 9)) % 256) as f32 / 255.0;
            let a = if x < 8 && y < 8 { 0.0 } else { 1.0 };
            let m = photocraft_raster::from_rgba_into(&fmt, [r, g, b, a], &mut enc);
            raw.extend_from_slice(&enc[..m]);
        }
    }
    surf.write_region(Rect::from_xywh(0, 0, w, h), &raw);
}

fn read_rgba(surf: &Surface, r: Rect) -> Vec<[f32; 4]> {
    let fmt = surf.format();
    let n = fmt.channels();
    surf.read_region(r).chunks_exact(n).map(|q| to_rgba(&fmt, q)).collect()
}

fn max_rgba_diff(a: &[[f32; 4]], b: &[[f32; 4]]) -> f32 {
    a.iter().zip(b).flat_map(|(p, q)| p.iter().zip(q).map(|(x, y)| (x - y).abs())).fold(0.0f32, f32::max)
}

#[test]
fn banded_surface_matches_whole_image_below_whole_image_dense_limit() {
    let (w, h) = (160, 128);
    let area = Rect::from_xywh(0, 0, w, h);
    let sh = ShadowsHighlights {
        shadow_amount: 55.0,
        shadow_tone: 50.0,
        shadow_radius: 30.0,
        highlight_amount: 35.0,
        highlight_tone: 45.0,
        highlight_radius: 10.0,
        color: 25.0,
        midtone: 15.0,
        black_clip: 0.5,
        white_clip: 0.5,
    };

    for fmt in [
        PixelFormat::new(ColorMode::Rgb, SampleType::U8, true),
        PixelFormat::new(ColorMode::Rgb, SampleType::U16, true),
        PixelFormat::new(ColorMode::Grayscale, SampleType::U8, true),
        PixelFormat::new(ColorMode::Lab, SampleType::U8, true),
        PixelFormat::new(ColorMode::Cmyk, SampleType::U8, false),
    ] {
        let mut whole = Surface::new(fmt);
        paint_pattern(&mut whole, w, h);
        let mut banded = whole.clone();

        // Reference: single-shot whole-image path.
        super::process_surface(&mut whole, None, &mut |px, r| tone::shadows_highlights(px, r.width() as usize, r.height() as usize, &sh)).unwrap();

        // Force small bands AND a dense limit smaller than the whole image's dense charge
        // (`w * h * (n * 8 + 32)` >= 1.3 MiB for RGBA), proving banded processing succeeds where
        // whole-image `check_dense` would refuse.
        let whole_dense_bytes = u64::from(w) * u64::from(h) * (fmt.channels() as u64 * 8 + 32);
        let tight_limit = whole_dense_bytes / 2;
        process_shadows_highlights_surface_with(&mut banded, None, &sh, None, 128 << 10, tight_limit).unwrap();

        let d = max_rgba_diff(&read_rgba(&whole, area), &read_rgba(&banded, area));
        assert!(d < 1e-4, "{fmt:?}: banded vs whole max diff {d}");
    }
}

#[test]
fn banded_surface_blends_through_selection_identically() {
    let (w, h) = (128, 96);
    let area = Rect::from_xywh(0, 0, w, h);
    let mut whole = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::U8, true));
    paint_pattern(&mut whole, w, h);
    let mut banded = whole.clone();

    let mut sel = Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::U8, false));
    let mask: Vec<f32> = (0..w * h).map(|i| if (i / w) % 16 < 10 && (i % w) > 20 { 0.75 } else { 0.0 }).collect();
    sel.write_region(area, &mask);

    let sh = ShadowsHighlights { shadow_amount: 60.0, highlight_amount: 40.0, shadow_radius: 25.0, highlight_radius: 25.0, ..Default::default() };
    super::process_surface(&mut whole, Some(&sel), &mut |px, r| tone::shadows_highlights(px, r.width() as usize, r.height() as usize, &sh)).unwrap();
    process_shadows_highlights_surface_with(&mut banded, Some(&sel), &sh, None, 96 << 10, crate::allocation::MAX_DENSE_BYTES).unwrap();

    let d = max_rgba_diff(&read_rgba(&whole, area), &read_rgba(&banded, area));
    assert!(d < 1e-4, "selection blend max diff {d}");
}

#[test]
fn banded_surface_refuses_impossible_single_band_without_changing_pixels() {
    let (w, h) = (128, 64);
    let area = Rect::from_xywh(0, 0, w, h);
    let mut surf = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::U8, true));
    paint_pattern(&mut surf, w, h);
    let before = read_rgba(&surf, area);

    let sh = ShadowsHighlights::default();
    let err = process_shadows_highlights_surface_with(&mut surf, None, &sh, None, 1024, 1024).unwrap_err();
    assert!(err.to_string().contains("working memory"), "unexpected error: {err}");
    assert_eq!(read_rgba(&surf, area), before, "surface must stay unchanged on budget refusal");
}

#[test]
fn command_leaves_document_unchanged_on_mid_run_allocation_failure() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 64, "height": 64, "background": "white"})).unwrap();
    s.edit("paint pattern", |doc, active| {
        paint_pattern(doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap(), 64, 64);
        Ok(())
    })
    .unwrap();
    let before = s.active().unwrap().doc.layers[0].surface().unwrap().read_region(Rect::from_xywh(0, 0, 64, 64));

    crate::allocation::fail_after_for_test(1);
    let err = s.execute("image.adjustments.shadowsHighlights", json!({"shadowAmount": 40, "highlightAmount": 20})).unwrap_err();
    assert!(err.to_string().contains("not enough memory"), "unexpected error: {err}");

    let after = s.active().unwrap().doc.layers[0].surface().unwrap().read_region(Rect::from_xywh(0, 0, 64, 64));
    assert_eq!(after, before, "document pixels must be untouched after allocation failure");
}

#[test]
fn band_height_does_not_collapse_to_one_row_when_fixed_memory_exceeds_target() {
    let sh = ShadowsHighlights { shadow_amount: 35.0, shadow_radius: 6.9, highlight_amount: 0.0, black_clip: 0.0, white_clip: 0.0, ..Default::default() };
    let band_h = super::choose_shadows_highlights_band_height(31, 300_000, 32, &sh, 256 << 20, crate::allocation::MAX_DENSE_BYTES);
    assert!(band_h > 1, "band height should stay > 1 when fixed memory exceeds target but fits in dense_limit (got {band_h})");
}
