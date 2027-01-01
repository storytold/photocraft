//! Mosaic Tiles (`filter.gallery.mosaicTiles`): irregular tiles, colored grout, top-lit relief, and picture edge emboss (#28850).

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{FilterParams, GalleryEffect, GalleryFilter, apply_tiled};

const SIDE: i32 = 256;
const BOUNDS: Rect = Rect::new(0, 0, SIDE, SIDE);

fn render_with(s: &Surface, bounds: Rect, tile_size: f32, grout_width: f32, lighten_grout: f32, tile: i32) -> Vec<f32> {
    let mut e = GalleryEffect::new(GalleryFilter::MosaicTiles);
    e.set("tileSize", tile_size);
    e.set("groutWidth", grout_width);
    e.set("lightenGrout", lighten_grout);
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
fn mosaic_tiles_keeps_grout_hue_darkens_black_and_varies_tile_widths() {
    // Red patch (200, 50, 50), black patch, and white patch.
    let red_col = [200.0 / 255.0, 50.0 / 255.0, 50.0 / 255.0, 1.0];
    let red = rgb_surface(128, 128, |x, y| [red_col[0], red_col[1], red_col[2], if (x + y) % 5 == 0 { 0.45 } else { 0.9 }]);
    let rbounds = Rect::new(0, 0, 128, 128);

    // Transparency unchanged & hue preserved at default, Tile Size 2, and Grout Width 15.
    for (name, ts, gw) in [("defaults", 12.0, 3.0), ("tileSize 2", 2.0, 3.0), ("groutWidth 15", 12.0, 15.0)] {
        let out = render_with(&red, rbounds, ts, gw, 9.0, 256);
        let mut r_sum = 0.0f32;
        let mut g_sum = 0.0f32;
        let mut min_r = f32::MAX;
        for (idx, p) in out.as_chunks::<4>().0.iter().enumerate() {
            let x = idx as i32 % 128;
            let y = idx as i32 / 128;
            let expected_a = if (x + y) % 5 == 0 { 0.45 } else { 0.9 };
            assert!((p[3] - expected_a).abs() < 1e-6, "{name}: alpha changed at ({x},{y})");
            assert!(p[0] > p[1] * 2.2 && p[0] > p[2] * 2.2, "{name}: grout/pixels lost red hue at ({x},{y}): {p:?}");
            r_sum += p[0];
            g_sum += p[1];
            min_r = min_r.min(p[0]);
        }
        let n = (128 * 128) as f32;
        let (rm, gm) = (r_sum / n, g_sum / n);
        assert!(rm > gm * 3.0 && rm < red_col[0], "{name}: red mean unexpected: r={rm}, g={gm}");
        assert!(min_r < red_col[0] - 0.08, "{name}: grout must be darker than the patch: min_r={min_r}");
    }

    // Solid black stays black (not lightened into gray grout).
    let black = rgb_surface(64, 64, |_, _| [0.0, 0.0, 0.0, 1.0]);
    let black_out = render_with(&black, Rect::new(0, 0, 64, 64), 12.0, 3.0, 9.0, 256);
    assert!(black_out.as_chunks::<4>().0.iter().all(|p| p[0] < 1e-4 && p[1] < 1e-4 && p[2] < 1e-4), "black must stay black");

    // Lighten Grout 0 gives nearly black grout; Lighten Grout 10 leaves white unchanged.
    let white = rgb_surface(64, 64, |_, _| [1.0, 1.0, 1.0, 1.0]);
    let wbounds = Rect::new(0, 0, 64, 64);
    let lg0 = render_with(&white, wbounds, 12.0, 3.0, 0.0, 256);
    let dark_grout_px = lg0.as_chunks::<4>().0.iter().filter(|p| p[0] < 0.08).count();
    assert!(dark_grout_px > 200, "Lighten Grout 0 must draw nearly black grout: {dark_grout_px}");
    let lg10 = render_with(&white, wbounds, 12.0, 3.0, 10.0, 256);
    assert!(lg10.as_chunks::<4>().0.iter().all(|p| p[0] > 0.999 && p[1] > 0.999 && p[2] > 0.999), "Lighten Grout 10 must leave white unchanged");

    // Irregular tile shapes: distances between grout crossings along mid-rows are not equal.
    let gray128 = rgb_surface(SIDE, SIDE, |_, _| [128.0 / 255.0, 128.0 / 255.0, 128.0 / 255.0, 1.0]);
    let g_out = render_with(&gray128, BOUNDS, 12.0, 3.0, 9.0, 256);
    let row = 128usize;
    let mut grout_starts = Vec::new();
    let mut in_grout = false;
    for x in 0..SIDE as usize {
        let v = g_out[(row * SIDE as usize + x) * 4];
        if v < 0.42 && !in_grout {
            grout_starts.push(x);
            in_grout = true;
        } else if v >= 0.42 {
            in_grout = false;
        }
    }
    let spacings: Vec<usize> = grout_starts.windows(2).map(|w| w[1] - w[0]).collect();
    assert!(spacings.len() >= 6, "expected multiple tiles across 256px: {spacings:?}");
    let min_sp = *spacings.iter().min().unwrap_or(&0);
    let max_sp = *spacings.iter().max().unwrap_or(&0);
    assert!(max_sp > min_sp + 3, "tile spacings should vary clearly, got {spacings:?}");
}

#[test]
fn mosaic_tiles_relief_keeps_saturated_orange_proportions() {
    // Flat orange: bright rims and darker grout scale all channels together, so no channel clips alone.
    let orange = rgb_surface(SIDE, SIDE, |_, _| [1.0, 0.8, 0.0, 1.0]);
    let out = render_with(&orange, BOUNDS, 12.0, 3.0, 6.0, 256);
    let (mut min_r, mut max_r) = (f32::MAX, f32::MIN);
    for (idx, p) in out.as_chunks::<4>().0.iter().enumerate() {
        let (x, y) = (idx % SIDE as usize, idx / SIDE as usize);
        assert!((p[1] - p[0] * 0.8).abs() < 1e-3, "orange hue shifted at ({x},{y}): {p:?}");
        assert!(p[2].abs() < 1e-4, "blue appeared at ({x},{y}): {p:?}");
        min_r = min_r.min(p[0]);
        max_r = max_r.max(p[0]);
    }
    assert!(min_r < 0.8, "grout must be darker than the patch: min_r={min_r}");
    assert!(max_r <= 1.0 + 1e-6, "rims must not pass white: max_r={max_r}");
}

#[test]
fn mosaic_tiles_relief_edge_emboss_grayscale_and_tiling() {
    // On flat gray 128, relief goes clearly darker and clearly brighter than 128, with bright rim below dark groove.
    let gray128 = rgb_surface(SIDE, SIDE, |_, _| [128.0 / 255.0, 128.0 / 255.0, 128.0 / 255.0, 1.0]);
    let g_out = render_with(&gray128, BOUNDS, 12.0, 3.0, 9.0, 256);
    let (mut has_dark, mut has_bright, mut below_bright_pairs) = (false, false, 0usize);
    for y in 2..(SIDE - 4) as usize {
        for x in 2..(SIDE - 2) as usize {
            let v = g_out[(y * SIDE as usize + x) * 4];
            if v < 0.35 {
                has_dark = true;
                if (1..=4).any(|dy| g_out[((y + dy) * SIDE as usize + x) * 4] > 0.65) {
                    below_bright_pairs += 1;
                }
            }
            if v > 0.65 {
                has_bright = true;
            }
        }
    }
    assert!(
        has_dark && has_bright && below_bright_pairs > 50,
        "expected top-lit relief with bright rim below dark groove (dark={has_dark}, bright={has_bright}, pairs={below_bright_pairs})"
    );

    // Horizontal edges embossed (white above gray -> black line; gray above white -> white line); vertical edge unembossed.
    let split = rgb_surface(SIDE, SIDE, |x, y| {
        let v = if y < 80 {
            1.0
        } else if y < 160 || x < 128 {
            0.5
        } else {
            1.0
        };
        [v, v, v, 1.0]
    });
    let s_out = render_with(&split, BOUNDS, 24.0, 1.0, 10.0, 256);
    let row_mean = |y: usize, x0: usize, x1: usize| (x0..x1).map(|x| s_out[(y * SIDE as usize + x) * 4]).sum::<f32>() / (x1 - x0) as f32;
    assert!(row_mean(79, 16, 240) < 0.15 && row_mean(80, 16, 240) < 0.15, "white-above-gray horizontal edge must emboss dark 2px wide");
    assert!(row_mean(159, 144, 240) > 0.85 && row_mean(160, 144, 240) > 0.85, "gray-above-white horizontal edge must emboss bright 2px wide");
    // Vertical border x=127/128 in y=180..240 should match flat-color references on both gray and white sides.
    let flat_gray = rgb_surface(SIDE, SIDE, |_, _| [0.5, 0.5, 0.5, 1.0]);
    let flat_white = rgb_surface(SIDE, SIDE, |_, _| [1.0, 1.0, 1.0, 1.0]);
    let ref_gray = render_with(&flat_gray, BOUNDS, 24.0, 1.0, 10.0, 256);
    let ref_white = render_with(&flat_white, BOUNDS, 24.0, 1.0, 10.0, 256);
    for y in 180..240usize {
        for x in 126..128usize {
            let i = (y * SIDE as usize + x) * 4;
            assert!((s_out[i] - ref_gray[i]).abs() < 1e-4, "vertical edge changed gray side at x={x}, y={y}: {} vs {}", s_out[i], ref_gray[i]);
        }
        for x in 128..130usize {
            let i = (y * SIDE as usize + x) * 4;
            assert!((s_out[i] - ref_white[i]).abs() < 1e-4, "vertical edge changed white side at x={x}, y={y}: {} vs {}", s_out[i], ref_white[i]);
        }
    }

    // Hidden RGB under zero alpha must not emboss visible pixels.
    let b64 = Rect::new(0, 0, 64, 64);
    let hid_black = rgb_surface(64, 64, |_, y| if y < 32 { [1.0, 1.0, 1.0, 1.0] } else { [0.0, 0.0, 0.0, 0.0] });
    let hid_white = rgb_surface(64, 64, |_, y| if y < 32 { [1.0, 1.0, 1.0, 1.0] } else { [1.0, 1.0, 1.0, 0.0] });
    let out_hb = render_with(&hid_black, b64, 12.0, 3.0, 10.0, 256);
    let out_hw = render_with(&hid_white, b64, 12.0, 3.0, 10.0, 256);
    for (idx, (pb, pw)) in out_hb.as_chunks::<4>().0.iter().zip(out_hw.as_chunks::<4>().0.iter()).enumerate() {
        let y = idx / 64;
        if y < 32 {
            assert_eq!(pb, pw, "hidden RGB leaked into visible pixel {idx}");
            assert!((pb[3] - 1.0).abs() < 1e-6);
        } else {
            assert_eq!(pb[3], 0.0);
            assert_eq!(pw[3], 0.0);
        }
    }

    // Tile independence across tile boundaries (neighbor edge emboss + tiled pattern).
    let tiled = render_with(&split, BOUNDS, 12.0, 3.0, 9.0, 16);
    let full = render_with(&split, BOUNDS, 12.0, 3.0, 9.0, 256);
    let worst = tiled.iter().zip(&full).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
    assert!(worst < 1e-3, "Mosaic Tiles must be tile-independent, worst diff={worst}");

    // Grayscale document works without error and shows grout + relief.
    let mut gray = Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::F32, true));
    gray.fill_rect(Rect::new(0, 0, 64, 64), &[0.5, 1.0]);
    let g_doc = render_with(&gray, Rect::new(0, 0, 64, 64), 12.0, 3.0, 9.0, 256);
    let lo = g_doc.iter().step_by(2).copied().fold(f32::MAX, f32::min);
    let hi = g_doc.iter().step_by(2).copied().fold(f32::MIN, f32::max);
    assert!(lo < 0.35 && hi > 0.65, "grayscale document must show grout & relief: lo={lo}, hi={hi}");
}
