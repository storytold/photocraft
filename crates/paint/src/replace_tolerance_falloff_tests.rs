//! #11916: colours near the Tolerance limit are only partly replaced, fading over the whole
//! range, as the reference application measures.

use super::*;
use crate::{BrushSettings, StrokePoint};
use photocraft_color::PixelFormat;

/// Eight 100 px blocks at y 300..600, block i = (200, 40 + 20 i, 40); a 40 px hard round tip
/// swept from x 50 to `end_x` at y 450 in Color mode with blue, Sampling Once, Discontiguous.
fn blocks_after(tolerance: f32, end_x: f64) -> Vec<[f32; 3]> {
    let fmt = PixelFormat::RGBA8;
    let mut s = Surface::new(fmt);
    for i in 0..8 {
        let c = [200.0 / 255.0, (40.0 + 20.0 * i as f32) / 255.0, 40.0 / 255.0, 1.0];
        s.fill_rect(Rect::new(100 * i, 300, 100 * i + 100, 600), &photocraft_raster::from_rgba(&fmt, c));
    }
    let stroke = Stroke {
        brush: BrushSettings { size: 40.0, hardness: 1.0, spacing: 0.25, pressure_size: false, ..Default::default() },
        points: vec![StrokePoint::new(50.0, 450.0, 1.0), StrokePoint::new(end_x, 450.0, 1.0)],
    };
    let rs = ReplaceSettings {
        mode: ReplaceMode::Color,
        sampling: Sampling::Once,
        limits: Limits::Discontiguous,
        tolerance: tolerance / 100.0,
        anti_alias: true,
        color: [0.0, 0.0, 1.0, 1.0],
        ..Default::default()
    };
    apply_color_replacement(&mut s, &stroke, &rs, None, false).expect("the stroke fits");
    (0..8).map(|i| s.rgba(100 * i + 50, 450)).map(|c| [c[0] * 255.0, c[1] * 255.0, c[2] * 255.0]).collect()
}

fn untouched(i: usize) -> [f32; 3] {
    [200.0, 40.0 + 20.0 * i as f32, 40.0]
}

#[test]
fn the_tolerance_fades_over_its_whole_range() {
    // The reference's table for a stroke from x 50 to 750; None = untouched. Block 7's centre is
    // the stroke's end, where the reference's value depends on where its last dabs land, so
    // block 7 is checked below with a stroke that runs past it.
    let table: [(f32, [Option<[f32; 3]>; 7]); 4] = [
        (10.0, [Some([71.0, 71.0, 255.0]), Some([122.0, 74.0, 183.0]), None, None, None, None, None]),
        (30.0, [Some([71.0, 71.0, 255.0]), Some([85.0, 85.0, 254.0]), Some([102.0, 95.0, 242.0]), Some([141.0, 106.0, 181.0]), None, None, None]),
        (
            50.0,
            [
                Some([71.0, 71.0, 255.0]),
                Some([85.0, 85.0, 255.0]),
                Some([97.0, 96.0, 254.0]),
                Some([114.0, 110.0, 247.0]),
                Some([132.0, 120.0, 226.0]),
                Some([157.0, 137.0, 180.0]),
                Some([188.0, 156.0, 92.0]),
            ],
        ),
        (
            100.0,
            [
                Some([71.0, 71.0, 255.0]),
                Some([85.0, 85.0, 255.0]),
                Some([99.0, 99.0, 255.0]),
                Some([111.0, 111.0, 255.0]),
                Some([123.0, 123.0, 254.0]),
                Some([138.0, 137.0, 251.0]),
                Some([151.0, 149.0, 246.0]),
            ],
        ),
    ];
    for (tol, row) in table {
        let got = blocks_after(tol, 750.0);
        for (i, want) in row.iter().enumerate() {
            let want = want.unwrap_or_else(|| untouched(i));
            let within = if row[i].is_some() { 6.0 } else { 0.5 };
            for k in 0..3 {
                assert!((got[i][k] - want[k]).abs() <= within, "tolerance {tol}, block {i}: {:?}, expected {want:?}", got[i]);
            }
        }
    }
    // Block 7 lies outside Tolerance 50 and below. At 100 a stroke on to x 790 leaves its centre
    // only partly replaced: the reference measures 166,165,238 there.
    assert_eq!(blocks_after(50.0, 750.0)[7].map(f32::round), untouched(7));
    let b7 = blocks_after(100.0, 790.0)[7];
    for (k, want) in [166.0, 165.0, 238.0].into_iter().enumerate() {
        assert!((b7[k] - want).abs() <= 6.0, "tolerance 100, block 7: {b7:?}, expected 166,165,238");
    }
}

