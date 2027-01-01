//! #32020: Smart Sharpen (Gaussian Blur) gives the gentler, narrower halo of
//! the reference application's current filter while keeping the older variant
//! available for Use Legacy.

use super::*;
use photocraft_color::PixelFormat;
use photocraft_geom::Rect;
use photocraft_raster::{Interrupt, Surface};

struct EdgeCase {
    left: u8,
    right: u8,
    current_before: &'static [u8],
    current_after: &'static [u8],
    legacy_before: &'static [u8],
    legacy_after: &'static [u8],
}

const EDGES: [EdgeCase; 3] = [
    EdgeCase {
        left: 64,
        right: 192,
        current_before: &[64, 62, 59, 50, 37, 21],
        current_after: &[241, 221, 207, 198, 193, 192, 192],
        legacy_before: &[60, 56, 49, 38, 24, 8],
        legacy_after: &[248, 232, 218, 207, 200, 196, 193],
    },
    EdgeCase {
        left: 20,
        right: 60,
        current_before: &[20, 20, 19, 16, 12, 6],
        current_after: &[75, 69, 65, 62, 60, 60, 60],
        legacy_before: &[19, 18, 15, 12, 8, 3],
        legacy_after: &[77, 72, 68, 65, 62, 61, 60],
    },
    EdgeCase {
        left: 195,
        right: 235,
        current_before: &[195, 195, 194, 191, 187, 181],
        current_after: &[250, 244, 240, 237, 235],
        legacy_before: &[194, 193, 190, 187, 183, 178],
        legacy_after: &[252, 247, 243, 240, 237, 236, 235],
    },
];

fn vertical_edge(format: PixelFormat, width: i32, height: i32, split: i32, left: u8, right: u8) -> Surface {
    let bounds = Rect::new(0, 0, width, height);
    let mut surface = Surface::new(format);
    let lo = left as f32 / 255.0;
    let hi = right as f32 / 255.0;
    let mut data = Vec::with_capacity(width as usize * height as usize * 4);
    for _y in 0..height {
        for x in 0..width {
            let v = if x < split { lo } else { hi };
            data.extend_from_slice(&[v, v, v, 1.0]);
        }
    }
    surface.write_region(bounds, &data);
    surface
}

fn channel_u8(surface: &Surface, x: i32, y: i32) -> u8 {
    (surface.sample_channel(x, y, 0).clamp(0.0, 1.0) * 255.0).round() as u8
}

#[test]
fn smart_sharpen_gaussian_edges_match_current_reference() {
    let (width, height, split, mid_y) = (64, 32, 32, 16);
    let bounds = Rect::new(0, 0, width, height);
    let params = FilterParams::SmartSharpen { amount: 100.0, radius: 3.0, reduce_noise: 0.0 };

    for edge in &EDGES {
        let src = vertical_edge(PixelFormat::RGBA8, width, height, split, edge.left, edge.right);
        let out = apply_in(&src, &params, bounds, bounds, None, bounds);
        let actual_before: Vec<u8> = (split - edge.current_before.len() as i32..split).map(|x| channel_u8(&out, x, mid_y)).collect();
        let actual_after: Vec<u8> = (split..split + edge.current_after.len() as i32).map(|x| channel_u8(&out, x, mid_y)).collect();
        for (i, (&got, &want)) in actual_before.iter().zip(edge.current_before).enumerate() {
            assert!(got.abs_diff(want) <= 2, "edge {}->{} before[{i}]: got {actual_before:?}, want {:?}", edge.left, edge.right, edge.current_before);
        }
        for (i, (&got, &want)) in actual_after.iter().zip(edge.current_after).enumerate() {
            assert!(got.abs_diff(want) <= 2, "edge {}->{} after[{i}]: got {actual_after:?}, want {:?}", edge.left, edge.right, edge.current_after);
        }
    }

    // Single white pixel (255) on 128 leaves ~127 126 126 on each side.
    let (iw, ih, cx, cy) = (33, 33, 16, 16);
    let ibounds = Rect::new(0, 0, iw, ih);
    let mut impulse = Surface::new(PixelFormat::RGBA8);
    let bg = 128.0 / 255.0;
    impulse.fill_rect(ibounds, &[bg, bg, bg, 1.0]);
    impulse.write_region(Rect::new(cx, cy, cx + 1, cy + 1), &[1.0, 1.0, 1.0, 1.0]);
    let out = apply_in(&impulse, &params, ibounds, ibounds, None, ibounds);
    let left_side: Vec<u8> = (cx - 3..cx).map(|x| channel_u8(&out, x, cy)).collect();
    let right_side: Vec<u8> = (cx + 1..=cx + 3).rev().map(|x| channel_u8(&out, x, cy)).collect();
    assert_eq!(left_side, right_side, "impulse halo must stay symmetric");
    for (i, (&got, want)) in left_side.iter().zip([127u8, 126, 126]).enumerate() {
        assert!(got.abs_diff(want) <= 2, "impulse[{i}]: got {left_side:?}, want [127, 126, 126]");
    }
}

