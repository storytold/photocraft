//! Trace Contour: which pixels the line takes on either side of an edge, at the level itself, and next to pure white
//! (#32261, #32262), what it does in Lab (#32264) and next to transparency (#32266).

use super::*;

const LOWER: bool = false;
const UPPER: bool = true;

/// The columns with a line in the first row of a picture 256 px wide whose column x holds the light `light(x)` (0 to 255).
fn lines(mode: ColorMode, sample: SampleType, light: impl Fn(i32) -> i32, level: f32, upper: bool) -> Vec<i32> {
    let canvas = Rect::new(0, 0, 256, 4);
    let mut s = Surface::new(PixelFormat::new(mode, sample, false));
    let ink = mode == ColorMode::Cmyk;
    let channels = s.format().channels();
    for x in 0..256 {
        let v = light(x) as f32 / 255.0;
        s.fill_rect(Rect::new(x, 0, x + 1, 4), &vec![if ink { 1.0 - v } else { v }; channels]);
    }
    let out = apply(&s, &FilterParams::TraceContour { level, upper }, canvas, canvas, None);
    let row = out.read_region(canvas);
    // A line is black, or 100 % of every ink, and everything else is white paper.
    let dark = |x: i32| {
        let px = &row[x as usize * channels..][..channels];
        assert!(px.iter().all(|v| *v == px[0] && (*v == 0.0 || *v == 1.0)), "{x}: {px:?}");
        (px[0] == 0.0) != ink
    };
    (0..256).filter(|x| dark(*x)).collect()
}

const DEPTHS: [SampleType; 3] = [SampleType::U8, SampleType::U16, SampleType::F32];

#[test]
fn a_pixel_at_the_level_carries_the_line_of_both_edges() {
    for mode in [ColorMode::Rgb, ColorMode::Grayscale, ColorMode::Cmyk] {
        for sample in DEPTHS {
            for level in [1, 100, 128, 254] {
                assert_eq!(lines(mode, sample, |x| x, level as f32, LOWER), [level], "{mode:?} {sample:?} Lower at {level}");
                // In 8 bits the pure white end of the ramp has a line of its own.
                let white = (sample == SampleType::U8).then_some(255);
                let want: Vec<i32> = [level].into_iter().chain(white).collect();
                assert_eq!(lines(mode, sample, |x| x, level as f32, UPPER), want, "{mode:?} {sample:?} Upper at {level}");
            }
            assert_eq!(lines(mode, sample, |x| x, 0.0, LOWER), [0; 0], "{mode:?} {sample:?}: nothing is below 0");
            assert_eq!(lines(mode, sample, |_| 90, 90.0, LOWER), [0; 0], "{mode:?} {sample:?}: a flat area has no line");
            assert_eq!(lines(mode, sample, |_| 255, 90.0, UPPER), [0; 0], "{mode:?} {sample:?}: a white area has no line");
        }
    }
}

/// On a scale of 0 to 32768 level 128 is 16448, which is 32895 of 65535 here and not 32896.
#[test]
fn a_16_bit_value_from_a_scale_to_32768_is_at_its_level() {
    let canvas = Rect::new(0, 0, 256, 1);
    let mut s = Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::U16, false));
    for x in 0..256 {
        s.fill_rect(Rect::new(x, 0, x + 1, 1), &[(x as f32 / 255.0 * 32768.0).round() / 32768.0]);
    }
    // Stored one step below the level, on it, and one step above it.
    for level in [128, 100, 127] {
        for upper in [LOWER, UPPER] {
            let out = apply(&s, &FilterParams::TraceContour { level: level as f32, upper }, canvas, canvas, None);
            let dark: Vec<i32> = (0..256).filter(|x| out.pixel(*x, 0)[0] == 0.0).collect();
            assert_eq!(dark, [level], "upper {upper}");
        }
    }
}

