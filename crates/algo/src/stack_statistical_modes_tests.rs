//! Variance, Standard Deviation, Entropy, Skewness and Kurtosis in 8- and 16-bit documents
//! (#18297): sample statistics, entropy in bits, clipped and written through the sRGB curve.
//! Expected values are the reference application's, measured on the documents in the issue.

use super::*;

/// One pixel across the five layers: an 8-bit colour and alpha, or `None` for transparent.
type Column = [Option<([u8; 3], u8)>; 5];

const FIVE: [Stat; 5] = [Stat::Variance, Stat::StandardDeviation, Stat::Entropy, Stat::Skewness, Stat::Kurtosis];
// Summation is encoded at 8 and 16 bit too since #26642 (stack_summation_tests).
const DIRECT: [Stat; 5] = [Stat::Maximum, Stat::Minimum, Stat::Mean, Stat::Median, Stat::Range];

/// An 8-bit value as a sample of an 8- or 16-bit document.
fn sample(v: u8, sixteen: bool) -> f32 {
    if sixteen { f32::from(u16::from(v) * 257) / 65535.0 } else { f32::from(v) / 255.0 }
}

/// One layer per entry of each column, one pixel per column.
fn layers(columns: &[Column], sixteen: bool) -> Vec<Vec<[f32; 4]>> {
    (0..5)
        .map(|l| {
            columns
                .iter()
                .map(|col| match col[l] {
                    Some((rgb, a)) => [sample(rgb[0], sixteen), sample(rgb[1], sixteen), sample(rgb[2], sixteen), f32::from(a) / 255.0],
                    None => [0.0; 4],
                })
                .collect()
        })
        .collect()
}

fn grey(v: u8) -> Option<([u8; 3], u8)> {
    Some(([v; 3], 255))
}

/// Columns A to F of the first test document.
fn first_document() -> Vec<Column> {
    vec![
        [grey(10), grey(20), grey(30), grey(40), grey(200)],
        [Some(([0, 50, 250], 255)), Some(([50, 100, 200], 255)), Some(([100, 150, 150], 255)), Some(([150, 200, 100], 255)), Some(([200, 250, 50], 255))],
        [grey(60), grey(90), grey(120), None, None],
        [grey(100); 5],
        [grey(0), grey(0), grey(0), grey(0), grey(255)],
        [Some(([200; 3], 128)); 5],
    ]
}

/// Columns G and H of the second test document.
fn second_document() -> Vec<Column> {
    vec![[grey(100), grey(110), grey(120), grey(130), grey(160)], [grey(155), grey(145), grey(135), grey(125), grey(95)]]
}

/// Each channel of each pixel on the 8-bit scale is within ±1 of `want`.
fn assert_levels(out: &[[f32; 4]], want: &[u8], what: &str) {
    assert_eq!(out.len(), want.len(), "{what}");
    for (i, (px, &w)) in out.iter().zip(want).enumerate() {
        for (c, v) in px.iter().take(3).enumerate() {
            let level = v * 255.0;
            assert!((level - f32::from(w)).abs() <= 1.0, "{what}: column {i} channel {c} is {level}, expected {w}");
        }
        assert_eq!(px[3], 1.0, "{what}: column {i} is opaque");
    }
}

#[test]
fn the_first_document_gives_the_reference_values_in_8_bit() {
    let layers = layers(&first_document(), false);
    for (mode, want) in [
        (Stat::Variance, [87, 88, 31, 0, 124, 0]),
        (Stat::StandardDeviation, [151, 151, 96, 0, 179, 0]),
        (Stat::Entropy, [255, 255, 255, 0, 221, 0]),
        (Stat::Skewness, [255, 0, 0, 0, 255, 0]),
        (Stat::Kurtosis, [255, 255, 255, 0, 255, 0]),
    ] {
        assert_levels(&combine(&layers, mode, Depth::Integer), &want, &format!("{mode:?}"));
    }
}

