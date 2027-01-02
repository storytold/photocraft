//! Torn Edges (`filter.gallery.tornEdges`): split-first areas, Smoothness edge roughness, and Contrast look (#28817).

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{FilterParams, GalleryEffect, GalleryFilter, apply_tiled};

const SIDE: i32 = 256;
const BOUNDS: Rect = Rect::new(0, 0, SIDE, SIDE);

fn render_with(s: &Surface, bounds: Rect, balance: f32, smoothness: f32, contrast: f32, colors: ([f32; 4], [f32; 4]), tile: i32) -> Vec<f32> {
    let mut e = GalleryEffect::new(GalleryFilter::TornEdges);
    e.set("imageBalance", balance);
    e.set("smoothness", smoothness);
    e.set("contrast", contrast);
    e.foreground = colors.0;
    e.background = colors.1;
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
fn torn_edges_splits_flat_areas_and_respects_balance_smoothness_and_contrast() {
    let bw = ([0.0, 0.0, 0.0, 1.0], [1.0, 1.0, 1.0, 1.0]);

    // Four flat bands in a 256x128 surface: black, 100/255, 128/255, white (with varied alpha).
    let flats = rgb_surface(SIDE, 128, |x, y| {
        let v = match x / 64 {
            0 => 0.0,
            1 => 100.0 / 255.0,
            2 => 128.0 / 255.0,
            _ => 1.0,
        };
        let a = if (x + y) % 5 == 0 { 0.4 } else { 0.9 };
        [v, v, v, a]
    });
    let fbounds = Rect::new(0, 0, SIDE, 128);

    // Transparency unchanged.
    let def_flats = render_with(&flats, fbounds, 25.0, 11.0, 17.0, bw, 256);
    for (idx, p) in def_flats.as_chunks::<4>().0.iter().enumerate() {
        let x = idx as i32 % SIDE;
        let y = idx as i32 / SIDE;
        let expected_a = if (x + y) % 5 == 0 { 0.4 } else { 0.9 };
        assert!((p[3] - expected_a).abs() < 1e-6, "alpha changed at ({x},{y})");
    }

    // Image Balance 0 produces only Background everywhere, including pure black.
    let ib0 = render_with(&flats, fbounds, 0.0, 11.0, 17.0, bw, 256);
    assert!(ib0.as_chunks::<4>().0.iter().all(|p| p[0] > 0.99 && p[1] > 0.99 && p[2] > 0.99), "Image Balance 0 must output only Background");

    // Image Balance 50 keeps pure white solid Background while dark/mid tones (0..=128) turn Foreground.
    let ib50 = render_with(&flats, fbounds, 50.0, 11.0, 17.0, bw, 256);
    let patch_vals =
        |buf: &[f32], x0: usize, x1: usize| -> Vec<f32> { (32..96).flat_map(|y| (x0..x1).map(move |x| buf[(y * SIDE as usize + x) * 4])).collect() };
    assert!(patch_vals(&ib50, 144, 176).iter().all(|&v| v < 0.01), "IB 50 must send gray 128 to solid Foreground");
    assert!(patch_vals(&ib50, 208, 240).iter().all(|&v| v > 0.99), "IB 50 must keep white solid Background");

    // At default Contrast, flat areas away from borders are solid fg/bg at both Smoothness 11 and Smoothness 1.
    let sm1_flats = render_with(&flats, fbounds, 25.0, 1.0, 17.0, bw, 256);
    for (name, buf) in [("default Smoothness", &def_flats), ("Smoothness 1", &sm1_flats)] {
        assert!(patch_vals(buf, 80, 112).iter().all(|&v| v < 0.01), "{name}: flat 100/255 must be solid Foreground");
        assert!(patch_vals(buf, 144, 176).iter().all(|&v| v > 0.99), "{name}: flat 128/255 must be solid Background");
    }

    // Contrast 25 speckles dark flat areas (near binary fg/bg mix) while light areas stay solid Background.
    let con25 = render_with(&flats, fbounds, 25.0, 11.0, 25.0, bw, 256);
    let blk25 = patch_vals(&con25, 16, 48);
    let blk25_mean = blk25.iter().sum::<f32>() / blk25.len() as f32;
    let blk25_binary = blk25.iter().filter(|&&v| !(0.02..=0.98).contains(&v)).count() as f32 / blk25.len() as f32;
    assert!((0.25..=0.75).contains(&blk25_mean) && blk25_binary > 0.85, "Contrast 25 dark patch must speckle: mean={blk25_mean}, binary={blk25_binary}");
    assert!(patch_vals(&con25, 208, 240).iter().all(|&v| v > 0.99), "Contrast 25 light patch must stay solid Background");

    // Contrast 1 gives soft dark-gray grain in dark areas (mostly gray, not solid black or white) while light stays solid.
    let con1 = render_with(&flats, fbounds, 25.0, 11.0, 1.0, bw, 256);
    let blk1 = patch_vals(&con1, 16, 48);
    let blk1_mean = blk1.iter().sum::<f32>() / blk1.len() as f32;
    let blk1_gray = blk1.iter().filter(|&&v| v > 0.01 && v < 0.9).count() as f32 / blk1.len() as f32;
    assert!((0.02..=0.25).contains(&blk1_mean) && blk1_gray > 0.7, "Contrast 1 dark area must show soft dark gray grain: mean={blk1_mean}, gray={blk1_gray}");
    assert!(patch_vals(&con1, 208, 240).iter().all(|&v| v > 0.99), "Contrast 1 light area must stay solid Background");
}

#[test]
fn torn_edges_outline_roughness_transition_colors_grayscale_and_tiling() {
    let bw = ([0.0, 0.0, 0.0, 1.0], [1.0, 1.0, 1.0, 1.0]);
    let step = rgb_surface(SIDE, SIDE, |x, _| {
        let v = if x < SIDE / 2 { 0.0 } else { 1.0 };
        [v, v, v, 1.0]
    });

    let def = render_with(&step, BOUNDS, 25.0, 11.0, 17.0, bw, 256);
    let sm1 = render_with(&step, BOUNDS, 25.0, 1.0, 17.0, bw, 256);
    let sm15 = render_with(&step, BOUNDS, 25.0, 15.0, 17.0, bw, 256);
    let con1 = render_with(&step, BOUNDS, 25.0, 11.0, 1.0, bw, 256);

    // Count ragged outline columns where row averages are strictly between pure fg and pure bg.
    let col_means =
        |buf: &[f32]| -> Vec<f32> { (0..SIDE as usize).map(|x| (32..224).map(|y| buf[(y * SIDE as usize + x) * 4]).sum::<f32>() / 192.0).collect() };
    let ragged_width = |buf: &[f32]| col_means(buf).into_iter().filter(|&m| m > 0.02 && m < 0.98).count();
    let w_sm1 = ragged_width(&sm1);
    let w_sm11 = ragged_width(&def);
    let w_sm15 = ragged_width(&sm15);
    assert!(w_sm1 > w_sm11 + 2, "Smoothness 1 outline ({w_sm1}px) must be wider/more ragged than default ({w_sm11}px)");
    assert!(w_sm15 <= 2 && w_sm11 >= 2, "Smoothness 15 ({w_sm15}px) must be almost straight while default ({w_sm11}px) is torn");

    // Contrast 1 produces a wider soft gray pixel transition along the boundary than default Contrast.
    let gray_pixels = |buf: &[f32]| (32..224).flat_map(|y| (112..144).map(move |x| buf[(y * SIDE as usize + x) * 4])).filter(|&v| v > 0.05 && v < 0.95).count();
    assert!(gray_pixels(&con1) > gray_pixels(&def) * 2 + 200, "Contrast 1 must give a wider soft gray boundary transition than default");

    // Swapping Foreground and Background swaps the rendered areas.
    let swapped = render_with(&step, BOUNDS, 25.0, 11.0, 17.0, (bw.1, bw.0), 256);
    for (a, b) in def.as_chunks::<4>().0.iter().zip(swapped.as_chunks::<4>().0.iter()) {
        assert!(((a[0] + b[0]) - 1.0).abs() < 1e-4, "swapping fg/bg must invert rendered ink");
    }

    // Tile independence at Smoothness 1 (maximum blur reach).
    let tiled_sm1 = render_with(&step, BOUNDS, 25.0, 1.0, 17.0, bw, 16);
    let worst = tiled_sm1.iter().zip(&sm1).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
    assert!(worst < 1e-3, "Torn Edges must be tile-independent at Smoothness 1, worst diff={worst}");

    // Grayscale document works and keeps solid dark/light regions away from the split.
    let mut gray = Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::F32, true));
    for y in 0..32 {
        for x in 0..SIDE {
            gray.write_pixel(x, y, &[x as f32 / 255.0, 1.0]);
        }
    }
    let out_g = render_with(&gray, Rect::new(0, 0, SIDE, 32), 25.0, 11.0, 17.0, bw, 256);
    assert!(out_g[(16 * SIDE as usize + 32) * 2] < 0.01 && out_g[(16 * SIDE as usize + 224) * 2] > 0.99);
}