#[test]
fn smart_sharpen_gaussian_16bit_matches_8bit_and_keeps_flat_unchanged() {
    let (width, height, split, mid_y) = (64, 32, 32, 16);
    let bounds = Rect::new(0, 0, width, height);
    let params = FilterParams::SmartSharpen { amount: 100.0, radius: 3.0, reduce_noise: 0.0 };

    for edge in &EDGES {
        let src8 = vertical_edge(PixelFormat::RGBA8, width, height, split, edge.left, edge.right);
        let src16 = vertical_edge(PixelFormat::RGBA16, width, height, split, edge.left, edge.right);
        let out8 = apply_in(&src8, &params, bounds, bounds, None, bounds);
        let out16 = apply_in(&src16, &params, bounds, bounds, None, bounds);
        for x in split - edge.current_before.len() as i32..split + edge.current_after.len() as i32 {
            let v8 = channel_u8(&out8, x, mid_y);
            let v16 = channel_u8(&out16, x, mid_y);
            assert_eq!(v16, v8, "edge {}->{} x={x}: 16-bit {v16} != 8-bit {v8}", edge.left, edge.right);
        }
    }

    for format in [PixelFormat::RGBA8, PixelFormat::RGBA16] {
        let flat = vertical_edge(format, 32, 32, 16, 128, 128);
        let out = apply_in(&flat, &params, Rect::new(0, 0, 32, 32), Rect::new(0, 0, 32, 32), None, Rect::new(0, 0, 32, 32));
        assert_eq!(out.to_interleaved(Rect::new(0, 0, 32, 32)), flat.to_interleaved(Rect::new(0, 0, 32, 32)), "{format:?} flat image changed");
    }
}

#[test]
fn unsharp_mask_keeps_existing_halo() {
    let (width, height, split, mid_y) = (64, 32, 32, 16);
    let bounds = Rect::new(0, 0, width, height);
    let edge = &EDGES[0];
    let src = vertical_edge(PixelFormat::RGBA8, width, height, split, edge.left, edge.right);
    let params = FilterParams::UnsharpMask { amount: 100.0, radius: 3.0, threshold: 0.0 };
    let out = apply_in(&src, &params, bounds, bounds, None, bounds);
    let actual_before: Vec<u8> = (split - edge.legacy_before.len() as i32..split).map(|x| channel_u8(&out, x, mid_y)).collect();
    let actual_after: Vec<u8> = (split..split + edge.legacy_after.len() as i32).map(|x| channel_u8(&out, x, mid_y)).collect();
    for (i, (&got, &want)) in actual_before.iter().zip(edge.legacy_before).enumerate() {
        assert!(got.abs_diff(want) <= 1, "Unsharp Mask before[{i}]: got {actual_before:?}, want {:?}", edge.legacy_before);
    }
    for (i, (&got, &want)) in actual_after.iter().zip(edge.legacy_after).enumerate() {
        assert!(got.abs_diff(want) <= 1, "Unsharp Mask after[{i}]: got {actual_after:?}, want {:?}", edge.legacy_after);
    }
}

#[test]
fn smart_sharpen_large_radius_preview_matches_exact_result() {
    let (width, height, split, mid_y) = (256, 32, 128, 16);
    let bounds = Rect::new(0, 0, width, height);
    let src = vertical_edge(PixelFormat::RGBA8, width, height, split, 64, 192);
    for radius in [24.0, 48.0] {
        let params = FilterParams::SmartSharpen { amount: 100.0, radius, reduce_noise: 0.0 };
        let exact = try_apply_in_with(&src, &params, bounds, bounds, None, bounds, &Interrupt::NONE).unwrap();
        let preview = try_apply_preview_in_with(&src, &params, bounds, bounds, None, bounds, &Interrupt::NONE).unwrap();
        for x in 0..width {
            let e = channel_u8(&exact, x, mid_y);
            let p = channel_u8(&preview, x, mid_y);
            assert!(p.abs_diff(e) <= 2, "radius {radius} x={x}: preview {p} vs exact {e}");
        }
    }
}

