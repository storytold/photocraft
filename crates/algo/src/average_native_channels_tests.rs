//! #30049: Average in CMYK and Lab averages the document's own channels, with no round trip through RGB. RGB and
//! Grayscale are unchanged.

use photocraft_color::{ColorMode, PixelFormat, SampleType};

use super::*;

const CANVAS: Rect = Rect { x0: 0, y0: 0, x1: 40, y1: 20 };

/// The issue's document: black, with 202 of its 800 pixels white (a 10 x 20 block and a 2 x 1 piece).
fn document(format: PixelFormat, black: &[f32], white: &[f32]) -> Surface {
    let mut s = Surface::new(format);
    s.fill_rect(CANVAS, black);
    s.fill_rect(Rect::new(0, 0, 10, 20), white);
    s.fill_rect(Rect::new(10, 0, 12, 1), white);
    s
}

/// Average on a layer's own pixels.
fn average(s: &Surface, selection: Option<&Surface>) -> Surface {
    apply_native_preserving_alpha_with(s, CANVAS, CANVAS, selection, &Interrupt::NONE).unwrap()
}

/// The stored 8-bit values of a pixel.
fn bytes(s: &Surface, x: i32, y: i32) -> Vec<u8> {
    s.pixel(x, y).iter().map(|v| (v * 255.).round() as u8).collect()
}

/// Lab 8-bit: L 0 and L 100 in 202 of 800 pixels give L 25.10 (stored 64), a and b stay neutral (stored 128).
#[test]
fn lab_8_bit_averages_l_and_leaves_a_and_b_neutral() {
    for alpha in [false, true] {
        let format = PixelFormat::new(ColorMode::Lab, SampleType::U8, alpha);
        let neutral = 128. / 255.;
        let (mut black, mut white) = (vec![0., neutral, neutral], vec![1., neutral, neutral]);
        if alpha {
            black.push(1.);
            white.push(1.);
        }
        let out = average(&document(format, &black, &white), None);
        for (x, y) in [(0, 0), (39, 19), (20, 10)] {
            let p = bytes(&out, x, y);
            assert!((i32::from(p[0]) - 64).abs() <= 1, "L {p:?} alpha {alpha}");
            assert_eq!((p[1], p[2]), (128, 128), "alpha {alpha}");
        }
    }
}

/// CMYK 8-bit: every ink becomes its value times 598/800, to an 8-bit step.
#[test]
fn cmyk_8_bit_averages_every_ink() {
    for alpha in [false, true] {
        let format = PixelFormat::new(ColorMode::Cmyk, SampleType::U8, alpha);
        let ink = [233., 201., 158., 249.];
        let (mut black, mut white) = (ink.map(|v| v / 255.).to_vec(), vec![0.; 4]);
        if alpha {
            black.push(1.);
            white.push(1.);
        }
        let out = average(&document(format, &black, &white), None);
        let p = bytes(&out, 5, 5);
        for (got, ink) in p.iter().zip(ink) {
            let want = ink * 598. / 800.;
            assert!((f64::from(*got) - f64::from(want)).abs() <= 1., "{p:?} want {want}");
        }
    }
}

#[test]
fn every_depth_of_cmyk_and_lab_takes_the_mean_of_the_stored_channels() {
    for mode in [ColorMode::Cmyk, ColorMode::Lab] {
        for depth in [SampleType::U8, SampleType::U16, SampleType::F32] {
            let format = PixelFormat::new(mode, depth, true);
            let c = format.channels();
            let (mut a, mut b) = (vec![0.2; c], vec![0.6; c]);
            a[c - 1] = 1.;
            b[c - 1] = 1.;
            let mut s = Surface::new(format);
            s.fill_rect(CANVAS, &a);
            s.fill_rect(Rect::new(0, 0, 20, 20), &b);
            let out = average(&s, None);
            let p = out.pixel(30, 3);
            for v in &p[..c - 1] {
                assert!((v - 0.4).abs() < 0.003, "{mode:?} {depth:?} {p:?}");
            }
            assert_eq!(p[c - 1], 1.);
        }
    }
}

