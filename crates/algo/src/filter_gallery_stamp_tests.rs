//! Stamp (`filter.gallery.stamp`): edge outlines, midtone threshold, checker shrinkage (#28816).

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{FilterParams, GalleryEffect, GalleryFilter, apply_tiled};

const SIDE: i32 = 256;
const BOUNDS: Rect = Rect::new(0, 0, SIDE, SIDE);

fn render_with(s: &Surface, bounds: Rect, bal: f32, sm: f32, fg: [f32; 3], bg: [f32; 3], tile: i32) -> Vec<f32> {
    let mut e = GalleryEffect::new(GalleryFilter::Stamp);
    e.set("lightDarkBalance", bal);
    e.set("smoothness", sm);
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

#[test]
fn stamp_ramp_switches_well_below_middle_gray_and_drops_with_smoothness() {
    let s = rgb_surface(SIDE, 32, |x, y| {
        let v = x as f32 / 255.0;
        let a = if (x + y) % 5 == 0 { 0.35 } else { 0.85 };
        [v, v, v, a]
    });
    let bounds = Rect::new(0, 0, SIDE, 32);
    let def = render_with(&s, bounds, 25.0, 5.0, [0.0; 3], [1.0; 3], 256);
    let sm1 = render_with(&s, bounds, 25.0, 1.0, [0.0; 3], [1.0; 3], 256);
    let sm50 = render_with(&s, bounds, 25.0, 50.0, [0.0; 3], [1.0; 3], 256);

    let switch_col = |buf: &[f32]| -> usize {
        let row = 16 * SIDE as usize;
        (0..SIDE as usize).find(|&x| buf[(row + x) * 4] > 0.5).unwrap_or(SIDE as usize)
    };
    let sw_def = switch_col(&def);
    let sw_sm1 = switch_col(&sm1);
    let sw_sm50 = switch_col(&sm50);

    assert!((72..=86).contains(&sw_def), "default ramp switch expected ~79, got {sw_def}");
    assert!((72..=88).contains(&sw_sm1), "smoothness 1 ramp switch expected ~80, got {sw_sm1}");
    assert!(sw_sm50 < sw_def && (62..=75).contains(&sw_sm50), "smoothness 50 ramp switch expected ~70 (< {sw_def}), got {sw_sm50}");

    for (x, p) in def.as_chunks::<4>().0.iter().enumerate() {
        let rx = (x as i32) % SIDE;
        let ry = (x as i32) / SIDE;
        let expected_a = if (rx + ry) % 5 == 0 { 0.35 } else { 0.85 };
        assert!((p[3] - expected_a).abs() < 1e-6, "transparency changed at ({rx},{ry})");
        assert!(p[..3] == [0.0; 3] || p[..3] == [1.0; 3], "unexpected intermediate pixel {p:?}");
    }
}

#[test]
fn stamp_outlines_midtones_against_lighter_neighbors_and_keeps_flats_clean() {
    let w = 128;
    let h = 64;
    let bounds = Rect::new(0, 0, w, h);

    // Flat gray 100 -> Background; flat black -> Foreground.
    let flat_100 = rgb_surface(w, h, |_, _| [100.0 / 255.0, 100.0 / 255.0, 100.0 / 255.0, 1.0]);
    let out_100 = render_with(&flat_100, bounds, 25.0, 5.0, [0.0; 3], [1.0; 3], 256);
    assert!(out_100.as_chunks::<4>().0.iter().all(|p| p[..3] == [1.0; 3]), "flat gray 100 must be Background");

    let flat_0 = rgb_surface(w, h, |_, _| [0.0, 0.0, 0.0, 1.0]);
    let out_0 = render_with(&flat_0, bounds, 25.0, 5.0, [0.0; 3], [1.0; 3], 256);
    assert!(out_0.as_chunks::<4>().0.iter().all(|p| p[..3] == [0.0; 3]), "flat black must be Foreground");

    // Step edges: 100|200, 100|255, 128|255 get ~7-10 px FG outline on darker side; lighter side stays BG.
    for (left_v, right_v, label) in [(100.0, 200.0, "100|200"), (100.0, 255.0, "100|255"), (128.0, 255.0, "128|255")] {
        let step = rgb_surface(w, h, |x, _| {
            let v = if x < w / 2 { left_v } else { right_v } / 255.0;
            [v, v, v, 1.0]
        });
        let out = render_with(&step, bounds, 25.0, 5.0, [0.0; 3], [1.0; 3], 256);
        let row = 32 * w as usize;
        let dark_fg = (0..(w as usize / 2)).filter(|&x| out[(row + x) * 4] < 0.5).count();
        let light_fg = ((w as usize / 2)..w as usize).filter(|&x| out[(row + x) * 4] < 0.5).count();
        assert!((6..=12).contains(&dark_fg), "{label}: expected ~7-10 px FG outline on dark side, got {dark_fg}");
        assert!(light_fg <= 1, "{label}: lighter side should stay Background right up to the edge, got {light_fg} FG px");

        // Smoothness 50 washes outlines out.
        let out_sm50 = render_with(&step, bounds, 25.0, 50.0, [0.0; 3], [1.0; 3], 256);
        let dark_fg_50 = (0..(w as usize / 2)).filter(|&x| out_sm50[(row + x) * 4] < 0.5).count();
        assert_eq!(dark_fg_50, 0, "{label}: smoothness 50 should wash out outline, got {dark_fg_50}");
    }

    // Black | white edge stays within 1-2 px of the border.
    let bw = rgb_surface(w, h, |x, _| {
        let v = if x < w / 2 { 0.0 } else { 1.0 };
        [v, v, v, 1.0]
    });
    let out_bw = render_with(&bw, bounds, 25.0, 5.0, [0.0; 3], [1.0; 3], 256);
    let row = 32 * w as usize;
    let total_fg = (0..w as usize).filter(|&x| out_bw[(row + x) * 4] < 0.5).count() as i32;
    assert!((total_fg - w / 2).abs() <= 2, "black|white border shifted by {}", total_fg - w / 2);

    // Tile independence check on step image.
    let step = rgb_surface(w, h, |x, _| {
        let v = if x < w / 2 { 100.0 / 255.0 } else { 200.0 / 255.0 };
        [v, v, v, 1.0]
    });
    let tiled = render_with(&step, bounds, 25.0, 5.0, [0.0; 3], [1.0; 3], 16);
    let untiled = render_with(&step, bounds, 25.0, 5.0, [0.0; 3], [1.0; 3], 256);
    let worst = tiled.iter().zip(&untiled).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
    assert!(worst < 1e-4, "Stamp must be tile-independent, worst diff={worst}");
}

#[test]
fn stamp_flat_black_is_foreground_from_balance_one_and_background_at_zero() {
    let (w, h) = (128, 64);
    let bounds = Rect::new(0, 0, w, h);
    let flat_0 = rgb_surface(w, h, |_, _| [0.0, 0.0, 0.0, 1.0]);
    // A large black shape on white must stay solid, not hollow, at the lowest settings.
    let square = rgb_surface(w, h, |x, y| {
        let v = if (24..104).contains(&x) && (8..56).contains(&y) { 0.0 } else { 1.0 };
        [v, v, v, 1.0]
    });
    for balance in [1.0, 2.0, 3.0] {
        let out = render_with(&flat_0, bounds, balance, 5.0, [0.0; 3], [1.0; 3], 256);
        assert!(out.as_chunks::<4>().0.iter().all(|p| p[..3] == [0.0; 3]), "flat black must be Foreground at balance {balance}");
        let out = render_with(&square, bounds, balance, 5.0, [0.0; 3], [1.0; 3], 256);
        let centre = (32 * w as usize + w as usize / 2) * 4;
        assert_eq!(out[centre], 0.0, "black shape interior must be Foreground at balance {balance}");
    }
    let out = render_with(&flat_0, bounds, 0.0, 5.0, [0.0; 3], [1.0; 3], 256);
    assert!(out.as_chunks::<4>().0.iter().all(|p| p[..3] == [1.0; 3]), "balance 0 must be all Background");
}

#[test]
fn stamp_keeps_the_opaque_side_of_a_transparency_edge_background() {
    let (w, h) = (128, 64);
    let bounds = Rect::new(0, 0, w, h);
    let cutout = rgb_surface(w, h, |x, _| if x < w / 2 { [0.0; 4] } else { [1.0; 4] });

    // A lower Balance at maximum Smoothness also exercises the colour fill in tiles far from the edge.
    for (balance, smoothness) in [(25.0, 1.0), (25.0, 5.0), (25.0, 50.0), (5.0, 50.0)] {
        let tiled = render_with(&cutout, bounds, balance, smoothness, [0.0; 3], [1.0; 3], 16);
        let untiled = render_with(&cutout, bounds, balance, smoothness, [0.0; 3], [1.0; 3], 256);
        for (i, (pixel, untiled)) in tiled.as_chunks::<4>().0.iter().zip(untiled.as_chunks::<4>().0).enumerate() {
            let x = i % w as usize;
            assert_eq!(pixel, untiled, "tile changed pixel at x={x}, balance={balance}, smoothness={smoothness}");
            if x < w as usize / 2 {
                assert_eq!(pixel[3], 0.0, "Stamp changed transparent alpha at x={x}, smoothness={smoothness}");
            } else {
                assert_eq!(*pixel, [1.0; 4], "opaque side must stay Background at x={x}, smoothness={smoothness}");
            }
        }
    }
}

#[test]
fn stamp_checker_shrinks_and_balance_extremes_and_grayscale_work() {
    let checker = rgb_surface(SIDE, SIDE, |x, y| {
        let v = if ((x / 8) + (y / 8)) % 2 == 0 { 0.0 } else { 1.0 };
        [v, v, v, 1.0]
    });
    let mean_255 = |buf: &[f32]| -> f32 {
        let mut sum = 0.0;
        let mut count = 0usize;
        for y in 24..(SIDE - 24) {
            for x in 24..(SIDE - 24) {
                sum += buf[(y as usize * SIDE as usize + x as usize) * 4];
                count += 1;
            }
        }
        (sum / count as f32) * 255.0
    };

    let c_sm1 = mean_255(&render_with(&checker, BOUNDS, 25.0, 1.0, [0.0; 3], [1.0; 3], 256));
    let c_def = mean_255(&render_with(&checker, BOUNDS, 25.0, 5.0, [0.0; 3], [1.0; 3], 256));
    let c_sm50 = mean_255(&render_with(&checker, BOUNDS, 25.0, 50.0, [0.0; 3], [1.0; 3], 256));
    let c_b0 = mean_255(&render_with(&checker, BOUNDS, 0.0, 5.0, [0.0; 3], [1.0; 3], 256));
    let c_b50 = mean_255(&render_with(&checker, BOUNDS, 50.0, 5.0, [0.0; 3], [1.0; 3], 256));

    assert!(c_def > 5.0 && c_def < 60.0, "default 8x8 checker should have small BG dots (~27), got mean {c_def}");
    assert!(c_sm1 >= c_def && c_def > c_sm50, "checker mean should decrease with smoothness: {c_sm1} -> {c_def} -> {c_sm50}");
    assert!((c_b0 - 255.0).abs() < 1e-4, "balance 0 must be all Background, got {c_b0}");
    assert!(c_b50 < 1e-4, "balance 50 checker must be all Foreground, got {c_b50}");

    // Balance 50 turns midtones into Foreground while keeping inner white Background.
    let w = 128;
    let h = 64;
    let bounds = Rect::new(0, 0, w, h);
    let mid_white = rgb_surface(w, h, |x, _| {
        let v = if x < w / 2 { 128.0 / 255.0 } else { 1.0 };
        [v, v, v, 1.0]
    });
    let out_b50 = render_with(&mid_white, bounds, 50.0, 5.0, [0.0; 3], [1.0; 3], 256);
    assert_eq!(out_b50[(32 * w as usize + 16) * 4], 0.0, "balance 50 must make gray 128 Foreground");
    assert_eq!(out_b50[(32 * w as usize + (w as usize - 8)) * 4], 1.0, "balance 50 must keep inner white Background");

    // Swapping FG and BG inverts the result.
    let step = rgb_surface(w, h, |x, _| {
        let v = if x < w / 2 { 100.0 / 255.0 } else { 200.0 / 255.0 };
        [v, v, v, 1.0]
    });
    let normal = render_with(&step, bounds, 25.0, 5.0, [0.0; 3], [1.0; 3], 256);
    let swapped = render_with(&step, bounds, 25.0, 5.0, [1.0; 3], [0.0; 3], 256);
    for (p, q) in normal.as_chunks::<4>().0.iter().zip(swapped.as_chunks::<4>().0) {
        assert!((p[0] + q[0] - 1.0).abs() < 1e-6, "swapping FG/BG should invert pixel");
    }

    // Grayscale documents work without error and produce strict FG/BG.
    let mut gray = Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::F32, true));
    for y in 0..h {
        for x in 0..w {
            let v = if x < w / 2 { 100.0 / 255.0 } else { 200.0 / 255.0 };
            gray.write_pixel(x, y, &[v, 1.0]);
        }
    }
    let out_g = render_with(&gray, bounds, 25.0, 5.0, [0.0; 3], [1.0; 3], 256);
    let g_dark = (0..(w as usize / 2)).filter(|&x| out_g[(32 * w as usize + x) * 2] < 0.5).count();
    assert!((6..=12).contains(&g_dark), "grayscale outline expected ~7-10 px, got {g_dark}");
}
