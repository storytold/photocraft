//! Anisotropic Diffuse softens edges and flattens fine noise; ramps, flat areas and alpha stay as
//! they are (#29462). The 8-bit values are those measured in the reference application.

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use super::anisotropic;
use crate::image::Image;
use crate::{Ctx, DiffuseMode, FilterParams, apply_in, apply_tiled};

fn aniso(seed: u32) -> FilterParams {
    FilterParams::Diffuse { mode: DiffuseMode::Anisotropic, seed }
}

/// An opaque 8-bit RGB image whose three channels hold `f(x, y)`.
fn grey(w: i32, h: i32, f: impl Fn(i32, i32) -> u8) -> Surface {
    rgb(w, h, |x, y| [f(x, y); 3])
}

fn rgb(w: i32, h: i32, f: impl Fn(i32, i32) -> [u8; 3]) -> Surface {
    let area = Rect::new(0, 0, w, h);
    let mut s = Surface::new(PixelFormat::RGBA8);
    let data: Vec<f32> = pixels(area).flat_map(|(x, y)| f(x, y).map(|v| f32::from(v) / 255.0).into_iter().chain([1.0])).collect();
    s.write_region(area, &data);
    s
}

fn pixels(r: Rect) -> impl Iterator<Item = (i32, i32)> {
    (r.y0..r.y1).flat_map(move |y| (r.x0..r.x1).map(move |x| (x, y)))
}

fn run(s: &Surface, p: &FilterParams) -> Surface {
    let area = s.content_bounds();
    apply_in(s, p, area, area, None, area)
}

fn at(s: &Surface, x: i32, y: i32) -> [u8; 4] {
    s.rgba(x, y).map(|v| (v * 255.0).round() as u8)
}

fn row(s: &Surface, y: i32, xs: std::ops::Range<i32>) -> Vec<i32> {
    xs.map(|x| i32::from(at(s, x, y)[0])).collect()
}

fn near(got: &[i32], want: &[i32], what: &str) {
    assert!(got.len() == want.len() && got.iter().zip(want).all(|(g, w)| (g - w).abs() <= 1), "{what}: {got:?}, want {want:?} within 1");
}

#[test]
fn a_step_gets_one_two_one_weights_across_the_edge() {
    for (lo, hi, want) in [(0, 255, [0, 0, 64, 191, 255, 255]), (100, 120, [100, 100, 105, 115, 120, 120])] {
        let s = grey(32, 12, |x, _| if x < 16 { lo } else { hi });
        let out = run(&s, &aniso(1));
        for y in 0..12 {
            near(&row(&out, y, 13..19), &want, &format!("step {lo} to {hi}, row {y}"));
        }
    }
}

#[test]
fn a_second_run_softens_the_step_further() {
    let s = grey(32, 12, |x, _| if x < 16 { 0 } else { 255 });
    let twice = run(&run(&s, &aniso(1)), &aniso(2));
    near(&row(&twice, 6, 13..19), &[0, 16, 80, 175, 239, 255], "second run");
}

#[test]
fn a_one_pixel_checker_turns_mid_grey() {
    let s = grey(32, 32, |x, y| if (x + y) % 2 == 0 { 0 } else { 255 });
    let out = run(&s, &aniso(3));
    for (x, y) in pixels(Rect::new(4, 4, 28, 28)) {
        let v = at(&out, x, y)[0];
        assert!(v == 127 || v == 128, "{x},{y}: {v}");
    }
}

#[test]
fn noise_is_flattened() {
    let s = grey(128, 128, |x, y| ((37 * x + 101 * y) % 256) as u8);
    let out = run(&s, &aniso(4));
    for (x, y) in pixels(Rect::new(16, 16, 112, 112)) {
        let v = i32::from(at(&out, x, y)[0]);
        assert!((v - 127).abs() <= 10, "{x},{y}: {v}");
    }
    let mean = pixels(Rect::new(0, 0, 128, 128)).map(|(x, y)| f64::from(at(&out, x, y)[0])).sum::<f64>() / 16384.0;
    assert!((mean - 127.5).abs() < 0.5, "mean {mean}");
}

