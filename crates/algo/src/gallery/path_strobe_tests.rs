//! #31522: Path Blur's Strobe Strength and Strobe Flashes break the streak into separate sharp copies.

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use super::{path, path_impl};
use crate::image::Image;
use crate::{BlurPath, Ctx, FilterParams, apply};

const ACROSS: [[f32; 2]; 2] = [[0.2, 0.5], [0.8, 0.5]];
const DIAGONAL: [[f32; 2]; 2] = [[0.0, 0.0], [1.0, 1.0]];

fn single_white_pixel(area: Rect, x: i32, y: i32) -> Surface {
    let mut layer = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, true));
    layer.fill_rect(area, &[0.0, 0.0, 0.0, 1.0]);
    layer.fill_rect(Rect::new(x, y, x + 1, y + 1), &[1.0; 4]);
    layer
}

fn run_path_blur(layer: &Surface, area: Rect, points: [[f32; 2]; 2], speed: f32, strobe_strength: u32, strobe_flashes: u32) -> Surface {
    apply(
        layer,
        &FilterParams::PathBlur { paths: vec![BlurPath { points: points.to_vec(), speed, taper: 0.0 }], centered: true, strobe_strength, strobe_flashes },
        area,
        area,
        None,
    )
}

fn level(layer: &Surface, x: i32, y: i32) -> f32 {
    layer.pixel(x, y)[0] * 255.0
}

#[test]
fn measured_strobe_copies_match_reference_table() {
    let area = Rect::new(0, 0, 400, 40);
    let y = 20;
    let src = single_white_pixel(area, 200, y);

    // Row 1: 100%, 4 flashes -> four copies of 64 at x = 176, 192, 208, 224, nothing between them.
    let r1 = run_path_blur(&src, area, ACROSS, 48.0, 100, 4);
    let four_places = [176, 192, 208, 224];
    for x in 160..=240 {
        let v = level(&r1, x, y);
        if four_places.contains(&x) {
            assert!((v - 64.0).abs() <= 2.0, "100%/4 at x={x}: got {v}, expected ~64");
        } else {
            assert!(v.abs() < 1e-4, "100%/4 between copies at x={x}: got {v}, expected 0");
        }
    }

    // Row 2: 100%, 2 flashes -> two copies of 128 at x = 176 and 224, nothing between them.
    let r2 = run_path_blur(&src, area, ACROSS, 48.0, 100, 2);
    let two_places = [176, 224];
    for x in 160..=240 {
        let v = level(&r2, x, y);
        if two_places.contains(&x) {
            assert!((v - 128.0).abs() <= 2.0, "100%/2 at x={x}: got {v}, expected ~128");
        } else {
            assert!(v.abs() < 1e-4, "100%/2 between copies at x={x}: got {v}, expected 0");
        }
    }

    // Row 3: 50%, 4 flashes -> copies of 34 to 35 at the same four places, and an even 3 between them.
    let r3 = run_path_blur(&src, area, ACROSS, 48.0, 50, 4);
    let first_between = level(&r3, 177, y);
    for x in 176..=224 {
        let v = level(&r3, x, y);
        if four_places.contains(&x) {
            assert!((v - 34.5).abs() <= 2.0, "50%/4 at x={x}: got {v}, expected 34..35");
        } else {
            assert!((v - 3.0).abs() <= 2.0, "50%/4 between copies at x={x}: got {v}, expected ~3");
            assert!((v - first_between).abs() < 0.01, "50%/4 between copies should be even at x={x}: {v} vs {first_between}");
        }
    }
    assert!(level(&r3, 175, y).abs() < 1e-4 && level(&r3, 225, y).abs() < 1e-4);
}

#[test]
fn strength_zero_is_bit_identical_for_any_flash_count() {
    let area = Rect::new(0, 0, 80, 40);
    let src = single_white_pixel(area, 40, 20);
    let paths = vec![
        BlurPath { points: vec![[0.1, 0.2], [0.5, 0.6], [0.9, 0.4]], speed: 24.0, taper: 50.0 },
        BlurPath { points: ACROSS.to_vec(), speed: 12.0, taper: 0.0 },
    ];
    let baseline = apply(&src, &FilterParams::PathBlur { paths: paths.clone(), centered: true, strobe_strength: 0, strobe_flashes: 4 }, area, area, None)
        .read_region(area);
    for flashes in [0, 1, 2, 17, 100] {
        let actual =
            apply(&src, &FilterParams::PathBlur { paths: paths.clone(), centered: true, strobe_strength: 0, strobe_flashes: flashes }, area, area, None)
                .read_region(area);
        assert_eq!(actual.len(), baseline.len());
        for (a, b) in actual.iter().zip(&baseline) {
            assert_eq!(a.to_bits(), b.to_bits(), "strength 0 with {flashes} flashes diverged");
        }
    }
}