/// A click on the border between red above and block 1 below samples red: the red is replaced
/// fully, block 1 only partly (the reference: 67,67,255 and 157,68,119).
#[test]
fn a_border_click_partly_replaces_the_neighbouring_colour() {
    let fmt = PixelFormat::RGBA8;
    let mut s = Surface::new(fmt);
    s.fill_rect(Rect::new(0, 0, 200, 450), &photocraft_raster::from_rgba(&fmt, [220.0 / 255.0, 30.0 / 255.0, 30.0 / 255.0, 1.0]));
    s.fill_rect(Rect::new(0, 450, 200, 600), &photocraft_raster::from_rgba(&fmt, [200.0 / 255.0, 60.0 / 255.0, 40.0 / 255.0, 1.0]));
    let stroke = Stroke {
        brush: BrushSettings { size: 40.0, hardness: 1.0, spacing: 0.25, pressure_size: false, ..Default::default() },
        points: vec![StrokePoint::new(100.0, 449.5, 1.0)],
    };
    let rs = ReplaceSettings {
        mode: ReplaceMode::Color,
        sampling: Sampling::Continuous,
        limits: Limits::Contiguous,
        tolerance: 0.3,
        color: [0.0, 0.0, 1.0, 1.0],
        ..Default::default()
    };
    apply_color_replacement(&mut s, &stroke, &rs, None, false).expect("the stroke fits");
    let (red, below) = (s.rgba(100, 440).map(|v| v * 255.0), s.rgba(100, 455).map(|v| v * 255.0));
    assert!(red[0] < 75.0 && red[2] > 250.0, "red replaced fully: {red:?}");
    assert!(below[0] > 120.0 && below[0] < 199.0 && below[2] > 41.0, "block 1 partly replaced: {below:?}");
}

/// #33074: channels that move in opposite directions add up against the Tolerance. One click per
/// row on a flat patch, sampling the background swatch.
#[test]
fn opposite_channel_changes_add_up_against_the_tolerance() {
    let (gray, red) = ([120.0, 120.0, 120.0], [200.0, 40.0, 40.0]);
    // (Tolerance, swatch, patch, the reference's result). An unchanged patch is outside the
    // Tolerance, though none of its channels alone is.
    let table = [
        (30.0, gray, [170.0, 170.0, 170.0], [167.0, 167.0, 201.0]),
        (30.0, gray, [190.0, 190.0, 190.0], [189.0, 189.0, 196.0]),
        (30.0, gray, [170.0, 145.0, 120.0], [158.0, 142.0, 170.0]),
        (30.0, gray, [150.0, 90.0, 120.0], [137.0, 91.0, 151.0]),
        (30.0, gray, [156.0, 84.0, 120.0], [152.0, 85.0, 129.0]),
        (30.0, gray, [100.0, 160.0, 100.0], [105.0, 151.0, 136.0]),
        (30.0, gray, [145.0, 70.0, 145.0], [143.0, 70.0, 148.0]),
        (30.0, gray, [165.0, 75.0, 120.0], [165.0, 75.0, 120.0]),
        (30.0, gray, [180.0, 100.0, 120.0], [180.0, 100.0, 120.0]),
        (30.0, gray, [180.0, 60.0, 120.0], [180.0, 60.0, 120.0]),
        (30.0, gray, [120.0, 190.0, 105.0], [120.0, 190.0, 105.0]),
        // Tolerance 100 does not take every colour either.
        (100.0, red, [80.0, 160.0, 40.0], [82.0, 157.0, 53.0]),
        (100.0, red, [70.0, 170.0, 40.0], [70.0, 170.0, 40.0]),
    ];
    let fmt = PixelFormat::RGBA8;
    let unit = |c: [f32; 3]| [c[0] / 255.0, c[1] / 255.0, c[2] / 255.0, 1.0];
    for (tolerance, swatch, patch, want) in table {
        let mut s = Surface::new(fmt);
        s.fill_rect(Rect::new(0, 0, 60, 60), &photocraft_raster::from_rgba(&fmt, unit(patch)));
        let stroke = Stroke {
            brush: BrushSettings { size: 40.0, hardness: 1.0, spacing: 0.25, pressure_size: false, ..Default::default() },
            points: vec![StrokePoint::new(30.0, 30.0, 1.0)],
        };
        let rs = ReplaceSettings {
            sampling: Sampling::BackgroundSwatch,
            tolerance: tolerance / 100.0,
            color: [0.0, 0.0, 1.0, 1.0],
            background: unit(swatch),
            ..Default::default()
        };
        apply_color_replacement(&mut s, &stroke, &rs, None, false).expect("the stroke fits");
        let got = s.rgba(30, 30).map(|v| (v * 255.0).round());
        let within = if want == patch { 0.0 } else { 4.0 };
        for (g, w) in got.iter().zip(want) {
            assert!((g - w).abs() <= within, "tolerance {tolerance}, {patch:?} against {swatch:?}: {got:?}, expected {want:?}");
        }
    }
}
