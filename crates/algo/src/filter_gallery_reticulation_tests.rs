//! Reticulation (`filter.gallery.reticulation`): film-grain blobs across all tones, levels, density, and edges (#28815).

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{FilterParams, GalleryEffect, GalleryFilter, apply_tiled};

const SIDE: i32 = 128;
const BOUNDS: Rect = Rect::new(0, 0, SIDE, SIDE);

fn render_with(s: &Surface, bounds: Rect, params: (f32, f32, f32), colors: ([f32; 3], [f32; 3]), tile: i32) -> Vec<f32> {
    let (den, fl, bl) = params;
    let (fg, bg) = colors;
    let mut e = GalleryEffect::new(GalleryFilter::Reticulation);
    e.set("density", den);
    e.set("foregroundLevel", fl);
    e.set("backgroundLevel", bl);
    e.foreground = [fg[0], fg[1], fg[2], 1.0];
    e.background = [bg[0], bg[1], bg[2], 1.0];
    apply_tiled(s, &FilterParams::FilterGallery { effects: vec![e] }, bounds, bounds, None, tile, Some(bounds)).read_region(bounds)
}

fn rgb_surface(w: i32, h: i32, fill: impl Fn(i32, i32) -> [f32; 4]) -> Surface {
    let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, true));
    for y in 0..h {
        for x in 0..w {
            s.write_pixel(x, y, &fill(x, y));
        }
    }
    s
}

fn mean_std(vals: &[f32]) -> (f32, f32) {
    let n = vals.len() as f32;
    let m = vals.iter().sum::<f32>() / n;
    let v = vals.iter().map(|&x| (x - m) * (x - m)).sum::<f32>() / n;
    (m, v.sqrt())
}

fn pearson(xs: &[f32], ys: &[f32]) -> f32 {
    let (mx, sx) = mean_std(xs);
    let (my, sy) = mean_std(ys);
    if sx < 1e-6 || sy < 1e-6 {
        return 0.0;
    }
    let cov = xs.iter().zip(ys).map(|(&x, &y)| (x - mx) * (y - my)).sum::<f32>() / xs.len() as f32;
    cov / (sx * sy)
}

#[test]
fn reticulation_grain_covers_all_tones_and_density_controls_grain() {
    let lums_of = |v: f32, den: f32| -> (Vec<f32>, f32, f32) {
        let s = rgb_surface(SIDE, SIDE, |x, y| {
            let a = if (x + y) % 4 == 0 { 0.3 } else { 0.8 };
            [v, v, v, a]
        });
        let out = render_with(&s, BOUNDS, (den, 40.0, 5.0), ([0.0; 3], [1.0; 3]), 256);
        for (idx, p) in out.as_chunks::<4>().0.iter().enumerate() {
            let x = idx as i32 % SIDE;
            let y = idx as i32 / SIDE;
            let expected_a = if (x + y) % 4 == 0 { 0.3 } else { 0.8 };
            assert!((p[3] - expected_a).abs() < 1e-6, "transparency changed at ({x},{y})");
        }
        let grid: Vec<f32> = out.as_chunks::<4>().0.iter().map(|p| p[0] * 255.0).collect();
        let (mut n0, mut n1, mut d0, mut d3) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        for y in 0..SIDE as usize {
            for x in 0..(SIDE as usize - 3) {
                let i = y * SIDE as usize + x;
                n0.push(grid[i]);
                n1.push(grid[i + 1]);
                d0.push(grid[i]);
                d3.push(grid[i + 3]);
            }
        }
        (grid, pearson(&n0, &n1), pearson(&d0, &d3))
    };

    // Defaults: flat black, white, mid-gray all show grain, and 1px neighbors are clearly more alike than 3px apart.
    for (v, label) in [(0.0, "black"), (0.5, "gray"), (1.0, "white")] {
        let (grid, corr1, corr3) = lums_of(v, 12.0);
        let (_, std) = mean_std(&grid);
        assert!(std > 18.0, "{label}: default grain std too small: {std}");
        assert!(corr1 > 0.35 && corr1 > corr3 + 0.25, "{label}: grain must form soft ~2-3px blobs (c1={corr1}, c3={corr3})");
    }

    // Density 0 gives no grain; Density 50 gives much less grain and lighter tones than Density 0.
    let (blk_def, _, _) = lums_of(0.0, 12.0);
    let (blk_d0, _, _) = lums_of(0.0, 0.0);
    let (blk_d50, _, _) = lums_of(0.0, 50.0);
    let (wht_def, _, _) = lums_of(1.0, 12.0);
    let (wht_d0, _, _) = lums_of(1.0, 0.0);
    let (wht_d50, _, _) = lums_of(1.0, 50.0);

    let (bm0, bs0) = mean_std(&blk_d0);
    let (bm50, bs50) = mean_std(&blk_d50);
    let (_, bs_def) = mean_std(&blk_def);
    let (wm0, ws0) = mean_std(&wht_d0);
    let (wm50, ws50) = mean_std(&wht_d50);
    let (_, ws_def) = mean_std(&wht_def);

    assert!(bs0 < 0.1 && ws0 < 0.1, "density 0 must have zero grain in flats: ({bs0}, {ws0})");
    assert!(bs50 < bs_def * 0.4 && ws50 < ws_def * 0.3, "density 50 must have much less grain than default");
    assert!(bm50 > bm0 + 40.0 && wm50 > wm0 + 30.0, "density 50 must be lighter than density 0: black {bm0}->{bm50}, white {wm0}->{wm50}");
}