#[test]
fn one_flash_and_hundred_flashes_do_not_crash() {
    let area = Rect::new(0, 0, 120, 20);
    let src = single_white_pixel(area, 60, 10);
    for (strength, flashes) in [(100, 1), (50, 1), (100, 100), (50, 100), (100, 0), (200, 200)] {
        let out = run_path_blur(&src, area, ACROSS, 48.0, strength, flashes);
        let row: Vec<f32> = (0..120).map(|x| level(&out, x, 10)).collect();
        assert!(row.iter().all(|v| v.is_finite()), "strength={strength}, flashes={flashes}: non-finite pixel");
        let sum: f32 = row.iter().sum();
        assert!((sum - 255.0).abs() < 0.5, "strength={strength}, flashes={flashes}: light sum {sum}");
    }
}

#[test]
fn even_grey_and_semitransparent_images_do_not_change_at_any_strength() {
    let area = Rect::new(0, 0, 64, 64);
    let curve = vec![[0.1, 0.9], [0.5, 0.2], [0.9, 0.8]];
    for colour in [[0.5, 0.5, 0.5, 1.0], [0.25, 0.5, 0.75, 0.6]] {
        let mut layer = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, true));
        layer.fill_rect(area, &colour);
        for strength in [0, 25, 50, 75, 100] {
            for flashes in [1, 2, 4, 100] {
                let paths = vec![BlurPath { points: curve.clone(), speed: 36.0, taper: 40.0 }, BlurPath { speed: 18.0, ..BlurPath::default() }];
                let out =
                    apply(&layer, &FilterParams::PathBlur { paths, centered: true, strobe_strength: strength, strobe_flashes: flashes }, area, area, None);
                for (x, y) in [(0, 0), (63, 63), (32, 24), (11, 51)] {
                    let px = out.pixel(x, y);
                    assert!(
                        px.iter().zip(colour).all(|(v, want)| (v - want).abs() < 1e-4),
                        "colour={colour:?}, strength={strength}, flashes={flashes}, ({x}, {y}): {px:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn diagonal_and_extreme_coordinates_with_strobe() {
    let area = Rect::new(0, 0, 80, 80);
    let src = single_white_pixel(area, 40, 40);
    let out = run_path_blur(&src, area, DIAGONAL, 32.0, 100, 4);
    let total: f32 = (0..80).flat_map(|y| (0..80).map(move |x| (x, y))).map(|(x, y)| level(&out, x, y)).sum();
    assert!((total - 255.0).abs() < 0.5, "diagonal strobe light sum {total}");

    for (x0, edge) in [(i32::MIN, i32::MIN), (i32::MAX - 256, i32::MAX - 1)] {
        let extreme = Rect::new(x0, 0, x0 + 256, 8);
        let mut layer = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, true));
        layer.fill_rect(extreme, &[0.0, 0.0, 0.0, 1.0]);
        layer.fill_rect(Rect::new(edge, 0, edge + 1, 8), &[1.0; 4]);
        let out = run_path_blur(&layer, extreme, ACROSS, 48.0, 100, 4);
        let edge_val = out.pixel(edge, 4)[0];
        assert!(edge_val > 0.45 && edge_val < 0.80, "extreme x0={x0}: edge {edge_val}");
    }
}

#[test]
fn four_channel_strobe_matches_generic_path_impl() {
    let bounds = Rect::new(-11, 3, 45, 31);
    let len = bounds.width() as usize * bounds.height() as usize * 4;
    let mut data = vec![0.0f32; len];
    for (i, v) in data.iter_mut().enumerate() {
        *v = ((i * 37 + 13) % 251) as f32 / 250.0;
    }
    let src = Image { rect: bounds, ch: 4, data };
    let paths = [BlurPath { points: vec![[0.0, 0.2], [0.5, 0.8], [1.0, 0.3]], speed: 48.0, taper: 35.0 }];
    for (mode, alpha) in [(ColorMode::Rgb, true), (ColorMode::Cmyk, false)] {
        let ctx = Ctx { bounds, mode, alpha };
        let actual = path(&src, bounds, &ctx, &paths, true, 60, 5);
        let expected = path_impl::<0>(&src, bounds, &ctx, &paths, true, 60, 5);
        assert_eq!(actual.len(), expected.len());
        for (a, b) in actual.iter().zip(&expected) {
            assert_eq!(a.to_bits(), b.to_bits());
        }
    }
}

#[test]
fn serde_defaults_for_path_blur_without_strobe_fields() {
    let decoded: FilterParams = serde_json::from_str(r#"{"filter":"pathBlur","paths":[]}"#).unwrap();
    assert_eq!(decoded, FilterParams::PathBlur { paths: Vec::new(), centered: true, strobe_strength: 0, strobe_flashes: 4 });
}
