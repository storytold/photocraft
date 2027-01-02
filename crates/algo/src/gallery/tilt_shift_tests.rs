use super::*;
use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_raster::{Interrupt, Surface};

use super::tests::reference;

fn image(rect: Rect, ch: usize) -> Image {
    let data = (rect.y0..rect.y1)
        .flat_map(|y| {
            (rect.x0..rect.x1).flat_map(move |x| {
                (0..ch).map(move |c| match c {
                    0 => (x * 17 + y * 31).rem_euclid(113) as f32 / 37.0 - 0.5,
                    1 => {
                        if (x + y).rem_euclid(3) == 0 {
                            1.0
                        } else {
                            0.0
                        }
                    }
                    _ => ((x ^ y).unsigned_abs() as usize + c) as f32 % 23.0 / 22.0,
                })
            })
        })
        .collect();
    Image { rect, ch, data }
}

fn params(blur: f32, centre: (f32, f32), angle: f32, focus: f32, transition: f32) -> crate::FilterParams {
    crate::FilterParams::TiltShift { blur, center_x: centre.0, center_y: centre.1, angle, focus, transition }
}

fn check(src: &Image, out: Rect, ctx: &Ctx, p: &crate::FilterParams) {
    let crate::FilterParams::TiltShift { blur, center_x, center_y, angle, focus, transition } = *p else { panic!("Tilt-Shift fixture") };
    let want = reference::tilt_shift(src, out, ctx, blur, (center_x, center_y), angle, focus, transition);
    reference::same(&tilt_shift(src, out, ctx, blur, (center_x, center_y), angle, focus, transition), &want, &(out, ctx.alpha, p));
}

#[test]
fn tilt_shift_matches_the_direct_sum_at_band_boundaries_and_edges() {
    let bounds = Rect::new(-19, 7, 24, 40);
    let mut cases = Vec::new();
    for blur in [0.0, 0.49, 0.7, 2.0, 15.0] {
        for angle in [-71.0, 0.0, 27.0, 90.0] {
            cases.push(params(blur, (0.18, 0.91), angle, 0.03, 0.01));
            cases.push(params(blur, (0.5, 0.5), angle, 0.1, 0.6));
        }
    }
    cases.push(params(20.0, (0.5, 0.5), 0.0, 5.0, 0.1));
    cases.push(params(20.0, (-5.0, -5.0), 27.0, 0.1, 0.15));
    for (ch, alpha) in [(1, false), (4, true), (6, false)] {
        let src = image(bounds.inflate(3), ch);
        let ctx = Ctx { bounds, mode: ColorMode::Rgb, alpha };
        for p in &cases {
            check(&src, bounds, &ctx, p);
        }
    }
}

#[test]
fn tilt_shift_preserves_degenerate_and_nonfinite_parameter_behavior() {
    for bounds in [Rect::EMPTY, Rect::new(1, -1, 2, 0), Rect::new(-5, 3, 14, 4)] {
        let src = image(bounds, 4);
        let ctx = Ctx { bounds, mode: ColorMode::Rgb, alpha: true };
        for value in [0.0, -1.0, f32::MIN, f32::MAX, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            for field in 0..6 {
                let mut p = params(15.0, (0.5, 0.5), 0.0, 0.1, 0.15);
                if let crate::FilterParams::TiltShift { blur, center_x, center_y, angle, focus, transition } = &mut p {
                    match field {
                        0 => *blur = value,
                        1 => *center_x = value,
                        2 => *center_y = value,
                        3 => *angle = value,
                        4 => *focus = value,
                        _ => *transition = value,
                    }
                }
                check(&src, bounds, &ctx, &p);
            }
        }
    }
    let bounds = Rect::new(0, 0, 3, 5);
    let ctx = Ctx { bounds, mode: ColorMode::Rgb, alpha: true };
    assert!(crate::kernel(&params(15.0, (0.5, 0.5), 0.0, 0.1, 0.15), &Image { rect: bounds, ch: 4, data: vec![] }, bounds, &ctx).is_empty());
    assert!(crate::kernel(&params(15.0, (0.5, 0.5), 0.0, 0.1, 0.15), &Image { rect: bounds, ch: 0, data: vec![] }, bounds, &ctx).is_empty());
}