#[test]
fn reticulation_levels_clamp_darks_and_lights_as_measured() {
    let mean_flat = |v: f32, fl: f32, bl: f32| -> f32 {
        let s = rgb_surface(64, 64, |_, _| [v, v, v, 1.0]);
        let out = render_with(&s, Rect::new(0, 0, 64, 64), (12.0, fl, bl), ([0.0; 3], [1.0; 3]), 256);
        let grid: Vec<f32> = out.as_chunks::<4>().0.iter().map(|p| p[0] * 255.0).collect();
        mean_std(&grid).0
    };

    // Black stays equally dark across FG Level 0, 40, 50; gray 64 gets clamped at FL=40/50 but is clearly lighter at FL=0.
    let b_fl0 = mean_flat(0.0, 0.0, 5.0);
    let b_fl40 = mean_flat(0.0, 40.0, 5.0);
    let b_fl50 = mean_flat(0.0, 50.0, 5.0);
    let g64_fl0 = mean_flat(64.0 / 255.0, 0.0, 5.0);
    let g64_fl40 = mean_flat(64.0 / 255.0, 40.0, 5.0);

    assert!((b_fl0 - b_fl50).abs() < 6.0 && b_fl0 < 70.0, "black stayed inconsistent across FL: ({b_fl0}, {b_fl40}, {b_fl50})");
    assert!(g64_fl0 > b_fl0 + 20.0, "gray 64 at FL=0 must be clearly lighter than black ({g64_fl0} vs {b_fl0})");
    assert!((g64_fl40 - b_fl40).abs() < 8.0, "gray 64 at default FL=40 must match black ({g64_fl40} vs {b_fl40})");

    // White stays equally light across BG Level 0 and 50; gray 128 becomes as light as white at BL=50.
    let w_bl0 = mean_flat(1.0, 40.0, 0.0);
    let w_bl5 = mean_flat(1.0, 40.0, 5.0);
    let w_bl50 = mean_flat(1.0, 40.0, 50.0);
    let g128_bl5 = mean_flat(128.0 / 255.0, 40.0, 5.0);
    let g128_bl50 = mean_flat(128.0 / 255.0, 40.0, 50.0);

    assert!((w_bl0 - w_bl50).abs() < 6.0 && w_bl50 > 150.0, "white stayed inconsistent across BL: ({w_bl0}, {w_bl5}, {w_bl50})");
    assert!((g128_bl50 - w_bl50).abs() < 8.0, "gray 128 at BL=50 must match white ({g128_bl50} vs {w_bl50})");
    assert!(g128_bl5 < w_bl5 - 50.0, "gray 128 at default BL=5 must be clearly darker than white ({g128_bl5} vs {w_bl5})");
}