#[test]
fn ramps_and_flat_areas_do_not_change_also_at_the_border() {
    let s = rgb(256, 256, |x, y| [x as u8, y as u8, 128]);
    let out = run(&s, &aniso(5));
    for (x, y) in pixels(Rect::new(0, 0, 256, 256)) {
        assert_eq!(at(&out, x, y), at(&s, x, y), "{x},{y}");
    }
}

/// A steep ramp (4 levels per pixel) keeps its values in the first and last column or row too,
/// whole or split into tiles.
#[test]
fn a_steep_ramp_keeps_its_border_pixels() {
    let wide = grey(64, 12, |x, _| (4 * x) as u8);
    let tall = grey(12, 64, |_, y| (4 * y) as u8);
    for s in [&wide, &tall] {
        let area = s.content_bounds();
        let tiled = |tile| apply_tiled(s, &aniso(5), area, area, None, tile, Some(area));
        for out in [run(s, &aniso(5)), tiled(5), tiled(16)] {
            for (x, y) in pixels(area) {
                assert_eq!(at(&out, x, y), at(s, x, y), "{x},{y}");
            }
        }
    }
    assert_eq!(at(&run(&wide, &aniso(5)), 63, 3)[0], 252);
}

/// A window next to the limits of i32 is read without overflow and still gives the flat value.
#[test]
fn coordinates_next_to_the_i32_limits_do_not_overflow() {
    for x0 in [i32::MIN, i32::MIN + 3, i32::MAX - 1] {
        let rect = Rect::new(x0, i32::MIN + 1, x0 + 1, i32::MIN + 5);
        let mut src = Image::new(rect, 3);
        src.data.fill(0.5);
        let ctx = Ctx { bounds: rect, mode: ColorMode::Rgb, alpha: false };
        for extent in [None, Some(rect)] {
            let out = anisotropic(&src, rect, &ctx, extent);
            assert_eq!(out, vec![0.5; 12], "x0 {x0}, extent {extent:?}");
        }
    }
}

/// Large finite 32-bit samples stay finite: the weights are divided before they are summed.
#[test]
fn large_float_samples_do_not_overflow_the_blurs() {
    let area = Rect::new(0, 0, 32, 32);
    let mut s = Surface::new(PixelFormat::RGBA32F);
    let data: Vec<f32> = pixels(area).flat_map(|(x, y)| [if (x + y) % 2 == 0 { 1e35 } else { 2e35 }, 1e35, 1e35, 1.0]).collect();
    s.write_region(area, &data);
    let out = run(&s, &aniso(1));
    for (x, y) in pixels(Rect::new(8, 8, 24, 24)) {
        let v = out.pixel(x, y)[0];
        assert!(v.is_finite() && (1.4e35..=1.6e35).contains(&v), "{x},{y}: {v}");
    }
}

#[test]
fn flat_areas_do_not_change_in_any_depth() {
    for format in [PixelFormat::RGBA8, PixelFormat::RGBA16, PixelFormat::RGBA32F] {
        let area = Rect::new(0, 0, 40, 30);
        let mut s = Surface::new(format);
        s.fill_rect(area, &[0.3, 0.55, 0.8, 1.0]);
        let out = run(&s, &aniso(6));
        assert_eq!(out.read_region(area), s.read_region(area), "{format:?}");
    }
}

/// A single pixel comes close to the measured 7 x 7 values: 64 in the middle, 31 to 34 next to it.
#[test]
fn a_single_pixel_spreads_to_its_neighbours() {
    let s = grey(31, 31, |x, y| if (x, y) == (15, 15) { 255 } else { 0 });
    let out = run(&s, &aniso(7));
    assert_eq!(at(&out, 15, 15)[0], 64);
    for (x, y) in [(14, 15), (16, 15), (15, 14), (15, 16)] {
        assert!((31..=34).contains(&at(&out, x, y)[0]), "{x},{y}: {:?}", at(&out, x, y));
    }
}

#[test]
fn alpha_does_not_change() {
    let area = Rect::new(0, 0, 64, 64);
    let mut s = Surface::new(PixelFormat::RGBA8);
    s.fill_rect(area, &[1.0, 1.0, 1.0, 0.0]);
    s.fill_rect(Rect::new(16, 16, 48, 48), &[1.0, 0.0, 0.0, 1.0]);
    let out = run(&s, &aniso(8));
    let mut opaque = 0;
    for (x, y) in pixels(area) {
        let a = at(&out, x, y)[3];
        assert_eq!(a, at(&s, x, y)[3], "{x},{y}");
        opaque += usize::from(a == 255);
    }
    assert_eq!(opaque, 1024);
}

