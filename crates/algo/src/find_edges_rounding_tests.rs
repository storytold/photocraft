//! #30262: Filter > Stylize > Find Edges in 8-bit RGB and Grayscale works in whole levels as the
//! reference application was measured to: the Sobel gradient of the levels, its length cut to a
//! whole level (not rounded), and 255 minus that. 16-bit, 32-bit, CMYK and Lab were not measured
//! and keep the exact float result.

use photocraft_color::{PixelFormat, SampleType};

use super::*;

const SIZE: i32 = 9;
const AREA: Rect = Rect { x0: 0, y0: 0, x1: SIZE, y1: SIZE };

/// A black (or, in CMYK, ink-free) surface without alpha.
fn black(mode: ColorMode, depth: SampleType) -> Surface {
    let f = PixelFormat::new(mode, depth, false);
    let mut s = Surface::new(f);
    s.fill_rect(AREA, &vec![0.0; f.channels()]);
    s
}

/// Sets every channel of pixel (x, y) to `level` / 255.
fn put(s: &mut Surface, x: i32, y: i32, level: f32) {
    let n = s.format().channels();
    s.fill_rect(Rect::new(x, y, x + 1, y + 1), &vec![level / 255.0; n]);
}

fn find_edges(s: &Surface) -> Surface {
    apply(s, &FilterParams::FindEdges, AREA, AREA, None)
}

/// Channel `c` of pixel (x, y), from 0 to 255.
fn level(s: &Surface, x: i32, y: i32, c: usize) -> i32 {
    (s.pixel(x, y)[c] * 255.0).round() as i32
}

/// A single pixel of `value` in the middle of black: (diagonal neighbour, direct neighbour) of
/// channel `c`.
fn single(mode: ColorMode, depth: SampleType, value: f32, c: usize) -> (i32, i32) {
    let mut s = black(mode, depth);
    put(&mut s, 4, 4, value);
    let out = find_edges(&s);
    (level(&out, 3, 3, c), level(&out, 4, 3, c))
}

/// The float formula of today's (and every non-8-bit) Find Edges for channel `c` at (x, y).
fn exact(s: &Surface, x: i32, y: i32, c: usize) -> f32 {
    let g = |dx: i32, dy: i32| s.pixel(x + dx, y + dy)[c];
    let gx = (g(1, -1) + 2.0 * g(1, 0) + g(1, 1)) - (g(-1, -1) + 2.0 * g(-1, 0) + g(-1, 1));
    let gy = (g(-1, 1) + 2.0 * g(0, 1) + g(1, 1)) - (g(-1, -1) + 2.0 * g(0, -1) + g(1, -1));
    1.0 - (gx * gx + gy * gy).sqrt().clamp(0.0, 1.0)
}

/// Pseudo-random levels 0 to 255 (a fixed LCG, so the test is reproducible).
fn noise(mode: ColorMode, depth: SampleType) -> Surface {
    let mut s = black(mode, depth);
    let n = s.format().channels();
    let mut state: u32 = 30262;
    for y in 0..SIZE {
        for x in 0..SIZE {
            let px: Vec<f32> = (0..n)
                .map(|_| {
                    state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    f32::from((state >> 24) as u8) / 255.0
                })
                .collect();
            s.fill_rect(Rect::new(x, y, x + 1, y + 1), &px);
        }
    }
    s
}

#[test]
fn a_single_pixel_on_black_gives_the_measured_levels_in_rgb_and_grayscale() {
    let measured = [(8.0, 244, 239), (16.0, 233, 223), (32.0, 210, 191), (64.0, 165, 127), (128.0, 74, 0)];
    for mode in [ColorMode::Rgb, ColorMode::Grayscale] {
        for (value, diagonal, direct) in measured {
            assert_eq!(single(mode, SampleType::U8, value, 0), (diagonal, direct), "{mode:?} value {value}");
        }
    }
}

#[test]
fn vertical_steps_give_the_measured_levels_on_both_sides() {
    for (step, want) in [(1.0, 251), (2.0, 247), (4.0, 239), (8.0, 223), (16.0, 191), (32.0, 127)] {
        let mut s = black(ColorMode::Rgb, SampleType::U8);
        for y in 0..SIZE {
            for x in 5..SIZE {
                put(&mut s, x, y, step);
            }
        }
        let out = find_edges(&s);
        assert_eq!((level(&out, 4, 4, 0), level(&out, 5, 4, 0)), (want, want), "step {step}");
    }
}

