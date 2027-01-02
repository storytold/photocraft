//! #27666: Crystallize borders between cells are anti-aliased in a band about 1 px wide,
//! while cell interiors and flat areas keep their exact colours, tiling does not change pixels,
//! transparent neighbours do not bleed RGB (#27663), zero-alpha blends keep the owner's colour,
//! and Pointillize is unchanged.

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_raster::Surface;

use super::*;
use crate::{FilterParams, apply_tiled};

fn bits_equal(a: &[f32], b: &[f32]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.to_bits() == y.to_bits())
}

fn split_image(bounds: Rect, left: [f32; 3], right: [f32; 3]) -> Image {
    let mid = (bounds.x0 + bounds.x1) / 2;
    let mut img = Image::new(bounds, 3);
    for (i, px) in img.data.as_chunks_mut::<3>().0.iter_mut().enumerate() {
        let (x, _) = xy(bounds, i);
        *px = if x < mid { left } else { right };
    }
    img
}

/// Along borders between cells of two distinct colours, mixed pixels appear in a ~1 px band
/// for both small cells (< 32 px spacing) and large cells (>= 32 px spacing, `crystallize_span`).
#[test]
fn crystallize_borders_have_one_pixel_antialiased_band_for_small_and_large_cells() {
    let bounds = Rect::new(0, 0, 200, 120);
    let (w, h) = (bounds.width() as usize, bounds.height() as usize);
    let ctx = Ctx { bounds, mode: ColorMode::Rgb, alpha: false };
    let grey = [128.0 / 255.0, 128.0 / 255.0, 128.0 / 255.0];
    let orange = [1.0, 128.0 / 255.0, 0.0];
    let src = split_image(bounds, grey, orange);

    // 20.0 -> spacing 14.0 (< 32), 60.0 -> spacing 42.0 (>= 32), 300.0 -> spacing 210.0 (>= 32).
    for cell_size in [20.0f32, 60.0, 300.0] {
        let mut total_mixed = 0usize;
        let mut distinct_reds = std::collections::HashSet::new();
        for seed in 0..4u32 {
            let fast = crystallize(&src, bounds, &ctx, cell_size, seed);
            let direct = crystallize_direct(&src, bounds, &ctx, cell_size, seed);
            assert!(bits_equal(&fast, &direct), "fast vs direct mismatch at cell_size={cell_size} seed={seed}");

            let pixels = fast.as_chunks::<3>().0;
            let is_pure = |p: [f32; 3]| bits_equal(&p, &grey) || bits_equal(&p, &orange);
            let mut mixed_in_seed = 0usize;
            for y in 0..h {
                for x in 0..w {
                    let p = pixels[y * w + x];
                    if is_pure(p) {
                        continue;
                    }
                    mixed_in_seed += 1;
                    // Every mixed pixel must lie strictly between the two cell colours.
                    assert!(p[0] > grey[0] && p[0] < orange[0], "red out of range at ({x},{y}) cell_size={cell_size}: {}", p[0]);
                    assert!((p[1] - grey[1]).abs() < 1e-6, "green drifted at ({x},{y}): {}", p[1]);
                    assert!(p[2] > orange[2] && p[2] < grey[2], "blue out of range at ({x},{y}): {}", p[2]);
                    distinct_reds.insert((p[0] * 255.0).round() as i32);

                    // A ~1 px border band has a pure cell colour within 1 pixel in at least one
                    // cardinal direction (never a wide blurred interior).
                    let near_pure = (x > 0 && is_pure(pixels[y * w + x - 1]))
                        || (x + 1 < w && is_pure(pixels[y * w + x + 1]))
                        || (y > 0 && is_pure(pixels[(y - 1) * w + x]))
                        || (y + 1 < h && is_pure(pixels[(y + 1) * w + x]));
                    assert!(near_pure, "mixed pixel at ({x},{y}) is wider than ~1 px band (cell_size={cell_size}, seed={seed})");
                }
            }
            // Mixed pixels are confined to borders, never flooding cell interiors.
            assert!(mixed_in_seed < w * h / 5, "too many mixed pixels ({mixed_in_seed}) at cell_size={cell_size} seed={seed}");
            total_mixed += mixed_in_seed;
        }
        assert!(total_mixed > 0, "expected anti-aliased border pixels at cell_size={cell_size}");
        assert!(distinct_reds.len() >= 4, "expected smooth range of shades at cell_size={cell_size}, got {distinct_reds:?}");
    }
}

/// Flat areas keep their exact colour bit-for-bit, with no rounding drift across cell borders.
#[test]
fn crystallize_flat_areas_keep_exact_colour() {
    let bounds = Rect::new(0, 0, 100, 80);
    let ctx = Ctx { bounds, mode: ColorMode::Rgb, alpha: false };
    for flat in [[128.0 / 255.0; 3], [1.0, 128.0 / 255.0, 0.0]] {
        let mut src = Image::new(bounds, 3);
        for px in src.data.as_chunks_mut::<3>().0 {
            *px = flat;
        }
        for cell_size in [10.0f32, 60.0] {
            let out = crystallize(&src, bounds, &ctx, cell_size, 7);
            for (i, px) in out.as_chunks::<3>().0.iter().enumerate() {
                assert!(bits_equal(px, &flat), "flat pixel {i} drifted at cell_size={cell_size}: {px:?} != {flat:?}");
            }
        }
    }
}