#[test]
fn reticulation_edge_lines_colors_tiling_and_grayscale() {
    let w = 128;
    let h = 64;
    let bounds = Rect::new(0, 0, w, h);
    let step = rgb_surface(w, h, |x, _| {
        let v = if x < w / 2 { 0.0 } else { 1.0 };
        [v, v, v, 1.0]
    });

    // At Density 0, light side near edge is noticeably brighter than interior white (~185 -> >220).
    let d0 = render_with(&step, bounds, (0.0, 40.0, 5.0), ([0.0; 3], [1.0; 3]), 256);
    let row = 32 * w as usize;
    let edge_light = d0[(row + w as usize / 2) * 4] * 255.0;
    let interior_light = d0[(row + w as usize - 16) * 4] * 255.0;
    assert!(edge_light > interior_light + 30.0, "expected brighter edge line on light side at Density 0: edge={edge_light}, interior={interior_light}");

    // Tile independence across tile boundaries.
    let tiled = render_with(&step, bounds, (12.0, 40.0, 5.0), ([0.0; 3], [1.0; 3]), 16);
    let untiled = render_with(&step, bounds, (12.0, 40.0, 5.0), ([0.0; 3], [1.0; 3]), 256);
    assert!(tiled.iter().chain(&untiled).all(|v| v.is_finite()), "Reticulation produced non-finite output");
    let worst = tiled.iter().zip(&untiled).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
    assert!(worst < 1e-4, "Reticulation must be tile-independent, worst diff={worst}");

    // Color bounds, FG/BG swap inversion, and equal colors -> flat.
    let fg = [0.2, 0.3, 0.4];
    let bg = [0.9, 0.8, 0.6];
    let normal = render_with(&step, bounds, (12.0, 40.0, 5.0), (fg, bg), 256);
    let swapped = render_with(&step, bounds, (12.0, 40.0, 5.0), (bg, fg), 256);
    for (p, q) in normal.as_chunks::<4>().0.iter().zip(swapped.as_chunks::<4>().0) {
        for c in 0..3 {
            assert!(p[c] >= fg[c] - 1e-5 && p[c] <= bg[c] + 1e-5, "channel {c} outside [fg, bg]: {}", p[c]);
            assert!((p[c] + q[c] - (fg[c] + bg[c])).abs() < 1e-4, "swap failed to invert channel {c}");
        }
    }
    let flat_mid = render_with(&step, bounds, (12.0, 40.0, 5.0), ([0.5; 3], [0.5; 3]), 256);
    assert!(flat_mid.as_chunks::<4>().0.iter().all(|p| (p[0] - 0.5).abs() < 1e-5), "equal FG/BG must produce flat result");

    // Grayscale support.
    let mut gray = Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::F32, true));
    for y in 0..h {
        for x in 0..w {
            let v = if x < w / 2 { 0.0 } else { 1.0 };
            gray.write_pixel(x, y, &[v, 1.0]);
        }
    }
    let out_g = render_with(&gray, bounds, (12.0, 40.0, 5.0), ([0.0; 3], [1.0; 3]), 256);
    let dark_m = mean_std(&(0..(w as usize / 2 - 8)).map(|x| out_g[(32 * w as usize + x) * 2] * 255.0).collect::<Vec<_>>()).0;
    let light_m = mean_std(&((w as usize / 2 + 8)..w as usize).map(|x| out_g[(32 * w as usize + x) * 2] * 255.0).collect::<Vec<_>>()).0;
    assert!(light_m > dark_m + 100.0, "grayscale failed: dark={dark_m}, light={light_m}");

    // Non-finite F32 sample must not poison neighboring pixels via the blur.
    let mut bad = rgb_surface(64, 64, |_, _| [0.5, 0.5, 0.5, 1.0]);
    bad.write_pixel(10, 10, &[f32::NAN, f32::INFINITY, 0.5, 1.0]);
    let b64 = Rect::new(0, 0, 64, 64);
    let out_bad_16 = render_with(&bad, b64, (12.0, 40.0, 5.0), ([0.0; 3], [1.0; 3]), 16);
    let out_bad_256 = render_with(&bad, b64, (12.0, 40.0, 5.0), ([0.0; 3], [1.0; 3]), 256);
    for (idx, (p16, p256)) in out_bad_16.as_chunks::<4>().0.iter().zip(out_bad_256.as_chunks::<4>().0).enumerate() {
        if idx != 10 * 64 + 10 {
            assert!(p16.iter().all(|v| v.is_finite()) && p256.iter().all(|v| v.is_finite()), "NaN leaked to pixel {idx}");
            assert!((p16[0] - p256[0]).abs() < 1e-4, "tile mismatch near NaN at {idx}");
        }
    }

    // The colour stored under transparency must not draw a rim around the shape, and tiles must agree on it.
    let (shape_x, shape_y) = (20..44, 20..44);
    let on_clear = |hidden: f32| {
        rgb_surface(64, 64, |x, y| if shape_x.contains(&x) && shape_y.contains(&y) { [0.5, 0.5, 0.5, 1.0] } else { [hidden, hidden, hidden, 0.0] })
    };
    let (black, gray) = (on_clear(0.0), on_clear(0.5));
    let visible = |x: usize, y: usize| shape_x.contains(&(x as i32)) && shape_y.contains(&(y as i32));
    let hide_16 = render_with(&black, b64, (0.0, 40.0, 5.0), ([0.0; 3], [1.0; 3]), 16);
    let hide_256 = render_with(&black, b64, (0.0, 40.0, 5.0), ([0.0; 3], [1.0; 3]), 256);
    let other_256 = render_with(&gray, b64, (0.0, 40.0, 5.0), ([0.0; 3], [1.0; 3]), 256);
    for (idx, ((p16, p256), q)) in hide_16.as_chunks::<4>().0.iter().zip(hide_256.as_chunks::<4>().0).zip(other_256.as_chunks::<4>().0).enumerate() {
        if visible(idx % 64, idx / 64) {
            assert!((p256[0] - q[0]).abs() < 1e-4, "hidden colour changed the result at {idx}");
            assert!((p16[0] - p256[0]).abs() < 1e-4, "tile mismatch beside transparency at {idx}");
        }
    }

    // An extreme finite sample must not leave a blur residue that depends on the tile.
    for peak in [1e20f32, -1e20] {
        let mut big = rgb_surface(64, 64, |_, _| [0.5, 0.5, 0.5, 1.0]);
        big.write_pixel(10, 10, &[peak, peak, peak, 1.0]);
        let big_16 = render_with(&big, b64, (0.0, 40.0, 5.0), ([0.0; 3], [1.0; 3]), 16);
        let big_256 = render_with(&big, b64, (0.0, 40.0, 5.0), ([0.0; 3], [1.0; 3]), 256);
        for (idx, (p16, p256)) in big_16.as_chunks::<4>().0.iter().zip(big_256.as_chunks::<4>().0).enumerate() {
            assert!(p16.iter().all(|v| v.is_finite()) && p256.iter().all(|v| v.is_finite()), "non-finite output at {idx}");
            assert!((p16[0] - p256[0]).abs() < 1e-4, "tile mismatch after extreme sample {peak} at {idx}");
        }
    }
}