/// Alpha stays as it was in every pixel; pixels outside the selection keep their stored values exactly.
#[test]
fn alpha_and_unselected_pixels_are_kept() {
    for mode in [ColorMode::Cmyk, ColorMode::Lab] {
        let format = PixelFormat::new(mode, SampleType::U16, true);
        let c = format.channels();
        let mut s = Surface::new(format);
        for x in 0..40 {
            let mut p = vec![x as f32 / 80.; c];
            p[c - 1] = (x % 7) as f32 / 7.;
            s.fill_rect(Rect::new(x, 0, x + 1, 20), &p);
        }
        let mut selection = Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::F32, false));
        selection.fill_rect(Rect::new(10, 0, 30, 20), &[1.]);
        let out = average(&s, Some(&selection));
        for x in 0..40 {
            let (before, after) = (s.pixel(x, 4), out.pixel(x, 4));
            assert_eq!(before[c - 1], after[c - 1], "{mode:?} alpha at {x}");
            if !(10..30).contains(&x) {
                assert_eq!(before, after, "{mode:?} unselected {x}");
            }
        }
        assert_eq!(out.pixel(12, 0)[..c - 1], out.pixel(25, 19)[..c - 1], "{mode:?}: the selection shares one colour");
    }
}

/// In Lab an empty pixel stores zeros, which are not neutral (a and b of -128): it counts as white, so it does not tint.
#[test]
fn empty_lab_pixels_count_as_white_and_do_not_tint() {
    let format = PixelFormat::new(ColorMode::Lab, SampleType::F32, true);
    let neutral = 128. / 255.;
    let mut s = Surface::new(format);
    s.fill_rect(Rect::new(0, 0, 20, 20), &[0.5, neutral, neutral, 1.]);
    s.fill_rect(Rect::new(20, 0, 40, 20), &[0., 0., 0., 0.]);
    let out = average(&s, None);
    let p = out.pixel(3, 3);
    assert!((p[0] - 0.75).abs() < 1e-5, "{p:?}");
    assert!((p[1] - neutral).abs() < 1e-5 && (p[2] - neutral).abs() < 1e-5, "{p:?}");
    assert_eq!(p[3], 1.);
    assert_eq!(out.pixel(30, 3)[3], 0., "the empty half stays empty");
}

/// A CMYK pixel keeps its stored inks when it has no alpha, also when the surface's default holds them: only Lab counts
/// such a pixel as white.
#[test]
fn cmyk_pixel_without_alpha_keeps_its_stored_inks() {
    let format = PixelFormat::new(ColorMode::Cmyk, SampleType::F32, true);
    let mut s = Surface::with_default(format, &[0.8, 0.4, 0.2, 0.6, 0.]);
    s.fill_rect(Rect::new(0, 0, 20, 20), &[0.8, 0.4, 0.2, 0.6, 0.]);
    s.fill_rect(Rect::new(20, 0, 40, 20), &[0., 0., 0., 0., 1.]);
    let out = average(&s, None);
    let p = out.pixel(30, 3);
    for (v, want) in p.iter().zip([0.4, 0.2, 0.1, 0.3]) {
        assert!((v - want).abs() < 1e-5, "{p:?}");
    }
    assert_eq!(p[4], 1.);
}

/// A soft selection edge fades the colour and does not choose it: the pixels at least half selected give the mean, each
/// with full weight; when none is, the coverage-weighted mean.
#[test]
fn soft_selection_edges_in_the_native_branch() {
    for mode in [ColorMode::Cmyk, ColorMode::Lab] {
        let format = PixelFormat::new(mode, SampleType::F32, true);
        let c = format.channels();
        let colour = |v: f32| {
            let mut p = vec![v; c];
            p[c - 1] = 1.;
            p
        };
        let mut s = Surface::new(format);
        s.fill_rect(CANVAS, &colour(0.));
        s.fill_rect(Rect::new(1, 0, 2, 1), &colour(0.8));
        let mask = |a: f32, b: f32| {
            let mut m = Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::F32, false));
            m.write_pixel(0, 0, &[a]);
            m.write_pixel(1, 0, &[b]);
            m
        };
        // Both pixels reach a half: an equal-weight mean of 0 and 0.8, whatever their coverage.
        let out = average(&s, Some(&mask(0.5, 1.)));
        assert!((out.pixel(1, 0)[0] - 0.4).abs() < 1e-5, "{mode:?} {:?}", out.pixel(1, 0));
        // Neither does: the mean is weighted by coverage, 0.8 * 0.4 / 0.65.
        let out = average(&s, Some(&mask(0.25, 0.4)));
        let want = 0.8 * 0.4 / 0.65;
        let mean = out.pixel(1, 0)[0];
        // The second pixel mixes by its coverage toward that mean.
        assert!((mean - (0.8 + (want - 0.8) * 0.4)).abs() < 1e-5, "{mode:?} {mean}");
        assert!((out.pixel(0, 0)[0] - want * 0.25).abs() < 1e-5, "{mode:?} {:?}", out.pixel(0, 0));
    }
}

