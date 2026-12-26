//! #25617: a Color Lookup layer's 3D LUT is an RGB table. In 8-bit CMYK and Lab documents the layer
//! keeps it but leaves the composite unchanged; RGB documents, and the 16-bit and 32-bit depths nobody measured, apply it as before.

use std::sync::Arc;

use photocraft_color::{ColorMode, SampleType};
use photocraft_doc::Adjustment;
use photocraft_geom::Rect;

use crate::Buffer;
use crate::adjust::{Transfer, apply_in, color_lookup_unapplied};

/// A 2-point LUT that inverts every channel.
fn inverting() -> Adjustment {
    let n = 2usize;
    let table: Vec<f32> = (0..n * n * n).flat_map(|i| [1.0 - (i % n) as f32, 1.0 - ((i / n) % n) as f32, 1.0 - (i / (n * n)) as f32]).collect();
    Adjustment::ColorLookup { name: "Inverted".into(), lut: Some(Arc::new(table)), size: 2, tetrahedral: false, dither: false, source: None }
}

const BEFORE: [f32; 4] = [200.0 / 255.0, 50.0 / 255.0, 50.0 / 255.0, 1.0];

fn run(mode: ColorMode, depth: SampleType) -> [f32; 4] {
    let mut buf = Buffer { rect: Rect { x0: 0, y0: 0, x1: 1, y1: 1 }, px: vec![BEFORE] };
    apply_in(&inverting(), &mut buf, Transfer::Srgb, Some(depth), mode);
    buf.px[0]
}

#[test]
fn cmyk_and_lab_leave_the_pixels_unchanged_at_8_bit() {
    for mode in [ColorMode::Cmyk, ColorMode::Lab] {
        assert_eq!(run(mode, SampleType::U8), BEFORE, "{mode:?}");
        assert!(color_lookup_unapplied(&inverting(), Some(SampleType::U8), mode), "{mode:?}");
    }
}

#[test]
fn rgb_still_applies_the_lut_on_every_channel() {
    let after = run(ColorMode::Rgb, SampleType::U8);
    for c in 0..3 {
        assert!((after[c] - (1.0 - BEFORE[c])).abs() < 0.01, "channel {c}: {after:?}");
    }
    assert_eq!(after[3], BEFORE[3], "alpha is untouched");
    assert!(!color_lookup_unapplied(&inverting(), Some(SampleType::U8), ColorMode::Rgb));
}

/// 16-bit and 32-bit CMYK and Lab documents are not measured: they keep applying the LUT as they did (#25617).
#[test]
fn cmyk_and_lab_keep_applying_the_lut_at_the_depths_not_measured() {
    for depth in [SampleType::U16, SampleType::F32] {
        let rgb = run(ColorMode::Rgb, depth);
        assert_ne!(rgb, BEFORE, "{depth:?}: the LUT changes the pixel");
        for mode in [ColorMode::Cmyk, ColorMode::Lab] {
            assert_eq!(run(mode, depth), rgb, "{mode:?} {depth:?}");
            assert!(!color_lookup_unapplied(&inverting(), Some(depth), mode), "{mode:?} {depth:?}");
        }
    }
}
