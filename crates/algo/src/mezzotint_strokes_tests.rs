//! #30869: Mezzotint's Short, Medium and Long Strokes draw horizontal blotches thicker than Lines rather than thin
//! diagonal lines, while Dots and Lines stay unchanged.

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::pixelate::mezzo_threshold;
use crate::{FilterParams, MezzotintType};

fn mean_white_runs(kind: MezzotintType, seed: u32) -> (f64, f64) {
    let (w, h) = (256u32, 256u32);
    let r = Rect::new(0, 0, w as i32, h as i32);
    let mut src = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, true));
    src.fill_rect(r, &[0.5, 0.5, 0.5, 1.0]);
    let out = crate::apply(&src, &FilterParams::Mezzotint { kind, seed }, r, r, None);
    let px = out.read_region(r);
    let white = |x: u32, y: u32| -> bool { px[((y * w + x) * 4) as usize] > 0.5 };

    let (mut sum_across, mut cnt_across) = (0usize, 0usize);
    for y in 0..h {
        let mut run = 0usize;
        for x in 0..w {
            if white(x, y) {
                run += 1;
            } else if run > 0 {
                sum_across += run;
                cnt_across += 1;
                run = 0;
            }
        }
        if run > 0 {
            sum_across += run;
            cnt_across += 1;
        }
    }

    let (mut sum_down, mut cnt_down) = (0usize, 0usize);
    for x in 0..w {
        let mut run = 0usize;
        for y in 0..h {
            if white(x, y) {
                run += 1;
            } else if run > 0 {
                sum_down += run;
                cnt_down += 1;
                run = 0;
            }
        }
        if run > 0 {
            sum_down += run;
            cnt_down += 1;
        }
    }

    (sum_across as f64 / cnt_across as f64, sum_down as f64 / cnt_down as f64)
}

#[test]
fn strokes_are_horizontal_grow_from_short_to_long_and_are_thicker_than_lines() {
    let (_, lines_down) = mean_white_runs(MezzotintType::ShortLines, 1);
    let (short_a, short_d) = mean_white_runs(MezzotintType::ShortStrokes, 1);
    let (med_a, med_d) = mean_white_runs(MezzotintType::MediumStrokes, 1);
    let (long_a, long_d) = mean_white_runs(MezzotintType::LongStrokes, 1);

    // Horizontal orientation and thicker than Lines.
    for (name, across, down) in [("Short", short_a, short_d), ("Medium", med_a, med_d), ("Long", long_a, long_d)] {
        assert!(across > down * 1.5, "{name}: expected horizontal ({across:.2} across vs {down:.2} down)");
        assert!(down > lines_down + 0.5 && (down - 3.1).abs() < 0.6, "{name}: expected ~3px down ({down:.2}, lines {lines_down:.2})");
    }

    // Across grows Short < Medium < Long near measured (6.0, 10.7, 17.2).
    assert!(short_a < med_a && med_a < long_a, "growth: {short_a:.2}, {med_a:.2}, {long_a:.2}");
    assert!((short_a - 6.0).abs() < 1.5, "Short across {short_a:.2}");
    assert!((med_a - 10.7).abs() < 1.5, "Medium across {med_a:.2}");
    assert!((long_a - 17.2).abs() < 2.0, "Long across {long_a:.2}");

    // Dots and Lines keep roughly equal ~1-2px vertical thickness (Lines unchanged).
    let (lines_a, _) = mean_white_runs(MezzotintType::ShortLines, 1);
    let (dots_a, dots_d) = mean_white_runs(MezzotintType::FineDots, 1);
    assert!(lines_a > 8.0 && (lines_down - 2.0).abs() < 0.4, "Lines unchanged: {lines_a:.2} x {lines_down:.2}");
    assert!((dots_a - 2.0).abs() < 0.4 && (dots_d - 2.0).abs() < 0.4, "Dots unchanged: {dots_a:.2} x {dots_d:.2}");
}

#[test]
fn mezzotint_strokes_threshold_survives_coordinate_limits() {
    for kind in [MezzotintType::ShortStrokes, MezzotintType::MediumStrokes, MezzotintType::LongStrokes] {
        for x in [i32::MAX - 1, i32::MAX, i32::MIN, i32::MIN + 1] {
            for y in [-1, 0, i32::MAX, i32::MIN] {
                let t = mezzo_threshold(kind, x, y, 0, 0);
                assert!((0.0..1.0).contains(&t), "{kind:?} at ({x}, {y}): {t}");
            }
        }
    }
}

#[test]
fn mezzotint_strokes_keep_pure_white() {
    // At the origin, this seed makes the upper threshold formula round to 1.0 before capping.
    let seed = 15_907_904;
    let r = Rect::new(0, 0, 1, 1);
    let mut src = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, true));
    src.fill_rect(r, &[1.0; 4]);
    for kind in [MezzotintType::ShortStrokes, MezzotintType::MediumStrokes, MezzotintType::LongStrokes] {
        let out = crate::apply(&src, &FilterParams::Mezzotint { kind, seed }, r, r, None);
        assert_eq!(out.read_region(r), [1.0; 4], "{kind:?}");
    }
}

#[test]
fn mezzotint_strokes_thresholds_are_uniform_so_tone_is_preserved() {
    for kind in [MezzotintType::ShortStrokes, MezzotintType::MediumStrokes, MezzotintType::LongStrokes] {
        for level in [0.25f32, 0.5, 0.75] {
            let n = 512;
            let mut white = 0usize;
            for y in 0..n {
                for x in 0..n {
                    if level > mezzo_threshold(kind, x, y, 0, 1) {
                        white += 1;
                    }
                }
            }
            let coverage = white as f32 / (n * n) as f32;
            assert!((coverage - level).abs() < 0.04, "{kind:?} at {level}: coverage {coverage:.3}");
        }
    }
}

/// FNV-1a over which samples of a 256 x 64 ramp, black to white from left to right, come out white.
fn ramp_fingerprint(kind: MezzotintType, seed: u32) -> u64 {
    let (w, h) = (256, 64);
    let r = Rect::new(0, 0, w, h);
    let mut src = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, true));
    for x in 0..w {
        let v = (x as f32 + 0.5) / w as f32;
        src.fill_rect(Rect::new(x, 0, x + 1, h), &[v, v, v, 1.0]);
    }
    let out = crate::apply(&src, &FilterParams::Mezzotint { kind, seed }, r, r, None);
    out.read_region(r).iter().fold(0xcbf2_9ce4_8422_2325, |hash, &v| (hash ^ u64::from(v > 0.5)).wrapping_mul(0x0000_0100_0000_01b3))
}

/// Exact values on purpose: Dots and Lines must not change (#30869), and the run-length bounds above also accept
/// another line length or dot pattern.
#[test]
fn dots_and_lines_output_is_unchanged() {
    for (kind, expected) in [
        (MezzotintType::FineDots, 0xf31c_97ef_2832_3ed4),
        (MezzotintType::MediumDots, 0x6686_d047_2616_2719),
        (MezzotintType::GrainyDots, 0x71ea_0225_62e9_ad52),
        (MezzotintType::CoarseDots, 0x2df5_bb11_7948_8e9e),
        (MezzotintType::ShortLines, 0x80cb_3ab4_4b8f_012d),
        (MezzotintType::MediumLines, 0x434e_7f8a_2c84_2dd9),
        (MezzotintType::LongLines, 0xf529_d454_a648_932c),
    ] {
        let got = ramp_fingerprint(kind, 1);
        assert_eq!(got, expected, "{kind:?}: {got:#018x}");
    }
}