#[test]
fn two_runs_are_identical_whatever_the_seed() {
    let s = grey(48, 40, |x, y| ((37 * x + 101 * y) % 256) as u8);
    let area = s.content_bounds();
    let a = run(&s, &aniso(1)).read_region(area);
    assert_eq!(run(&s, &aniso(1)).read_region(area), a);
    assert_eq!(run(&s, &aniso(987_654)).read_region(area), a, "the seed does not matter");
}

#[test]
fn the_result_does_not_depend_on_the_tiles() {
    let s = rgb(70, 50, |x, y| [((37 * x + 101 * y) % 256) as u8, (x * 3) as u8, if (x / 9 + y / 7) % 2 == 0 { 20 } else { 230 }]);
    let area = s.content_bounds();
    let whole = apply_tiled(&s, &aniso(1), area, area, None, 256, Some(area)).read_region(area);
    for tile in [5, 16] {
        assert_eq!(apply_tiled(&s, &aniso(1), area, area, None, tile, Some(area)).read_region(area), whole, "tile {tile}");
    }
}

/// The filter keeps working in every depth and colour model: a step softens the same way.
#[test]
fn every_depth_and_colour_model_softens_a_step() {
    let lab = PixelFormat { mode: ColorMode::Lab, sample: SampleType::U8, alpha: true };
    let gray16 = PixelFormat { mode: ColorMode::Grayscale, sample: SampleType::U16, alpha: false };
    let cmyk32 = PixelFormat { mode: ColorMode::Cmyk, sample: SampleType::F32, alpha: true };
    for format in [PixelFormat::RGBA16, PixelFormat::RGBA32F, PixelFormat::GRAY8, PixelFormat::GRAYA8, PixelFormat::CMYKA8, gray16, cmyk32, lab] {
        let area = Rect::new(0, 0, 24, 10);
        let n = format.channels();
        let mut s = Surface::new(format);
        let lo: Vec<f32> = (0..n).map(|c| if format.alpha && c == n - 1 { 1.0 } else { 0.0 }).collect();
        s.fill_rect(area, &lo);
        let hi: Vec<f32> = (0..n).map(|c| if format.alpha && c == n - 1 { 1.0 } else { 0.8 }).collect();
        s.fill_rect(Rect::new(12, 0, 24, 10), &hi);
        let out = apply_in(&s, &aniso(1), area, area, None, area);
        let eps = if format.sample == SampleType::U8 { 1.0 / 255.0 } else { 1e-4 };
        for (x, want) in [(10, 0.0), (11, 0.2), (12, 0.6), (13, 0.8)] {
            let got = out.pixel(x, 5)[0];
            assert!((got - want).abs() <= eps, "{format:?} at x {x}: {got}, want {want}");
        }
        if format.alpha {
            assert!(pixels(area).all(|(x, y)| out.pixel(x, y)[n - 1] == 1.0), "{format:?}: alpha stays");
        }
    }
}

/// FNV-1a of the 8-bit result, to pin the other modes.
fn fingerprint(s: &Surface, area: Rect) -> u64 {
    pixels(area).flat_map(|(x, y)| at(s, x, y)).fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3))
}

#[test]
fn normal_darken_and_lighten_give_the_same_pixels_as_before() {
    let s = rgb(40, 30, |x, y| [((37 * x + 101 * y) % 256) as u8, (x * 6) as u8, if (x / 5 + y / 4) % 2 == 0 { 30 } else { 220 }]);
    let area = s.content_bounds();
    let got: Vec<u64> = [DiffuseMode::Normal, DiffuseMode::DarkenOnly, DiffuseMode::LightenOnly]
        .into_iter()
        .map(|mode| fingerprint(&run(&s, &FilterParams::Diffuse { mode, seed: 11 }), area))
        .collect();
    assert_eq!(got, [3_661_722_164_206_480_306, 10_042_879_309_730_626_787, 13_991_262_095_235_420_760]);
}