#[test]
fn smart_sharpen_legacy_variant_keeps_older_halo() {
    let (width, height, split, mid_y) = (64, 32, 32, 16);
    let bounds = Rect::new(0, 0, width, height);
    let ctx = Ctx { bounds, mode: photocraft_color::ColorMode::Rgb, alpha: true };
    let params = sharpen::SmartGaussian { amount: 100.0, radius: 3.0, reduce_noise: 0.0, legacy: true };

    for edge in &EDGES {
        let src_surface = vertical_edge(PixelFormat::RGBA8, width, height, split, edge.left, edge.right);
        let halo = sharpen::exact::halo(params.radius);
        let src = Image::read_clamped(&src_surface, bounds.inflate(halo), bounds);
        let data = sharpen::smart_with_gaussian(&src, bounds, &ctx, params, &Interrupt::NONE).unwrap();
        let mut out = Surface::new(PixelFormat::RGBA8);
        out.write_region(bounds, &data);
        let actual_before: Vec<u8> = (split - edge.legacy_before.len() as i32..split).map(|x| channel_u8(&out, x, mid_y)).collect();
        let actual_after: Vec<u8> = (split..split + edge.legacy_after.len() as i32).map(|x| channel_u8(&out, x, mid_y)).collect();
        for (i, (&got, &want)) in actual_before.iter().zip(edge.legacy_before).enumerate() {
            assert!(got.abs_diff(want) <= 2, "legacy edge {}->{} before[{i}]: got {actual_before:?}, want {:?}", edge.left, edge.right, edge.legacy_before);
        }
        for (i, (&got, &want)) in actual_after.iter().zip(edge.legacy_after).enumerate() {
            assert!(got.abs_diff(want) <= 2, "legacy edge {}->{} after[{i}]: got {actual_after:?}, want {:?}", edge.left, edge.right, edge.legacy_after);
        }
    }
}

#[test]
fn smart_sharpen_unmeasured_settings_preserve_previous_output() {
    let (width, height, split, mid_y) = (64, 32, 32, 16);
    let bounds = Rect::new(0, 0, width, height);
    let src = vertical_edge(PixelFormat::RGBA8, width, height, split, 64, 192);
    let ctx = Ctx { bounds, mode: photocraft_color::ColorMode::Rgb, alpha: true };

    // Command defaults (Amount 100%, Radius 1 px, Reduce Noise 10%) were not measured
    // and must keep the previous unsharp-style Gaussian output (adjacent pixels [26, 230]).
    let default_params = FilterParams::SmartSharpen { amount: 100.0, radius: 1.0, reduce_noise: 10.0 };
    let default_out = apply_in(&src, &default_params, bounds, bounds, None, bounds);
    assert_eq!([channel_u8(&default_out, split - 1, mid_y), channel_u8(&default_out, split, mid_y)], [26, 230]);

    // Unmeasured radii and Reduce Noise > 0% (including at Radius 3 px) must match the
    // uncalibrated baseline exactly. Radius 3 px with Reduce Noise 10% is also checked against
    // the frozen original kernel in sharpen/tests.rs, independent of the helpers used here.
    for (radius, reduce_noise) in [(1.0, 0.0), (1.0, 10.0), (2.0, 0.0), (3.0, 10.0), (5.0, 0.0)] {
        let params = FilterParams::SmartSharpen { amount: 100.0, radius, reduce_noise };
        let actual = apply_in(&src, &params, bounds, bounds, None, bounds);

        let halo = sharpen::exact::halo(radius);
        let img = Image::read_clamped(&src, bounds.inflate(halo), bounds);
        let legacy_data =
            sharpen::smart_with_gaussian(&img, bounds, &ctx, sharpen::SmartGaussian { amount: 100.0, radius, reduce_noise, legacy: true }, &Interrupt::NONE)
                .unwrap();
        let mut expected = Surface::new(PixelFormat::RGBA8);
        expected.write_region(bounds, &legacy_data);

        assert_eq!(
            actual.to_interleaved(bounds),
            expected.to_interleaved(bounds),
            "unmeasured (radius={radius}, reduce_noise={reduce_noise}) diverged from baseline"
        );
    }
}
