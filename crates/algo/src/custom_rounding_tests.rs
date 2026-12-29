//! #27886: Filter > Other > Custom in RGB 8-bit divides in whole numbers and rounds as the reference
//! application was measured to do. Every other depth, mode and matrix keeps the exact division, and
//! so do Indexed and Multichannel documents, whose layers are RGB surfaces too.

use photocraft_color::{PixelFormat, SampleType};

use super::*;

const AREA: Rect = Rect { x0: 0, y0: 0, x1: 7, y1: 7 };
const MIDDLE: (i32, i32) = (3, 3);

/// `levels` (0 to 255) as samples, with an alpha of 0.4.
fn pixel(levels: [f32; 3]) -> [f32; 4] {
    [levels[0] / 255.0, levels[1] / 255.0, levels[2] / 255.0, 0.4]
}

fn flat(mode: ColorMode, depth: SampleType, levels: [f32; 3]) -> Surface {
    let mut s = Surface::new(PixelFormat::new(mode, depth, true));
    s.fill_rect(AREA, &pixel(levels));
    s
}

fn custom(source: &Surface, kernel: Vec<f32>, scale: f32, offset: f32) -> Surface {
    apply(source, &FilterParams::Custom { kernel, scale, offset }, AREA, AREA, None)
}

/// A matrix of zeros but for `cells` (index in reading order, weight).
fn matrix(cells: &[(usize, f32)]) -> Vec<f32> {
    let mut kernel = vec![0.0; 25];
    for &(i, weight) in cells {
        kernel[i] = weight;
    }
    kernel
}

/// The red, green and blue of a pixel, from 0 to 255.
fn levels(s: &Surface, (x, y): (i32, i32)) -> [i32; 3] {
    let p = s.pixel(x, y);
    [0, 1, 2].map(|c| (p[c] * 255.0).round() as i32)
}

/// A gray `value` filtered with `weight` in the centre.
fn centre(value: u8, weight: f32, scale: f32, offset: f32) -> i32 {
    let source = flat(ColorMode::Rgb, SampleType::U8, [f32::from(value); 3]);
    levels(&custom(&source, matrix(&[(12, weight)]), scale, offset), MIDDLE)[0]
}

#[test]
fn one_weight_in_the_centre_gives_the_measured_levels() {
    for (value, weight, scale, want) in
        [(5, 1.0, 3.0, 1), (5, 1.0, 10.0, 0), (8, 1.0, 16.0, 1), (24, 1.0, 16.0, 2), (224, 999.0, 999.0, 219), (255, 999.0, 9999.0, 0), (128, 999.0, 9999.0, 0)]
    {
        assert_eq!(centre(value, weight, scale, 0.0), want, "{value} * {weight} / {scale}");
    }
}

#[test]
fn a_block_of_nine_ones_gives_the_measured_levels_in_each_channel() {
    let mut source = flat(ColorMode::Rgb, SampleType::U8, [0.0; 3]);
    source.fill_rect(Rect::new(3, 3, 4, 4), &pixel([200.0, 100.0, 50.0]));
    let out = custom(&source, matrix(&[6, 7, 8, 11, 12, 13, 16, 17, 18].map(|i| (i, 1.0))), 9.0, 0.0);
    for y in 0..7 {
        for x in 0..7 {
            let near = (x - 3_i32).abs() <= 1 && (y - 3_i32).abs() <= 1;
            assert_eq!(levels(&out, (x, y)), if near { [22, 11, 5] } else { [0; 3] }, "{x},{y}");
        }
    }
    assert_eq!(out.pixel(3, 3)[3], source.pixel(3, 3)[3], "the alpha stays");
}

#[test]
fn weights_of_both_signs_lose_the_measured_precision_and_the_offset_comes_after() {
    let mut source = flat(ColorMode::Rgb, SampleType::U8, [200.0; 3]);
    source.fill_rect(Rect::new(4, 0, 7, 7), &pixel([208.0; 3]));
    for (offset, want) in [(0.0, 158), (-100.0, 58), (50.0, 208)] {
        let out = custom(&source, matrix(&[(12, 600.0), (13, -500.0)]), 100.0, offset);
        assert_eq!(levels(&out, MIDDLE), [want; 3], "offset {offset}");
    }
}