/// A blend of two finite samples is finite even where the f32 difference overflows: the mean is MAX, and the second pixel
/// (coverage 0.25) mixes -MAX toward it, to -MAX/2.
#[test]
fn a_finite_blend_whose_f32_difference_overflows_is_written() {
    let format = PixelFormat::new(ColorMode::Cmyk, SampleType::F32, true);
    let mut s = Surface::new(format);
    s.write_pixel(0, 0, &[f32::MAX, 0., 0., 0., 1.]);
    s.write_pixel(1, 0, &[-f32::MAX, 0., 0., 0., 1.]);
    let mut selection = Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::F32, false));
    selection.write_pixel(0, 0, &[1.]);
    selection.write_pixel(1, 0, &[0.25]);
    let out = average(&s, Some(&selection));
    assert_eq!(out.pixel(0, 0)[0], f32::MAX);
    assert_eq!(out.pixel(1, 0)[0], -f32::MAX / 2.);
}

/// A Smart Object's render keeps the mean of the RGB conversion in CMYK and Lab: only a layer's own pixels take the native
/// mean.
#[test]
fn smart_object_render_keeps_the_rgb_mean() {
    for (mode, a, b) in [(ColorMode::Cmyk, [0.9, 0.8, 0.6, 0.9, 1.], [0., 0., 0., 0., 1.]), (ColorMode::Lab, [0., 0.5, 0.5, 1., 0.], [1., 0.5, 0.5, 1., 0.])] {
        let format = PixelFormat::new(mode, SampleType::F32, true);
        let c = format.channels();
        let mut s = Surface::new(format);
        s.fill_rect(CANVAS, &a[..c]);
        s.fill_rect(Rect::new(0, 0, 10, 20), &b[..c]);
        let render = crate::try_apply_in_with(&s, &crate::FilterParams::Average, CANVAS, CANVAS, None, CANVAS, &Interrupt::NONE).unwrap();
        let kept = apply_preserving_alpha_with(&s, CANVAS, CANVAS, None, &Interrupt::NONE).unwrap();
        let layer = crate::try_apply_native_in_with(&s, &crate::FilterParams::Average, CANVAS, CANVAS, None, CANVAS, &Interrupt::NONE).unwrap();
        assert_eq!(render.pixel(5, 5), kept.pixel(5, 5), "{mode:?}");
        assert_ne!(render.pixel(5, 5), layer.pixel(5, 5), "{mode:?}: the layer takes the native mean");
        assert_eq!(layer.pixel(5, 5), average(&s, None).pixel(5, 5), "{mode:?}");
    }
}

/// RGB and Grayscale are averaged as before: the mean of the stored channels.
#[test]
fn rgb_and_grayscale_are_unchanged() {
    for depth in [SampleType::U8, SampleType::U16, SampleType::F32] {
        let rgb = document(PixelFormat::new(ColorMode::Rgb, depth, true), &[0., 0.2, 1., 1.], &[1., 0.6, 0., 1.]);
        let p = average(&rgb, None).pixel(0, 0);
        let share = 202. / 800.;
        for (v, (b, w)) in p.iter().zip([(0., 1.), (0.2, 0.6), (1., 0.)]) {
            assert!((f64::from(*v) - (b + (w - b) * share)).abs() < 0.003, "{depth:?} {p:?}");
        }
        let gray = document(PixelFormat::new(ColorMode::Grayscale, depth, false), &[0.], &[1.]);
        let g = average(&gray, None).pixel(7, 7)[0];
        assert!((f64::from(g) - share).abs() < 0.003, "{depth:?} {g}");
    }
}
