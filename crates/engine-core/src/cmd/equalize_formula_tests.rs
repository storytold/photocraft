use super::equalize_pixels;
use photocraft_color::SampleType::{F32, U8, U16};

fn pixel(rgb: [u8; 3]) -> [f32; 4] {
    let [r, g, b] = rgb.map(|level| f32::from(level) / 255.0);
    [r, g, b, 1.0]
}

fn check(actual: [f32; 4], expected: [u8; 3]) {
    for (sample, level) in actual.into_iter().zip(expected) {
        assert!((sample * 255.0 - f32::from(level)).abs() <= 2.0, "{actual:?} vs {expected:?}");
    }
}

#[test]
fn unequal_counts_use_the_middle_of_each_histogram_step() {
    let strips = [0, 16, 32, 48, 64, 80, 96, 112, 128, 144, 160, 176, 192, 208, 224, 240, 255];
    let colors = [[200, 50, 50], [50, 200, 50], [50, 50, 200], [255, 128, 0], [30, 60, 90], [128; 3]];
    // Each entry represents one equally sized patch, including the eleven white patches.
    let mut px: Vec<_> = strips.into_iter().map(|n| pixel([n; 3])).chain(colors.into_iter().map(pixel)).collect();
    px.resize(34, pixel([255; 3]));
    equalize_pixels(&mut px, &[1.0; 34], U8);
    for (&p, n) in px.iter().zip([0, 11, 23, 33, 64, 74, 86, 95, 111, 127, 136, 145, 155, 174, 183, 192, 255]) {
        check(p, [n; 3]);
    }
    check(px[17], [164, 47, 47]);
    check(px[20], [255, 111, 0]);
    check(px[21], [17, 58, 80]);
    check(px[33], [255; 3]);
}

#[test]
fn heavy_black_bin_and_half_selected_strip_affect_the_mapping() {
    let mut px = vec![pixel([0; 3]); 40];
    for level in [50, 100, 150, 200] {
        px.extend([pixel([level; 3]); 10]);
    }
    equalize_pixels(&mut px, &[1.0; 80], U8);
    for (&p, n) in px.iter().skip(30).step_by(10).zip([0, 116, 162, 209, 255]) {
        check(p, [n; 3]);
    }

    let mut strips: Vec<_> = (0..=9).flat_map(|i| [pixel([i * 16; 3]); 2]).collect();
    let mut cover = [1.0; 20];
    cover[17..].fill(0.0);
    equalize_pixels(&mut strips, &cover, U8);
    for (&p, n) in strips.iter().step_by(2).zip([0, 33, 66, 99, 132, 165, 197, 230, 255]) {
        check(p, [n; 3]);
    }
}

#[test]
fn sixteen_and_thirty_two_bit_documents_keep_the_end_of_step_table() {
    let mut heavy_black = vec![pixel([0; 3]); 40];
    for level in [50, 100, 150, 200] {
        heavy_black.extend([pixel([level; 3]); 10]);
    }
    let mut eight = heavy_black.clone();
    equalize_pixels(&mut eight, &[1.0; 80], U8);
    for depth in [U16, F32] {
        let mut px = heavy_black.clone();
        equalize_pixels(&mut px, &[1.0; 80], depth);
        // Each of the four grey steps holds a quarter of the pixels above black and maps to its end.
        for (&p, n) in px.iter().skip(30).step_by(10).zip([0, 64, 128, 191, 255]) {
            check(p, [n; 3]);
        }
        assert_ne!(px, eight, "{depth:?} must not use the 8-bit midpoint table");
    }
}

#[test]
fn equal_counts_spread_evenly_and_a_single_bin_stays_finite() {
    let mut px = [50, 100, 150, 200].map(|n| pixel([n; 3]));
    equalize_pixels(&mut px, &[1.0; 4], U8);
    for (p, n) in px.into_iter().zip([0, 85, 170, 255]) {
        check(p, [n; 3]);
    }
    let mut flat = [pixel([83; 3]); 2];
    equalize_pixels(&mut flat, &[1.0; 2], U8);
    assert_eq!(flat, [pixel([83; 3]); 2]);
}

#[test]
fn only_fully_transparent_pixels_are_excluded() {
    let mut px = [pixel([50; 3]), pixel([100; 3]), pixel([150; 3]), pixel([0; 3])];
    px[0][3] = 0.1;
    px[3][3] = 0.0;
    equalize_pixels(&mut px, &[1.0; 4], U8);
    check(px[0], [0; 3]);
    check(px[1], [128; 3]);
    check(px[2], [255; 3]);
    assert_eq!(px[0][3], 0.1);
    assert_eq!(px[3][3], 0.0);
}
