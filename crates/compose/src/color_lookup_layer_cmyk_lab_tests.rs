//! #25617: a Color Lookup layer's 3D LUT is an RGB table. In CMYK and Lab documents the layer
//! keeps it but leaves the composite unchanged; RGB documents apply it as before.

use std::sync::Arc;

use photocraft_color::{ColorMode, SampleType};
use photocraft_doc::Adjustment;
use photocraft_geom::Rect;

use crate::Buffer;
use crate::adjust::{Transfer, apply_in};

/// A 2-point LUT that inverts every channel.
fn inverting() -> Adjustment {
    let n = 2usize;
    let table: Vec<f32> = (0..n * n * n).flat_map(|i| [1.0 - (i % n) as f32, 1.0 - ((i / n) % n) as f32, 1.0 - (i / (n * n)) as f32]).collect();
    Adjustment::ColorLookup { name: "Inverted".into(), lut: Some(Arc::new(table)), size: 2, tetrahedral: false, dither: false, source: None }
}

fn run(mode: ColorMode) -> ([f32; 4], [f32; 4]) {
    let before = [200.0 / 255.0, 50.0 / 255.0, 50.0 / 255.0, 1.0];
    let mut buf = Buffer { rect: Rect { x0: 0, y0: 0, x1: 1, y1: 1 }, px: vec![before] };
    apply_in(&inverting(), &mut buf, Transfer::Srgb, Some(SampleType::U8), mode);
    (before, buf.px[0])
}

#[test]
fn cmyk_and_lab_leave_the_pixels_unchanged() {
    for mode in [ColorMode::Cmyk, ColorMode::Lab] {
        let (before, after) = run(mode);
        assert_eq!(after, before, "{mode:?}");
    }
}

#[test]
fn rgb_still_applies_the_lut() {
    let (before, after) = run(ColorMode::Rgb);
    assert!((after[0] - (1.0 - before[0])).abs() < 0.01, "{after:?}");
}