/// Tiling the image into different tile sizes produces bit-for-bit identical output for both
/// small and large cells.
#[test]
fn crystallize_antialiased_borders_are_tile_invariant() {
    let bounds = Rect::new(-13, -7, 147, 113);
    let src = split_image(bounds, [0.0; 3], [1.0; 3]);
    let mut surface = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, false));
    surface.write_region(bounds, &src.data);

    for cell_size in [20.0f32, 60.0, 300.0] {
        let params = FilterParams::Crystallize { cell_size, seed: 42 };
        let reference = apply_tiled(&surface, &params, bounds, bounds, None, 256, Some(bounds)).read_region(bounds);
        for tile in [13, 31, 64] {
            let got = apply_tiled(&surface, &params, bounds, bounds, None, tile, Some(bounds)).read_region(bounds);
            assert!(bits_equal(&got, &reference), "tile={tile} diverged from single-tile output at cell_size={cell_size}");
        }
    }
}

/// #27663: A zero-alpha cell does not affect a visible neighbour's RGB, even at very low alpha.
#[test]
fn crystallize_border_mixing_does_not_bleed_transparent_rgb() {
    let bounds = Rect::new(0, 0, 160, 100);
    let ctx = Ctx { bounds, mode: ColorMode::Rgb, alpha: true };
    let transparent_blue = [0.0f32, 0.0, 1.0, 0.0];
    let mut src = Image::new(bounds, 4);
    for orange_alpha in [1.0, 1e-7] {
        let orange = [1.0, 0.5, 0.0, orange_alpha];
        for (i, px) in src.data.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let (x, _) = xy(bounds, i);
            *px = if x < 80 { orange } else { transparent_blue };
        }

        for cell_size in [20.0f32, 60.0] {
            let fast = crystallize(&src, bounds, &ctx, cell_size, 3);
            let direct = crystallize_direct(&src, bounds, &ctx, cell_size, 3);
            assert!(bits_equal(&fast, &direct), "fast vs direct mismatch with alpha at cell_size={cell_size}");

            let mut partial_alpha = 0usize;
            for px in fast.as_chunks::<4>().0 {
                let a = px[3];
                if a > 0.0 && a < orange_alpha {
                    partial_alpha += 1;
                }
                if a > 0.0 {
                    assert!(bits_equal(&px[..3], &orange[..3]), "border RGB changed at cell_size={cell_size}, source alpha={orange_alpha}: {px:?}");
                }
            }
            assert!(partial_alpha > 0, "expected anti-aliased alpha border pixels at cell_size={cell_size}, source alpha={orange_alpha}");
        }
    }
}

#[test]
fn crystallize_border_blends_keep_hidden_and_low_alpha_colours() {
    let orange = [1.0, 0.5, 0.0, 0.0];
    let blue = [0.0, 0.0, 1.0, 0.0];
    let mut mixed = [0.0; 4];
    for (owner, neighbour) in [(orange, blue), (blue, orange)] {
        cells::mix_cells(&mut mixed, &owner, &neighbour, 0.25, true);
        assert!(bits_equal(&mixed, &owner), "zero alpha should keep the owner's stored colour: {mixed:?}");
    }

    let faint_orange = [1.0, 0.5, 0.0, 1e-7];
    cells::mix_cells(&mut mixed, &faint_orange, &blue, 0.25, true);
    assert!(mixed[3] > 0.0 && mixed[3] < faint_orange[3]);
    assert!(bits_equal(&mixed[..3], &faint_orange[..3]), "positive alpha should keep the visible colour: {mixed:?}");
}

/// Pointillize shares the site grid and `certified_dot_span` machinery and must stay bit-for-bit
/// identical to `pointillize_direct` at both small and large cell sizes.
#[test]
fn pointillize_matches_direct_for_small_and_large_cells() {
    let bounds = Rect::new(0, 0, 120, 90);
    let ctx = Ctx { bounds, mode: ColorMode::Rgb, alpha: true };
    let mut src = Image::new(bounds, 4);
    for (i, px) in src.data.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let (x, y) = xy(bounds, i);
        *px = [x as f32 / 120.0, y as f32 / 90.0, 0.25, 1.0];
    }
    let bg = [1.0, 1.0, 1.0, 1.0];
    for cell_size in [10.0f32, 60.0] {
        let fast = pointillize(&src, bounds, &ctx, cell_size, 11, bg);
        let direct = pointillize_direct(&src, bounds, &ctx, cell_size, 11, bg);
        assert!(bits_equal(&fast, &direct), "pointillize fast vs direct diverged at cell_size={cell_size}");
    }
}
