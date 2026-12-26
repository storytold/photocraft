//! #30254: NTSC Colors changes only strongly saturated colours, as the reference application does,
//! and scales a changed colour toward black (in an RGB document all channels by one factor, so
//! none gets brighter). Measured values from the issue.

use photocraft_color::{PixelFormat, SampleType};

use super::*;

fn surface(depth: SampleType, pixels: &[[f32; 4]]) -> (Surface, Rect) {
    let area = Rect::new(0, 0, 1, pixels.len() as i32);
    let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, depth, true));
    let data: Vec<f32> = pixels.iter().flatten().copied().collect();
    s.write_region(area, &data);
    (s, area)
}

fn ntsc(depth: SampleType, pixels: &[[f32; 4]]) -> Vec<Vec<f32>> {
    let (s, area) = surface(depth, pixels);
    let out = apply(&s, &FilterParams::NtscColors, area, area, None);
    (area.y0..area.y1).map(|y| out.pixel(0, y)).collect()
}

fn level(v: f32) -> i32 {
    (v * 255.0).round() as i32
}

fn rgb8(p: [i32; 3]) -> [f32; 4] {
    [p[0] as f32 / 255.0, p[1] as f32 / 255.0, p[2] as f32 / 255.0, 1.0]
}

/// The issue's table: input → output, 8 bit.
const MEASURED: [([i32; 3], [i32; 3]); 14] = [
    ([255, 0, 0], [181, 0, 0]),
    ([0, 255, 0], [0, 210, 0]),
    ([0, 255, 255], [0, 181, 181]),
    ([255, 0, 255], [210, 0, 210]),
    ([182, 0, 0], [181, 0, 0]),
    ([255, 0, 3], [197, 0, 2]),
    ([255, 0, 5], [201, 0, 4]),
    ([0, 0, 255], [0, 0, 255]),
    ([255, 255, 0], [255, 255, 0]),
    ([255, 128, 0], [255, 128, 0]),
    ([255, 255, 255], [255, 255, 255]),
    ([0, 0, 0], [0, 0, 0]),
    ([128, 128, 128], [128, 128, 128]),
    ([181, 0, 0], [181, 0, 0]),
];

#[test]
fn eight_bit_gives_the_measured_levels() {
    let pixels: Vec<[f32; 4]> = MEASURED.iter().map(|(input, _)| rgb8(*input)).collect();
    let out = ntsc(SampleType::U8, &pixels);
    for ((input, want), got) in MEASURED.iter().zip(&out) {
        let got = [level(got[0]), level(got[1]), level(got[2])];
        assert_eq!(&got, want, "{input:?}");
    }
}

#[test]
fn no_channel_gets_brighter_and_unchanged_colours_stay_bit_exact() {
    let steps: Vec<i32> = (0..=255).step_by(15).collect();
    let mut pixels = Vec::new();
    for &r in &steps {
        for &g in &steps {
            for &b in &steps {
                pixels.push(rgb8([r, g, b]));
            }
        }
    }
    let out = ntsc(SampleType::U8, &pixels);
    let mut changed = 0;
    for (src, got) in pixels.iter().zip(&out) {
        for c in 0..3 {
            assert!(level(got[c]) <= level(src[c]), "channel {c} brighter: {src:?} -> {got:?}");
        }
        assert_eq!(got[3], 1.0);
        if got[..3] != src[..3] {
            changed += 1;
            // Scaled toward black: a zero channel stays zero.
            for c in 0..3 {
                if level(src[c]) == 0 {
                    assert_eq!(level(got[c]), 0, "{src:?} -> {got:?}");
                }
            }
        }
    }
    // Only strongly saturated colours change: a small share of the grid (about 2 % here; the reference
    // application changes 28,225 of 16.7 M colours, 0.17 %).
    assert!(changed > 0 && changed * 20 < pixels.len(), "{changed} of {} changed", pixels.len());
}

#[test]
fn sixteen_and_thirty_two_bit_use_the_measured_factors() {
    // Red, green, cyan, magenta: stored values times the measured factor.
    let cases: [([f32; 3], f32); 4] = [([1.0, 0.0, 0.0], 0.70837), ([0.0, 1.0, 0.0], 0.82416), ([0.0, 1.0, 1.0], 0.7083), ([1.0, 0.0, 1.0], 0.82443)];
    let pixels: Vec<[f32; 4]> = cases.iter().map(|(c, _)| [c[0], c[1], c[2], 1.0]).collect();
    for depth in [SampleType::U16, SampleType::F32] {
        let out = ntsc(depth, &pixels);
        for ((input, factor), got) in cases.iter().zip(&out) {
            for c in 0..3 {
                let want = input[c] * factor;
                assert!((got[c] - want).abs() <= 0.0005, "{depth:?} {input:?}: {got:?}, want factor {factor}");
            }
            assert_eq!(got[3], 1.0, "{depth:?} alpha");
        }
    }
}

/// Not measured: partly transparent pixels. The colour gets the same result as the opaque pixel
/// of the same colour, and the alpha is kept.
#[test]
fn partly_transparent_pixels_get_the_opaque_result_and_keep_alpha() {
    let colours: [[f32; 3]; 4] = [[1.0, 0.0, 0.0], [0.2, 0.3, 0.4], [0.0, 1.0, 1.0], [1.0, 1.0, 0.0]];
    for depth in [SampleType::U8, SampleType::U16, SampleType::F32] {
        let opaque: Vec<[f32; 4]> = colours.iter().map(|c| [c[0], c[1], c[2], 1.0]).collect();
        let reference = ntsc(depth, &opaque);
        for alpha in [0.0, 0.25, 0.6] {
            let (s, area) = surface(depth, &colours.map(|c| [c[0], c[1], c[2], alpha]));
            let stored_alpha = s.pixel(0, 0)[3];
            let out = apply(&s, &FilterParams::NtscColors, area, area, None);
            for (y, want) in (area.y0..area.y1).zip(&reference) {
                let got = out.pixel(0, y);
                assert_eq!(got[..3], want[..3], "{depth:?} alpha {alpha}");
                assert_eq!(got[3], stored_alpha, "{depth:?} alpha {alpha}");
            }
        }
    }
}

/// Not measured: 32-bit values below 0 or above 1. The result is finite and the alpha is kept.
#[test]
fn thirty_two_bit_values_outside_zero_to_one_stay_finite() {
    let pixels = [[-0.5, 0.2, 0.3, 0.5], [2.0, -1.0, 0.0, 1.0], [4.0, 0.0, 4.0, 1.0], [-3.0, -3.0, -3.0, 0.75], [1e6, -1e6, 0.5, 1.0], [1.5, 1.5, 1.5, 1.0]];
    let out = ntsc(SampleType::F32, &pixels);
    for (src, got) in pixels.iter().zip(&out) {
        assert!(got.iter().all(|v| v.is_finite()), "{src:?} -> {got:?}");
        assert_eq!(got[3], src[3], "{src:?} alpha");
    }
}