/// A 32-bit value is compared with the level as it is: the allowance for 16-bit rounding does not move the line.
#[test]
fn a_32_bit_value_near_the_level_is_not_rounded_onto_it() {
    let canvas = Rect::new(0, 0, 3, 1);
    let t = 128.0 / 255.0;
    let mut s = Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::F32, false));
    for (x, v) in [t - 3e-5, t - 1e-5, t + 1e-5].into_iter().enumerate() {
        s.fill_rect(Rect::new(x as i32, 0, x as i32 + 1, 1), &[v]);
    }
    let dark = |upper| {
        let out = apply(&s, &FilterParams::TraceContour { level: 128.0, upper }, canvas, canvas, None);
        (0..3).filter(|x| out.pixel(*x, 0)[0] == 0.0).collect::<Vec<i32>>()
    };
    assert_eq!(dark(LOWER), [2]);
    assert_eq!(dark(UPPER), [1]);
}

#[test]
fn upper_also_takes_pure_white_in_8_bits() {
    let step = |x: i32| if x < 32 { 0 } else { 255 };
    let grey_step = |x: i32| if x < 32 { 0 } else { 254 };
    for sample in DEPTHS {
        assert_eq!(lines(ColorMode::Rgb, sample, step, 128.0, LOWER), [32], "{sample:?}");
        let upper = lines(ColorMode::Rgb, sample, step, 128.0, UPPER);
        assert_eq!(upper, if sample == SampleType::U8 { vec![31, 32] } else { vec![31] }, "{sample:?}");
        assert_eq!(lines(ColorMode::Rgb, sample, grey_step, 128.0, UPPER), [31], "{sample:?}: 254 is not white");
    }
    // At level 255 nothing lies above it, so only the white pixels are left.
    let at_white = |upper| lines(ColorMode::Rgb, SampleType::U8, step, 255.0, upper);
    assert_eq!(at_white(UPPER), at_white(LOWER));
    assert_eq!(at_white(UPPER), [32]);
}

#[test]
fn in_lab_the_line_is_black_on_white_and_the_colour_stays() {
    let canvas = Rect::new(0, 0, 64, 4);
    for sample in DEPTHS {
        for (a, b) in [(128.0 / 255.0, 128.0 / 255.0), (0.8, 0.2)] {
            let mut s = Surface::new(PixelFormat::new(ColorMode::Lab, sample, false));
            s.fill_rect(canvas, &[0.0, a, b]);
            s.fill_rect(Rect::new(32, 0, 64, 4), &[1.0, b, a]);
            let out = apply(&s, &FilterParams::TraceContour { level: 128.0, upper: LOWER }, canvas, canvas, None);
            for x in 0..64 {
                let (before, after) = (s.pixel(x, 1), out.pixel(x, 1));
                assert_eq!(after[0], if x == 32 { 0.0 } else { 1.0 }, "{sample:?}, {x}: lightness");
                assert_eq!(after[1..], before[1..], "{sample:?}, {x}: a and b");
            }
        }
    }
}

#[test]
fn a_layer_has_no_line_where_it_ends_at_transparency() {
    let (canvas, square) = (Rect::new(0, 0, 64, 64), Rect::new(16, 16, 48, 48));
    for sample in DEPTHS {
        for (alpha, hidden) in [(1.0, 0.0), (1.0, 1.0), (128.0 / 255.0, 0.0), (128.0 / 255.0, 1.0)] {
            for upper in [LOWER, UPPER] {
                // A red square, then the same with a green right half.
                for halves in [false, true] {
                    let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, sample, true));
                    s.fill_rect(canvas, &[hidden, hidden, hidden, 0.0]);
                    s.fill_rect(square, &[1.0, 0.0, 0.0, alpha]);
                    if halves {
                        s.fill_rect(Rect::new(32, 16, 48, 48), &[0.0, 1.0, 0.0, alpha]);
                    }
                    let out = apply(&s, &FilterParams::TraceContour { level: 128.0, upper }, canvas, canvas, None);
                    for (x, y) in (0..64).flat_map(|y| (0..64).map(move |x| (x, y))) {
                        let (before, after) = (s.pixel(x, y), out.pixel(x, y));
                        assert_eq!(after[3], before[3], "({x}, {y}): alpha");
                        let line = halves && (31..33).contains(&x);
                        assert!(after[3] == 0.0 || (after[..3] == [1.0; 3]) != line, "{sample:?}, {hidden}, upper {upper}, ({x}, {y}): {after:?}");
                    }
                }
            }
        }
    }
}