#[test]
fn the_corner_of_a_coloured_patch_gives_the_measured_levels() {
    let mut s = black(ColorMode::Rgb, SampleType::U8);
    s.fill_rect(Rect::new(4, 4, SIZE, SIZE), &[30.0 / 255.0, 60.0 / 255.0, 90.0 / 255.0]);
    let out = find_edges(&s);
    let rgb = |x, y| [0, 1, 2].map(|c| level(&out, x, y, c));
    assert_eq!(rgb(3, 4), [161, 66, 0], "beside the corner");
    assert_eq!(rgb(4, 4), [128, 1, 0], "the corner pixel");
}

#[test]
fn a_random_8_bit_rgb_image_equals_the_whole_level_formula() {
    let s = noise(ColorMode::Rgb, SampleType::U8);
    let out = find_edges(&s);
    let mut checked = 0;
    for y in 1..SIZE - 1 {
        for x in 1..SIZE - 1 {
            for c in 0..3 {
                let g = |dx: i32, dy: i32| level(&s, x + dx, y + dy, c);
                let gx = (g(1, -1) + 2 * g(1, 0) + g(1, 1)) - (g(-1, -1) + 2 * g(-1, 0) + g(-1, 1));
                let gy = (g(-1, 1) + 2 * g(0, 1) + g(1, 1)) - (g(-1, -1) + 2 * g(0, -1) + g(1, -1));
                let want = (255 - f64::from(gx * gx + gy * gy).sqrt().floor() as i32).max(0);
                assert_eq!(level(&out, x, y, c), want, "({x}, {y}) channel {c}");
                checked += 1;
            }
        }
    }
    assert_eq!(checked, 7 * 7 * 3);
}

/// Not measured: 16-bit and 32-bit keep the exact float result, and strong edges stay black.
#[test]
fn sixteen_and_thirty_two_bit_keep_the_float_result() {
    for (depth, tolerance) in [(SampleType::U16, 1e-4), (SampleType::F32, 1e-6)] {
        let s = noise(ColorMode::Rgb, depth);
        let out = find_edges(&s);
        for y in 1..SIZE - 1 {
            for x in 1..SIZE - 1 {
                for c in 0..3 {
                    let (got, want) = (out.pixel(x, y)[c], exact(&s, x, y, c));
                    assert!((got - want).abs() < tolerance, "{depth:?} ({x}, {y}) channel {c}: {got} vs {want}");
                }
            }
        }
        // A single pixel of 16 levels: 1 - √2 · 16 / 255 on the diagonal, not the 8-bit 233 / 255.
        let mut s = black(ColorMode::Rgb, depth);
        put(&mut s, 4, 4, 16.0);
        let out = find_edges(&s);
        let want = 1.0 - 2.0f32.sqrt() * 16.0 / 255.0;
        assert!((out.pixel(3, 3)[0] - want).abs() < tolerance, "{depth:?}: {:?}", out.pixel(3, 3));
        // A strong edge stays black.
        let (diagonal, direct) = single(ColorMode::Rgb, depth, 128.0, 0);
        assert_eq!((diagonal, direct), (74, 0), "{depth:?}");
    }
}

/// Not measured: 8-bit CMYK keeps rounding the ink to the nearest level (√2 · 16 = 22.6 → 23).
#[test]
fn eight_bit_cmyk_keeps_rounding_the_ink() {
    assert_eq!(single(ColorMode::Cmyk, SampleType::U8, 16.0, 0), (23, 32));
    assert_eq!(single(ColorMode::Cmyk, SampleType::U8, 64.0, 0), (91, 128));
}

/// Not measured: Duotone and Bitmap layers are Grayscale surfaces, but a document in those modes
/// keeps rounding to the nearest level (255 − 22.6 → 232), as Grayscale does with no document.
#[test]
fn eight_bit_duotone_and_bitmap_documents_keep_rounding_to_the_nearest_level() {
    for mode in [ColorMode::Duotone, ColorMode::Bitmap] {
        let got = paint::in_document_mode(Some(mode), || single(ColorMode::Grayscale, SampleType::U8, 16.0, 0));
        assert_eq!(got, (232, 223), "{mode:?}");
    }
    let got = paint::in_document_mode(Some(ColorMode::Grayscale), || single(ColorMode::Grayscale, SampleType::U8, 16.0, 0));
    assert_eq!(got, (233, 223), "Grayscale document");
    // The setting is restored afterwards.
    assert_eq!(single(ColorMode::Grayscale, SampleType::U8, 16.0, 0), (233, 223));
}

/// Not measured: 8-bit Lab keeps the float result rounded to the nearest level (255 − 22.6 → 232).
#[test]
fn eight_bit_lab_keeps_rounding_to_the_nearest_level() {
    assert_eq!(single(ColorMode::Lab, SampleType::U8, 16.0, 0), (232, 223));
    assert_eq!(single(ColorMode::Lab, SampleType::U8, 64.0, 0), (164, 127));
}
