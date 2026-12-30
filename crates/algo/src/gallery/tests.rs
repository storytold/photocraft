use super::*;
use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_raster::{Interrupt, Surface};

pub(super) mod reference;

fn image(rect: Rect, ch: usize) -> Image {
    let data = (rect.y0..rect.y1)
        .flat_map(|y| {
            (rect.x0..rect.x1).flat_map(move |x| {
                (0..ch).map(move |c| match c {
                    0 => ((x * 17 + y * 31).rem_euclid(113)) as f32 / 37.0 - 0.5,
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

fn check(src: &Image, out: Rect, ctx: &Ctx, pins: &[IrisPin]) {
    reference::same(&iris(src, out, ctx, pins), &reference::iris(src, out, ctx, pins), &(out, ctx.alpha, pins));
}

#[test]
fn iris_matches_the_direct_sum_at_transitions_and_edges() {
    let bounds = Rect::new(-19, 7, 24, 40);
    let mut cases = vec![vec![], vec![IrisPin::default()]];
    for blur in [0.0, 0.49, 0.7, 2.0, 15.0] {
        for roundness in [0.0, 37.0, 100.0] {
            cases.push(vec![IrisPin { x: 0.18, y: 0.91, radius_x: 0.45, radius_y: 0.13, angle: 71.0, feather: 0.998, roundness, blur }]);
        }
    }
    cases.push(vec![
        IrisPin { x: 0.2, blur: 20.0, angle: -43.0, ..IrisPin::default() },
        IrisPin { x: 0.7, y: 0.1, blur: 11.0, roundness: 80.0, ..IrisPin::default() },
    ]);
    cases.push(vec![IrisPin { radius_x: 8.0, radius_y: 9.0, ..IrisPin::default() }]);
    cases.push(vec![IrisPin { x: -5.0, ..IrisPin::default() }]);
    for (ch, alpha) in [(1, false), (2, true), (4, true), (6, false)] {
        let src = image(bounds.inflate(3), ch);
        let ctx = Ctx { bounds, mode: ColorMode::Rgb, alpha };
        for pins in &cases {
            check(&src, bounds, &ctx, pins);
            check(&src, Rect::new(-7, 17, 5, 29), &ctx, pins);
        }
    }
}

#[test]
fn iris_takes_any_pin_and_any_samples() {
    for bounds in [Rect::EMPTY, Rect::new(1, -1, 2, 0), Rect::new(-5, 3, 14, 4)] {
        let src = image(bounds, 4);
        let ctx = Ctx { bounds, mode: ColorMode::Rgb, alpha: true };
        for value in [0.0, -1.0, f32::MIN, f32::MAX, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            for field in 0..9 {
                let mut p = IrisPin::default();
                match field {
                    0 => p.x = value,
                    1 => p.y = value,
                    2 => p.radius_x = value,
                    3 => p.radius_y = value,
                    4 => p.angle = value,
                    5 => p.feather = value,
                    6 => p.blur = value,
                    7 => p.roundness = value,
                    _ => {
                        p.radius_x = value;
                        p.radius_y = value;
                    }
                }
                check(&src, bounds, &ctx, &[p]);
            }
        }
    }
    let bounds = Rect::new(-13, -5, 24, 28);
    let ctx = Ctx { bounds, mode: ColorMode::Rgb, alpha: true };
    for value in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 1e30] {
        let mut invalid_samples = image(bounds.inflate(15), 4);
        invalid_samples.data[19] = value;
        invalid_samples.data[47] = value;
        assert_eq!(iris(&invalid_samples, bounds, &ctx, &[IrisPin::default()]).len(), 37 * 33 * 4);
    }
    let pins = vec![IrisPin::default(); 4096];
    check(&image(bounds, 4), Rect::new(0, 0, 1, 1), &ctx, &pins);
    let malformed = Image { rect: bounds, ch: 4, data: vec![] };
    assert!(iris(&malformed, bounds, &ctx, &[IrisPin::default()]).is_empty());
    let no_channels = Image { rect: bounds, ch: 0, data: vec![] };
    assert!(iris(&no_channels, bounds, &ctx, &[IrisPin::default()]).is_empty());
}

#[test]
fn iris_cancellation_after_progress_preserves_source() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let bounds = Rect::new(0, 0, 512, 256);
    let mut source = Surface::new(PixelFormat::RGBA8);
    source.write_region(bounds, &image(bounds, 4).data);
    let original = source.clone();
    let cancelled = AtomicBool::new(false);
    let cancel = || cancelled.load(Ordering::Relaxed);
    let progress = |p| {
        if p > 0.0 {
            cancelled.store(true, Ordering::Relaxed);
        }
    };
    let ctl = Interrupt::new(&cancel, &progress);
    let params = crate::FilterParams::IrisBlur { pins: vec![IrisPin::default()] };
    assert!(crate::apply_in_with(&source, &params, bounds, bounds, None, bounds, &ctl).is_none());
    assert!(cancelled.load(Ordering::Relaxed));
    assert_eq!(source, original);
}

#[test]
fn iris_depths_models_selection_tiles_and_cancellation() {
    let bounds = Rect::new(-17, 11, 96, 84);
    let area = Rect::new(-9, 17, 79, 77);
    let pins = vec![IrisPin { angle: 29.0, roundness: 35.0, blur: 17.0, ..IrisPin::default() }];
    let params = crate::FilterParams::IrisBlur { pins: pins.clone() };
    let mut selection = Surface::new(PixelFormat::GRAY8);
    selection.fill_rect(bounds, &[0.4]);
    selection.fill_rect(Rect::new(3, 19, 35, 44), &[1.0]);
    // Cover every mode/sample pair and both alpha values for each mode and sample.
    for (mi, mode) in [ColorMode::Rgb, ColorMode::Grayscale, ColorMode::Cmyk, ColorMode::Lab].into_iter().enumerate() {
        for (si, sample) in [SampleType::U8, SampleType::U16, SampleType::F32].into_iter().enumerate() {
            for (ai, alpha) in [false, true].into_iter().enumerate() {
                if (mi + si) % 2 != ai {
                    continue;
                }
                let fmt = PixelFormat::new(mode, sample, alpha);
                let mut surface = Surface::new(fmt);
                surface.write_region(bounds, &image(bounds, fmt.channels()).data);
                let ctl = Interrupt::cancel_only(&|| true);
                assert!(crate::apply_in_with(&surface, &params, area, bounds, Some(&selection), bounds, &ctl).is_none());
                let original = surface.clone();
                let ctx = Ctx { bounds, mode, alpha };
                let radius = reach(17.0).ceil() as i32 + 1;
                assert_eq!(params.halo_for(bounds), crate::Halo::Radius(radius));
                // Tile by tile it is the whole picture's blur, but for rounding.
                let source = Image::read(&surface, bounds);
                let mut whole = iris(&source, area, &ctx, &pins);
                crate::mix_selection(&mut whole, area, &selection, &source, alpha);
                let mut want = surface.clone();
                want.write_region(area, &whole);
                for tile in [16, 47, 128] {
                    let got = crate::apply_tiled(&surface, &params, area, bounds, Some(&selection), tile, Some(bounds));
                    let most = if sample == SampleType::U8 { 1.01 / 255.0 } else { 2e-4 };
                    // Sample by sample, so that one that is no number does not pass.
                    assert!(got.read_region(bounds).iter().zip(want.read_region(bounds)).all(|(a, b)| (a - b).abs() < most), "{fmt:?}, tile {tile}");
                }
                assert_eq!(surface, original);
            }
        }
    }
}

#[test]
fn field_band_budget_counts_the_per_row_span_table() {
    // One pixel wide: the per-row span table outweighs the f32 samples, so a band must be
    // charged for it to stay within the budget.
    let area = Rect::new(0, 0, 1, 1_800_000);
    let budget = 256u64 << 20;
    let plan = Bands::plan(area, 5, 1, budget).expect("bands");
    let rows = u64::from(plan.rows);
    let spans = rows * std::mem::size_of::<[(usize, usize); LEVELS + 1]>() as u64;
    assert!(plan.bytes >= spans, "{plan:?} leaves out the span table");
    assert!(plan.bytes <= budget, "{plan:?} exceeds the budget");
}

#[test]
fn field_bands_match_the_tiled_kernel_across_band_seams() {
    let bounds = Rect::new(-17, 11, 140, 230);
    let area = Rect::new(-9, 17, 131, 222);
    let pins = vec![FieldPin { x: 0.2, y: 0.3, blur: 12.0 }, FieldPin { x: 0.8, y: 0.7, blur: 0.0 }, FieldPin { x: 0.5, y: 0.9, blur: 4.0 }];
    let params = crate::FilterParams::FieldBlur { pins: pins.clone() };
    let crate::Halo::Radius(radius) = params.halo_for(bounds) else { panic!("Field Blur has a radius halo") };
    let mut selection = Surface::new(PixelFormat::GRAY8);
    selection.fill_rect(bounds, &[0.4]);
    selection.fill_rect(Rect::new(3, 19, 85, 144), &[1.0]);
    for (fmt, extent) in
        [(PixelFormat::new(ColorMode::Rgb, SampleType::F32, true), Some(bounds)), (PixelFormat::new(ColorMode::Grayscale, SampleType::U16, false), None)]
    {
        let n = fmt.channels();
        let mut surface = Surface::new(fmt);
        surface.write_region(bounds, &image(bounds, n).data);
        let ctx = Ctx { bounds, mode: fmt.mode, alpha: fmt.alpha };
        // Half of one band's bytes: the area splits into two bands with a seam mid-way.
        let whole = Bands::plan(area, radius, n, u64::MAX).expect("one band").bytes;
        let plan = Bands::plan(area, radius, n, whole / 2).expect("bands");
        assert!(plan.rows < area.height(), "{fmt:?}: {plan:?} is one band");
        let got = apply_field_bands(Layer { surface: &surface, selection: Some(&selection), extent }, &params, area, bounds, &Interrupt::NONE, whole / 2)
            .expect("banded")
            .expect("not cancelled");
        let mut want = surface.clone();
        let tile = 64;
        for y in (area.y0..area.y1).step_by(tile) {
            for x in (area.x0..area.x1).step_by(tile) {
                let t = Rect::new(x, y, (x + tile as i32).min(area.x1), (y + tile as i32).min(area.y1));
                let src = match extent {
                    Some(e) => Image::read(&surface, t.inflate(radius).intersect(&e)),
                    None => Image::read(&surface, t.inflate(radius)),
                };
                let mut data = field(&src, t, &ctx, &pins);
                crate::mix_selection(&mut data, t, &selection, &src, fmt.alpha);
                want.write_region(t, &data);
            }
        }
        let (got, want) = (got.read_region(bounds), want.read_region(bounds));
        // Running sums that start at a band edge instead of a tile edge round differently.
        let worst = got.iter().zip(&want).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
        assert!(worst < 1e-4, "{fmt:?}: bands differ from tiles by {worst}");
    }
}

#[test]
fn four_channel_path_blur_matches_generic_sampling_at_edges() {
    let bounds = Rect::new(-17, 4, 52, 39);
    let mut src = image(bounds, 4);
    for px in src.data.as_chunks_mut::<4>().0.iter_mut().step_by(5) {
        px[3] = 0.0;
    }
    let paths = [BlurPath { points: vec![[0.0, 0.1], [0.4, 0.7], [1.0, 0.3]], speed: 120.0, taper: 75.0 }, BlurPath::default()];
    for (mode, alpha) in [(ColorMode::Rgb, true), (ColorMode::Cmyk, false)] {
        let ctx = Ctx { bounds, mode, alpha };
        let actual = path(&src, bounds, &ctx, &paths);
        let expected = path_impl::<0>(&src, bounds, &ctx, &paths);
        assert_eq!(actual.len(), expected.len());
        for (a, b) in actual.iter().zip(&expected) {
            assert_eq!(a.to_bits(), b.to_bits());
        }
    }
}
