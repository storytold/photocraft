//! #26642: Summation in an 8- or 16-bit document writes the sum of the 0–1 values, clipped to 1,
//! through the sRGB curve, as the reference application does (and as the statistical modes already
//! do). A 32-bit document keeps the plain sum.

use super::*;

/// The issue's three 8-bit files: left half and right half of each.
const LEFT: [[u8; 3]; 3] = [[90, 20, 250], [10, 100, 200], [50, 60, 70]];
const RIGHT: [[u8; 3]; 3] = [[100, 50, 25], [200, 200, 200], [0, 0, 0]];

fn sample(v: u8, sixteen: bool) -> f32 {
    if sixteen { f32::from(u16::from(v) * 257) / 65535.0 } else { f32::from(v) / 255.0 }
}

/// One layer per file, two pixels each (left, right).
fn layers(sixteen: bool) -> Vec<Vec<[f32; 4]>> {
    LEFT.iter().zip(RIGHT).map(|(l, r)| [*l, r].iter().map(|c| [sample(c[0], sixteen), sample(c[1], sixteen), sample(c[2], sixteen), 1.0]).collect()).collect()
}

fn levels(p: [f32; 4]) -> [i32; 3] {
    [0, 1, 2].map(|c| (p[c].clamp(0.0, 1.0) * 255.0).round() as i32)
}

#[test]
fn summation_matches_the_reference_at_8_and_16_bit() {
    for sixteen in [false, true] {
        let out = combine(&layers(sixteen), Stat::Summation, Depth::Integer);
        // Clipped by Summation itself, not left to the destination surface.
        assert!(out.iter().all(|p| p[..3].iter().all(|v| (0.0..=1.0).contains(v))), "16 bit {sixteen}: {out:?}");
        for (got, want) in [(levels(out[0]), [201, 218, 255]), (levels(out[1]), [255, 253, 241])] {
            assert!(got.iter().zip(want).all(|(g, w)| (g - w).abs() <= 1), "16 bit {sixteen}: {got:?} vs {want:?}");
        }
    }
}

/// 16-bit samples off the 8-bit grid: the clipped sum through the sRGB curve, to 16-bit precision.
#[test]
fn a_16_bit_sum_is_encoded_at_full_precision() {
    let column = [12_345u16, 23_456, 4_321];
    let layers: Vec<Vec<[f32; 4]>> = column
        .iter()
        .map(|&v| {
            let v = f32::from(v) / 65535.0;
            vec![[v, v, v, 1.0]]
        })
        .collect();
    let sum = column.iter().map(|&v| f64::from(v) / 65535.0).sum::<f64>();
    let srgb = if sum <= 0.003_130_8 { 12.92 * sum } else { 1.055 * sum.powf(1.0 / 2.4) - 0.055 };
    let got = combine(&layers, Stat::Summation, Depth::Integer)[0];
    for (c, v) in got[..3].iter().enumerate() {
        assert!((f64::from(*v) - srgb).abs() < 0.5 / 65535.0, "channel {c}: {v} vs {srgb}");
    }
}

#[test]
fn a_32_bit_document_keeps_the_plain_sum() {
    let out = combine(&layers(false), Stat::Summation, Depth::Float);
    let sum = |c: usize, side: [[u8; 3]; 3]| side.iter().map(|p| f32::from(p[c]) / 255.0).sum::<f32>();
    for c in 0..3 {
        assert!((out[0][c] - sum(c, LEFT)).abs() < 1e-6, "left channel {c}: {}", out[0][c]);
        assert!((out[1][c] - sum(c, RIGHT)).abs() < 1e-6, "right channel {c}: {}", out[1][c]);
    }
}

#[test]
fn the_other_direct_modes_keep_their_values() {
    let layers = layers(false);
    // Red channel, left and right, in 8-bit levels: the plain statistic, not encoded.
    for (mode, want) in [(Stat::Maximum, [90, 200]), (Stat::Minimum, [10, 0]), (Stat::Mean, [50, 100]), (Stat::Median, [50, 100]), (Stat::Range, [80, 200])] {
        let out = combine(&layers, mode, Depth::Integer);
        for (side, w) in want.into_iter().enumerate() {
            assert!((out[side][0] - w as f32 / 255.0).abs() < 1e-6, "{mode:?} side {side}: {} vs {w}", out[side][0] * 255.0);
        }
        let bits = |px: Vec<[f32; 4]>| px.into_iter().map(|p| p.map(f32::to_bits)).collect::<Vec<_>>();
        assert_eq!(bits(out), bits(combine(&layers, mode, Depth::Float)), "{mode:?}: the same at 8 and 32 bit");
    }
}