#[test]
fn a_negative_sum_rounds_down_and_only_the_end_result_is_clamped() {
    assert_eq!(centre(100, -999.0, 999.0, 240.0), 142, "the exact result is 140");
    assert_eq!(centre(100, 2.0, 3.0, -10.0), 56, "the exact result is 56.7");
    assert_eq!(centre(200, 2.0, 1.0, -200.0), 200, "400 is over the range until the offset is added");
}

#[test]
fn a_matrix_full_of_the_largest_weights_does_not_overflow() {
    let full = |value: f32, weight: f32, scale: f32, offset: f32| {
        levels(&custom(&flat(ColorMode::Rgb, SampleType::U8, [value; 3]), vec![weight; 25], scale, offset), MIDDLE)[0]
    };
    for (value, weight, scale, offset, want) in [
        (1.0, 999.0, 256.0, 0.0, 98),
        (1.0, -999.0, 256.0, 200.0, 102),
        (255.0, 999.0, 1.0, 0.0, 255),
        (255.0, -999.0, 1.0, 0.0, 0),
        (255.0, 999.0, 9999.0, 17.0, 17),
        (255.0, -999.0, 9999.0, 17.0, 17),
    ] {
        assert_eq!(full(value, weight, scale, offset), want, "{value}: 25 x {weight} / {scale} + {offset}");
    }
}

/// The exact division, rounded only when it is stored, is what these had before.
#[test]
fn other_depths_modes_and_fractional_matrices_keep_the_exact_division() {
    for (mode, depth) in
        [(ColorMode::Rgb, SampleType::U16), (ColorMode::Rgb, SampleType::F32), (ColorMode::Lab, SampleType::U8), (ColorMode::Lab, SampleType::U16)]
    {
        let out = custom(&flat(mode, depth, [224.0; 3]), matrix(&[(12, 999.0)]), 999.0, 0.0);
        for c in 0..3 {
            assert!((out.pixel(3, 3)[c] * 255.0 - 224.0).abs() < 0.01, "{mode:?} {depth:?}: {:?}", out.pixel(3, 3));
        }
    }
    // Grayscale without an alpha is how a channel is stored, an ink of a Multichannel document too.
    for (mode, alpha, colours) in [(ColorMode::Grayscale, true, 1), (ColorMode::Grayscale, false, 1), (ColorMode::Cmyk, true, 4)] {
        let mut source = Surface::new(PixelFormat::new(mode, SampleType::U8, alpha));
        source.fill_rect(AREA, &vec![31.0 / 255.0; source.channels()]);
        let out = custom(&source, matrix(&[(12, 999.0)]), 999.0, 0.0);
        assert_eq!(out.pixel(3, 3)[..colours], source.pixel(3, 3)[..colours], "{mode:?}, alpha {alpha}");
    }
    // 5 * 0.5 / 1.5 is 1.67; so is the same matrix in whole numbers, 5 * 1 / 3, which the rule rounds to 1.
    assert_eq!(centre(5, 0.5, 1.5, 0.0), 2);
    // A whole weight does not make up for a fractional one beside it.
    let source = flat(ColorMode::Rgb, SampleType::U8, [224.0; 3]);
    assert_eq!(levels(&custom(&source, matrix(&[(12, 998.5), (13, 0.5)]), 999.0, 0.0), MIDDLE), [224; 3]);
}

/// Indexed and Multichannel documents keep their layers in RGB 8-bit surfaces, so only the mode
/// the caller names tells them from an RGB document.
#[test]
fn indexed_and_multichannel_documents_keep_the_exact_division() {
    let source = flat(ColorMode::Rgb, SampleType::U8, [224.0; 3]);
    let run = |mode| paint::in_document_mode(mode, || levels(&custom(&source, matrix(&[(12, 999.0)]), 999.0, 0.0), MIDDLE));
    assert_eq!(run(Some(ColorMode::Rgb)), [219; 3]);
    assert_eq!(run(None), [219; 3], "no document counts as RGB");
    for mode in [ColorMode::Indexed, ColorMode::Multichannel] {
        assert_eq!(run(Some(mode)), [224; 3], "{mode:?}");
    }
    assert_eq!(run(Some(ColorMode::Rgb)), [219; 3], "the setting is restored");
}
