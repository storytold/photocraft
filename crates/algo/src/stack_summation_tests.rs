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
        for (got, want) in [(levels(out[0]), [201, 218, 255]), (levels(out[1]), [255, 253, 241])] {
            assert!(got.iter().zip(want).all(|(g, w)| (g - w).abs() <= 1), "16 bit {sixteen}: {got:?} vs {want:?}");
        }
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
    for mode in [Stat::Maximum, Stat::Minimum, Stat::Mean, Stat::Median, Stat::Range] {
        let bits = |px: Vec<[f32; 4]>| px.into_iter().map(|p| p.map(f32::to_bits)).collect::<Vec<_>>();
        assert_eq!(bits(combine(&layers, mode, Depth::Integer)), bits(combine(&layers, mode, Depth::Float)), "{mode:?}");
    }
}