#[test]
fn tilt_shift_nan_blur_is_an_identity_instead_of_panicking() {
    let bounds = Rect::new(-2, 3, 9, 14);
    let src = image(bounds, 4);
    let ctx = Ctx { bounds, mode: ColorMode::Rgb, alpha: true };
    let p = params(f32::NAN, (0.5, 0.5), 0.0, 0.1, 0.15);
    assert_eq!(crate::kernel(&p, &src, bounds, &ctx), src.data);
    let mut surface = Surface::new(PixelFormat::RGBA32F);
    surface.write_region(bounds, &src.data);
    assert_eq!(crate::apply_in(&surface, &p, bounds, bounds, None, bounds), surface);
}

#[test]
fn tilt_shift_depths_models_selection_and_tile_edges() {
    let bounds = Rect::new(-17, 11, 96, 84);
    let area = Rect::new(-9, 17, 79, 77);
    let p = params(17.0, (0.3, 0.7), 29.0, 0.07, 0.3);
    let mut selection = Surface::new(PixelFormat::GRAY8);
    selection.fill_rect(bounds, &[0.4]);
    selection.fill_rect(Rect::new(3, 19, 35, 44), &[1.0]);
    selection.fill_rect(Rect::new(10, 20, 20, 30), &[0.0]);
    // Pixel formats and tile layouts are independent: a run takes a quarter of their combinations,
    // a different quarter each day.
    let sweep = photocraft_testkit::Sweep::new(4);
    let mut case = 0;
    for mode in [
        ColorMode::Rgb,
        ColorMode::Grayscale,
        ColorMode::Cmyk,
        ColorMode::Lab,
        ColorMode::Bitmap,
        ColorMode::Indexed,
        ColorMode::Duotone,
        ColorMode::Multichannel,
    ] {
        for sample in [SampleType::U8, SampleType::U16, SampleType::F32] {
            for alpha in [false, true] {
                let fmt = PixelFormat::new(mode, sample, alpha);
                let mut surface = Surface::new(fmt);
                surface.write_region(bounds, &image(bounds, fmt.channels()).data);
                let original = surface.clone();
                let ctx = Ctx { bounds, mode, alpha };
                let radius = reach(17.0).ceil() as i32 + 1;
                assert_eq!(p.halo_for(bounds), crate::Halo::Radius(radius));
                for extent in [None, Some(bounds)] {
                    for tile in [16, 47, 128] {
                        case += 1;
                        if !sweep.includes(case) {
                            continue;
                        }
                        // Tile by tile it is the whole picture's blur, but for rounding.
                        let source = Image::read(&surface, extent.unwrap_or_else(|| area.inflate(radius)));
                        let mut whole = tilt_shift(&source, area, &ctx, 17.0, (0.3, 0.7), 29.0, 0.07, 0.3);
                        crate::mix_selection(&mut whole, area, &selection, &source, alpha);
                        let mut want = surface.clone();
                        want.write_region(area, &whole);
                        let got = crate::apply_tiled(&surface, &p, area, bounds, Some(&selection), tile, extent);
                        let most = if sample == SampleType::U8 { 1.01 / 255.0 } else { 2e-4 };
                        // Sample by sample, so that one that is no number does not pass.
                        assert!(
                            got.read_region(bounds).iter().zip(want.read_region(bounds)).all(|(a, b)| (a - b).abs() < most),
                            "{fmt:?}, tile {tile}, extent {extent:?}"
                        );
                    }
                }
                assert_eq!(surface, original);
            }
        }
    }
}

#[test]
fn tilt_shift_cancellation_preserves_source() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let bounds = Rect::new(0, 0, 512, 256);
    let mut source = Surface::new(PixelFormat::RGBA8);
    source.write_region(bounds, &image(bounds, 4).data);
    let original = source.clone();
    let p = params(80.0, (0.5, 0.5), 27.0, 0.1, 0.15);
    assert!(crate::apply_in_with(&source, &p, bounds, bounds, None, bounds, &Interrupt::cancel_only(&|| true)).is_none());
    let cancelled = AtomicBool::new(false);
    let cancel = || cancelled.load(Ordering::Relaxed);
    let progress = |p| {
        if p > 0.0 {
            cancelled.store(true, Ordering::Relaxed);
        }
    };
    let ctl = Interrupt::new(&cancel, &progress);
    assert!(crate::apply_in_with(&source, &p, bounds, bounds, None, bounds, &ctl).is_none());
    assert!(cancelled.load(Ordering::Relaxed));
    assert_eq!(source, original);
    let fresh = crate::apply_in_with(&source, &p, bounds, bounds, None, bounds, &Interrupt::NONE);
    assert_eq!(fresh, Some(crate::apply_in(&source, &p, bounds, bounds, None, bounds)));
}