#[test]
fn the_second_document_gives_the_reference_values_in_8_and_16_bit() {
    for sixteen in [false, true] {
        let layers = layers(&second_document(), sixteen);
        assert_levels(&combine(&layers, Stat::Skewness, Depth::Integer), &[206, 0], &format!("Skewness, 16-bit {sixteen}"));
        assert_levels(&combine(&layers, Stat::Kurtosis, Depth::Integer), &[255, 255], &format!("Kurtosis, 16-bit {sixteen}"));
        let sd = combine(&layers, Stat::StandardDeviation, Depth::Integer);
        assert!((sd[0][0] * 255.0 - 85.0).abs() <= 1.0, "Standard Deviation G, 16-bit {sixteen}: {}", sd[0][0] * 255.0);
    }
}

#[test]
fn skewness_of_adjacent_16_bit_levels_is_independent_of_layer_order() {
    // The midpoint of these neighbouring levels falls between two f32 values. The
    // two equal populations have zero skew, even in the presence of a hidden layer.
    let layer = |level: u16| {
        let g = f32::from(level) / 65535.0;
        vec![[g, g, g, 1.0]]
    };
    let mut layers = vec![layer(43903), layer(43903), layer(43904), layer(43904), vec![[0.0; 4]]];
    let skew = |layers: &[Vec<[f32; 4]>]| combine(layers, Stat::Skewness, Depth::Integer)[0];
    assert_eq!(skew(&layers), [0.0, 0.0, 0.0, 1.0]);
    layers.reverse();
    assert_eq!(skew(&layers), [0.0, 0.0, 0.0, 1.0]);
    // A single high outlier one level away must still produce positive skew.
    layers[1] = layer(43903);
    assert!(skew(&layers)[0] > 0.0);
}

#[test]
fn one_sample_or_zero_spread_gives_zero() {
    let one = vec![vec![[0.2, 0.7, 0.9, 1.0]]];
    let same = vec![vec![[0.3, 0.3, 0.3, 1.0]]; 7];
    for mode in FIVE {
        assert_eq!(combine(&one, mode, Depth::Integer)[0], [0.0, 0.0, 0.0, 1.0], "{mode:?}, one sample");
        assert_eq!(combine(&same, mode, Depth::Integer)[0], [0.0, 0.0, 0.0, 1.0], "{mode:?}, equal samples");
    }
}

#[test]
fn equal_colours_at_different_alphas_give_zero() {
    // Compositing multiplies a colour by its alpha and divides it out again, so the same colour
    // comes back off by a rounding error that must not become a full-scale skewness or kurtosis.
    let noisy = [0.5_f32, 0.5 + 3.0e-8, 0.5 - 3.0e-8, 0.5 + 6.0e-8, 0.5 - 1.2e-7];
    let layers: Vec<Vec<[f32; 4]>> = noisy.iter().enumerate().map(|(i, &c)| vec![[c, c, c, (i as f32 + 1.0) / 5.0]]).collect();
    for mode in [Stat::Variance, Stat::StandardDeviation, Stat::Skewness, Stat::Kurtosis] {
        let px = combine(&layers, mode, Depth::Integer)[0];
        assert_eq!(&px[..3], &[0.0, 0.0, 0.0], "{mode:?}");
    }
}

#[test]
fn the_direct_modes_and_32_bit_documents_are_unchanged() {
    let mut columns = first_document();
    columns.extend(second_document());
    let layers = layers(&columns, false);
    let bits = |px: Vec<[f32; 4]>| px.into_iter().map(|p| p.map(f32::to_bits)).collect::<Vec<_>>();
    for mode in DIRECT {
        assert_eq!(bits(combine(&layers, mode, Depth::Integer)), bits(combine(&layers, mode, Depth::Float)), "{mode:?}");
    }
    // A 32-bit document keeps the population variance, unencoded: column A is 25000/5 levels².
    let var = combine(&layers, Stat::Variance, Depth::Float)[0][0];
    assert!((var - 5000.0 / (255.0 * 255.0)).abs() < 1e-6, "{var}");
}
