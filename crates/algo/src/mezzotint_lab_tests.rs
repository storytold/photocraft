//! #30873: Mezzotint in a Lab document thresholds L, a and b directly to their two stored
//! extremes using one shared random value per pixel, instead of converting through RGB.

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{FilterParams, MezzotintType};

const AREA: Rect = Rect { x0: 0, y0: 0, x1: 64, y1: 64 };
/// Stored neutral a/b value in 8-bit Lab (`128 / 255`).
const NEUTRAL: f32 = 128.0 / 255.0;

const ALL_TYPES: [MezzotintType; 10] = [
    MezzotintType::FineDots,
    MezzotintType::MediumDots,
    MezzotintType::GrainyDots,
    MezzotintType::CoarseDots,
    MezzotintType::ShortLines,
    MezzotintType::MediumLines,
    MezzotintType::LongLines,
    MezzotintType::ShortStrokes,
    MezzotintType::MediumStrokes,
    MezzotintType::LongStrokes,
];

fn surface(mode: ColorMode, depth: SampleType, alpha: bool, pixel: impl Fn(i32, i32) -> Vec<f32>) -> Surface {
    let mut s = Surface::new(PixelFormat::new(mode, depth, alpha));
    let data: Vec<f32> = (AREA.y0..AREA.y1).flat_map(|y| (AREA.x0..AREA.x1).map(move |x| (x, y))).flat_map(|(x, y)| pixel(x, y)).collect();
    s.write_region(AREA, &data);
    s
}

fn run(s: &Surface, kind: MezzotintType, seed: u32) -> Surface {
    crate::apply(s, &FilterParams::Mezzotint { kind, seed }, AREA, AREA, None)
}

fn channel(s: &Surface, c: usize) -> Vec<f32> {
    s.read_region(AREA).chunks_exact(s.channels()).map(|p| p[c]).collect()
}

fn mean(v: &[f32]) -> f32 {
    v.iter().sum::<f32>() / v.len() as f32
}

#[test]
fn lab_channels_each_end_at_their_two_stored_extremes() {
    for depth in [SampleType::U8, SampleType::U16, SampleType::F32] {
        let src = surface(ColorMode::Lab, depth, true, |_, _| vec![0.55, NEUTRAL, NEUTRAL, 1.0]);
        for kind in ALL_TYPES {
            let out = run(&src, kind, 7);
            let px = out.read_region(AREA);
            for p in px.as_chunks::<4>().0 {
                for (c, &v) in p.iter().take(3).enumerate() {
                    assert!(v == 0.0 || v == 1.0, "{depth:?} {kind:?} channel {c} was {v}, expected 0.0 or 1.0");
                }
            }
            for (c, target) in [(0, 0.55), (1, NEUTRAL), (2, NEUTRAL)] {
                let ch = channel(&out, c);
                assert!(ch.contains(&0.0) && ch.contains(&1.0), "{depth:?} {kind:?} channel {c} did not reach both extremes");
                assert!((mean(&ch) - target).abs() < 0.12, "{depth:?} {kind:?} channel {c}: mean {}", mean(&ch));
            }
        }
    }
}

#[test]
fn lab_channels_share_one_random_value_per_pixel() {
    // Equal channels must always threshold identically.
    let equal = surface(ColorMode::Lab, SampleType::U8, true, |_, _| vec![0.5, 0.5, 0.5, 1.0]);
    for kind in ALL_TYPES {
        let out = run(&equal, kind, 11);
        for p in out.read_region(AREA).as_chunks::<4>().0 {
            assert!(p[0] == p[1] && p[1] == p[2], "{kind:?}: equal Lab channels diverged to {p:?}");
        }
    }

    // Strictly ordered channels (L < a < b) compared against a single threshold t
    // must satisfy out[0] <= out[1] <= out[2] at every pixel.
    let ordered = surface(ColorMode::Lab, SampleType::F32, true, |_, _| vec![0.25, 0.5, 0.75, 1.0]);
    for kind in ALL_TYPES {
        let out = run(&ordered, kind, 19);
        let mut saw_000 = false;
        let mut saw_001 = false;
        let mut saw_011 = false;
        let mut saw_111 = false;
        for p in out.read_region(AREA).as_chunks::<4>().0 {
            assert!(p[0] <= p[1] && p[1] <= p[2], "{kind:?}: shared-threshold monotonicity violated: {p:?}");
            match (p[0] > 0.5, p[1] > 0.5, p[2] > 0.5) {
                (false, false, false) => saw_000 = true,
                (false, false, true) => saw_001 = true,
                (false, true, true) => saw_011 = true,
                (true, true, true) => saw_111 = true,
                _ => {}
            }
        }
        assert!(saw_000 && saw_001 && saw_011 && saw_111, "{kind:?}: expected all four ordered outcomes");
    }
}

#[test]
fn lab_preserves_alpha_and_works_without_alpha() {
    let with_alpha = surface(ColorMode::Lab, SampleType::U8, true, |x, y| {
        let (u, v) = (x as f32 / 63.0, y as f32 / 63.0);
        vec![0.2 + 0.6 * u, 0.3 + 0.4 * v, 0.7 - 0.4 * u, 0.1 + 0.8 * v]
    });
    let out = run(&with_alpha, MezzotintType::FineDots, 3);
    assert_eq!(channel(&out, 3), channel(&with_alpha, 3));

    let no_alpha = surface(ColorMode::Lab, SampleType::U8, false, |_, _| vec![0.4, NEUTRAL, 0.6]);
    let out_no_alpha = run(&no_alpha, MezzotintType::FineDots, 3);
    for p in out_no_alpha.read_region(AREA).as_chunks::<3>().0 {
        for &v in p {
            assert!(v == 0.0 || v == 1.0, "expected binary Lab channel, got {v}");
        }
        assert!(p[0] <= p[1] && p[1] <= p[2], "shared-threshold ordering violated: {p:?}");
    }
}

#[test]
fn rgb_grayscale_and_cmyk_keep_working_on_their_own_channels_with_alpha_untouched() {
    let cases: &[(ColorMode, &[f32])] = &[(ColorMode::Rgb, &[0.25, 0.5, 0.75]), (ColorMode::Grayscale, &[0.4]), (ColorMode::Cmyk, &[0.2, 0.4, 0.6, 0.8])];
    for &(mode, color) in cases {
        let src = surface(mode, SampleType::U8, true, |_, y| {
            let mut px = color.to_vec();
            px.push(0.2 + 0.6 * (y as f32 / 63.0));
            px
        });
        let out = run(&src, MezzotintType::FineDots, 5);
        let n = src.channels();
        let cc = n - 1;
        for p in out.read_region(AREA).chunks_exact(n) {
            for &v in p.iter().take(cc) {
                assert!(v == 0.0 || v == 1.0, "{mode:?}: expected binary channel, got {v}");
            }
        }
        for (c, &target) in color.iter().enumerate() {
            let m = mean(&channel(&out, c));
            assert!((m - target).abs() < 0.08, "{mode:?} channel {c}: mean {m} vs {target}");
        }
        assert_eq!(channel(&out, cc), channel(&src, cc), "{mode:?}: alpha changed");
    }
}
