//! Grain Clumped, Contrasty, and Enlarged (`filter.gallery.grain`): colored clumped noise, spatial correlation, contrast/hue preservation, rounded checkerboard corners, and Intensity 0 (#28848).

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{FilterParams, GalleryEffect, GalleryFilter, apply_tiled};

const SIDE: i32 = 128;
const BOUNDS: Rect = Rect::new(0, 0, SIDE, SIDE);

fn grain_effect(grain_type: &str, intensity: f32) -> GalleryEffect {
    let mut e = GalleryEffect::new(GalleryFilter::Grain);
    assert!(e.set_choice("grainType", grain_type));
    e.set("intensity", intensity);
    e
}

fn render(s: &Surface, e: GalleryEffect, bounds: Rect, tile: i32) -> Vec<f32> {
    apply_tiled(s, &FilterParams::FilterGallery { effects: vec![e] }, bounds, bounds, None, tile, Some(bounds)).read_region(bounds)
}

fn rgb_flat(r: f32, g: f32, b: f32) -> Surface {
    let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, true));
    s.fill_rect(BOUNDS, &[r, g, b, 1.0]);
    s
}

fn stats(buf: &[f32], ch: usize, stride: usize) -> (f32, f32, f32, f32) {
    let vals: Vec<f32> = (0..SIDE as usize).flat_map(|y| (0..SIDE as usize).map(move |x| buf[(y * SIDE as usize + x) * stride + ch])).collect();
    let mean = vals.iter().sum::<f32>() / vals.len() as f32;
    let var = vals.iter().map(|v| (v - mean).powi(2)).sum::<f32>() / vals.len() as f32;
    let std = var.sqrt();
    let mut num1 = 0.0f32;
    let mut n1 = 0usize;
    let mut num2 = 0.0f32;
    let mut n2 = 0usize;
    for y in 0..SIDE as usize {
        for x in 0..SIDE as usize {
            let v0 = vals[y * SIDE as usize + x] - mean;
            if x + 1 < SIDE as usize {
                num1 += v0 * (vals[y * SIDE as usize + x + 1] - mean);
                n1 += 1;
            }
            if x + 2 < SIDE as usize {
                num2 += v0 * (vals[y * SIDE as usize + x + 2] - mean);
                n2 += 1;
            }
        }
    }
    let corr1 = if var > 1e-8 { num1 / (n1 as f32 * var) } else { 0.0 };
    let corr2 = if var > 1e-8 { num2 / (n2 as f32 * var) } else { 0.0 };
    (mean, std, corr1, corr2)
}

#[test]
fn grain_clumped_contrasty_and_enlarged_tones_correlation_checker_and_zero_intensity() {
    let mid_gray = rgb_flat(0.5, 0.5, 0.5);
    let red = rgb_flat(200.0 / 255.0, 50.0 / 255.0, 50.0 / 255.0);

    let reg_red = render(&red, grain_effect("regular", 40.0), BOUNDS, 128);
    let (_, std_reg, corr1_reg, _) = stats(&reg_red, 0, 4);

    // Clumped: per-channel noise, neighbors correlated, clearly weaker than Regular, mid-gray slightly darker.
    let clumped_red = render(&red, grain_effect("clumped", 40.0), BOUNDS, 128);
    let clumped_gray = render(&mid_gray, grain_effect("clumped", 40.0), BOUNDS, 128);
    let (mean_cr0, std_cr0, corr1_cr, corr2_cr) = stats(&clumped_red, 0, 4);
    let (mean_cr1, _, _, _) = stats(&clumped_red, 1, 4);
    let (mean_cg, _, _, _) = stats(&clumped_gray, 0, 4);
    let ch_diff = clumped_gray.as_chunks::<4>().0.iter().map(|p| (p[0] - p[1]).abs()).fold(0.0f32, f32::max);
    assert!(ch_diff > 0.02, "Clumped noise must differ between channels, max ch diff={ch_diff}");
    assert!(corr1_cr > 0.65 && corr2_cr > 0.40, "Clumped neighbors must correlate: c1={corr1_cr}, c2={corr2_cr}");
    assert!(std_cr0 < std_reg * 0.55, "Clumped std ({std_cr0}) must be clearly weaker than Regular ({std_reg})");
    assert!(mean_cg < 0.485 && mean_cg > 0.42, "Clumped mid-gray must darken slightly, got {mean_cg}");

    // Contrasty: neighbors correlate, dark quarter black/nearly black, light gray lighter, red keeps channel ratio like Clumped.
    let mut ramp = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, true));
    let mut ramp_buf = vec![0.0f32; (256 * 32) as usize * 4];
    for y in 0..32 {
        for x in 0..256 {
            let v = x as f32 / 255.0;
            let o = (y * 256 + x) as usize * 4;
            ramp_buf[o..o + 4].copy_from_slice(&[v, v, v, if x < 48 { 0.4 } else { 1.0 }]);
        }
    }
    let rb = Rect::new(0, 0, 256, 32);
    ramp.write_region(rb, &ramp_buf);

    let ct_ramp = render(&ramp, grain_effect("contrasty", 40.0), rb, 64);
    let dark_q = (0..64).flat_map(|x| (4..28).map(move |y| (x, y))).map(|(x, y)| ct_ramp[(y * 256 + x) as usize * 4]).sum::<f32>() / (64.0 * 24.0);
    let light_q = (180..220).flat_map(|x| (4..28).map(move |y| (x, y))).map(|(x, y)| ct_ramp[(y * 256 + x) as usize * 4]).sum::<f32>() / (40.0 * 24.0);
    assert!(dark_q < 0.03, "Contrasty dark quarter must drop near black, got {dark_q}");
    assert!(light_q > 0.85, "Contrasty light quarter must lighten, got {light_q}");

    let ct_red = render(&red, grain_effect("contrasty", 40.0), BOUNDS, 128);
    let (mean_ct0, _, corr1_ct, _) = stats(&ct_red, 0, 4);
    let (mean_ct1, _, _, _) = stats(&ct_red, 1, 4);
    assert!(corr1_ct > 0.65, "Contrasty neighbors must correlate, c1={corr1_ct}");
    let clumped_ratio = mean_cr1 / mean_cr0;
    let contrasty_ratio = mean_ct1 / mean_ct0;
    assert!(mean_ct1 > 0.14 && (contrasty_ratio - clumped_ratio).abs() < 0.04, "Contrasty must keep Clumped ratio: {contrasty_ratio} vs {clumped_ratio}");

    // Enlarged: neighbors more alike than Regular, darkest ramp black, checkerboard 8x8 white squares lose their corners, tile independent.
    let enl_red = render(&red, grain_effect("enlarged", 40.0), BOUNDS, 128);
    let (_, _, corr1_enl, _) = stats(&enl_red, 0, 4);
    assert!(corr1_enl > corr1_reg + 0.30, "Enlarged neighbors ({corr1_enl}) must correlate more than Regular ({corr1_reg})");
    let enl_ramp = render(&ramp, grain_effect("enlarged", 40.0), rb, 64);
    let enl_dark = (0..40).flat_map(|x| (4..28).map(move |y| (x, y))).map(|(x, y)| enl_ramp[(y * 256 + x) as usize * 4]).sum::<f32>() / (40.0 * 24.0);
    assert!(enl_dark < 0.02, "Enlarged darkest part of ramp must be black, got {enl_dark}");

    // 8px black & white checker (white square at x in 64..72, y in 56..64 across 64px tile border!).
    let mut chk = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, false));
    let mut chk_buf = vec![0.0f32; (SIDE * SIDE) as usize * 3];
    for y in 0..SIDE {
        for x in 0..SIDE {
            let v = if ((x / 8) + (y / 8)) % 2 == 1 { 1.0 } else { 0.0 };
            let o = (y * SIDE + x) as usize * 3;
            chk_buf[o..o + 3].copy_from_slice(&[v, v, v]);
        }
    }
    chk.write_region(BOUNDS, &chk_buf);
    let enl_chk_256 = render(&chk, grain_effect("enlarged", 40.0), BOUNDS, 128);
    let enl_chk_16 = render(&chk, grain_effect("enlarged", 40.0), BOUNDS, 16);
    let tile_diff = enl_chk_256.iter().zip(&enl_chk_16).map(|(a, b)| (a - b).abs()).fold(0.0f32, f32::max);
    assert!(tile_diff < 1e-5, "Enlarged must be tile-independent, diff={tile_diff}");
    // Corner pixels of white square (8..16, 16..24) turn dark/black while center stays bright.
    let corner_tl = enl_chk_256[(16 * SIDE as usize + 8) * 3];
    let corner_tr = enl_chk_256[(16 * SIDE as usize + 15) * 3];
    let center_sq = enl_chk_256[(19 * SIDE as usize + 12) * 3];
    assert!(
        corner_tl < 0.08 && corner_tr < 0.08 && center_sq > 0.85,
        "Enlarged white checker corners must turn dark: tl={corner_tl}, tr={corner_tr}, center={center_sq}"
    );

    // Intensity 0 leaves image unchanged in Clumped and Enlarged.
    for ty in ["clumped", "enlarged"] {
        let out0 = render(&red, grain_effect(ty, 0.0), BOUNDS, 128);
        let diff = out0.iter().zip(red.read_region(BOUNDS)).map(|(a, b)| (a - b).abs()).fold(0.0f32, f32::max);
        assert!(diff < 1e-5, "{ty} Intensity 0 must leave pixels unchanged, diff={diff}");
    }

    // Alpha preservation & Grayscale document.
    for x in 0..256 {
        let expected_a = if x < 48 { 0.4 } else { 1.0 };
        assert!((ct_ramp[(16 * 256 + x) as usize * 4 + 3] - expected_a).abs() < 1e-5);
    }
    let mut gray = Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::F32, false));
    gray.fill_rect(BOUNDS, &[0.5]);
    let gray_clumped = render(&gray, grain_effect("clumped", 40.0), BOUNDS, 64);
    let mean_g = gray_clumped.iter().sum::<f32>() / gray_clumped.len() as f32;
    assert!(mean_g < 0.485 && mean_g > 0.40, "Grayscale Clumped works, mean={mean_g}");

    // Enlarged Intensity 1 blends the zero-tone shadow crush instead of snapping to black.
    let dark_flat = rgb_flat(0.1, 0.1, 0.1);
    let enl_i1 = render(&dark_flat, grain_effect("enlarged", 1.0), BOUNDS, 128);
    assert!((enl_i1[0] - 0.0975).abs() < 2e-3, "Enlarged Intensity 1 must blend the shadow crush at weight 0.025 (about 0.0975): {}", enl_i1[0]);

    // Very large finite F32 input stays finite and renders like white.
    let white_out = render(&rgb_flat(1.0, 1.0, 1.0), grain_effect("enlarged", 40.0), BOUNDS, 128);
    for big in [1e8f32, 1e38] {
        let out = render(&rgb_flat(big, big, big), grain_effect("enlarged", 40.0), BOUNDS, 128);
        assert!(out.iter().all(|v| v.is_finite()), "Enlarged must stay finite for {big}");
        let diff = out.iter().zip(&white_out).map(|(a, b)| (a - b).abs()).fold(0.0f32, f32::max);
        assert!(diff < 1e-5, "Enlarged of {big} must match white, diff={diff}");
    }
}

#[test]
fn enlarged_keeps_hdr_ratios_unclipped_blends_and_one_pixel_details() {
    // Above-white F32 keeps its channel ratios instead of collapsing to neutral white.
    let hdr_red = render(&rgb_flat(4.0, 1.0, 1.0), grain_effect("enlarged", 40.0), BOUNDS, 128);
    let hdr_red_px = &hdr_red[(64 * SIDE as usize + 64) * 4..][..3];
    assert!(hdr_red_px[0] > 0.8 && hdr_red_px[0] > 3.0 * hdr_red_px[1] && hdr_red_px[0] > 3.0 * hdr_red_px[2], "HDR red must stay red: {hdr_red_px:?}");
    assert!(hdr_red.iter().all(|v| v.is_finite()));

    // Fractional weights blend from the unclipped input: 2.0 at Intensity 20 (weight 0.5) gives 1.0.
    let hdr_half = render(&rgb_flat(2.0, 2.0, 2.0), grain_effect("enlarged", 20.0), BOUNDS, 128);
    assert!(hdr_half[(64 * SIDE as usize + 64) * 4] > 0.99, "Fractional blend must not clip the input first: {}", hdr_half[(64 * SIDE as usize + 64) * 4]);

    // One-pixel details survive at default Intensity: a vertical line, an isolated dot and a 1px checker.
    let mut fine = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, false));
    let mut fine_buf = vec![0.0f32; (SIDE * SIDE) as usize * 3];
    for y in 0..SIDE {
        for x in 0..SIDE {
            let line = x == 20;
            let dot = x == 60 && y == 60;
            let checker = (80..96).contains(&x) && (80..96).contains(&y) && (x + y) % 2 == 0;
            let v = if line || dot || checker { 1.0 } else { 0.0 };
            let o = (y * SIDE + x) as usize * 3;
            fine_buf[o..o + 3].copy_from_slice(&[v, v, v]);
        }
    }
    fine.write_region(BOUNDS, &fine_buf);
    let fine_out = render(&fine, grain_effect("enlarged", 40.0), BOUNDS, 128);
    let at = |x: usize, y: usize| fine_out[(y * SIDE as usize + x) * 3];
    assert!(at(20, 40) > 0.85, "1px line must stay bright: {}", at(20, 40));
    assert!(at(60, 60) > 0.85, "isolated 1px dot must stay bright: {}", at(60, 60));
    assert!(at(88, 88) > 0.85 && at(89, 88) < 0.1, "1px checker must not invert: {} {}", at(88, 88), at(89, 88));
}

#[test]
fn enlarged_fractional_blend_stays_finite_for_infinite_pixels() {
    // An infinite F32 channel must not turn the fractional blend into NaN (Intensity 10 is weight 0.25).
    for inf in [f32::INFINITY, f32::NEG_INFINITY] {
        let out = render(&rgb_flat(inf, inf, inf), grain_effect("enlarged", 10.0), BOUNDS, 128);
        assert!(out.iter().all(|v| v.is_finite()), "Enlarged at a fractional Intensity must stay finite for {inf}");
    }
}

#[test]
fn enlarged_nan_pixel_does_not_spread_to_neighbors() {
    // A NaN channel in an opaque F32 flat must not reach the four adjacent pixels, at full and fractional weight.
    let small = Rect::new(0, 0, 16, 16);
    let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, true));
    s.fill_rect(small, &[0.5, 0.5, 0.5, 1.0]);
    s.fill_rect(Rect::new(8, 8, 9, 9), &[f32::NAN, 0.5, f32::NAN, 1.0]);
    for intensity in [40.0, 10.0] {
        let out = render(&s, grain_effect("enlarged", intensity), small, 16);
        for (x, y) in [(8usize, 8usize), (7, 8), (9, 8), (8, 7), (8, 9)] {
            let idx = (y * 16 + x) * 4;
            assert!(out[idx..idx + 3].iter().all(|v| v.is_finite()), "Enlarged spread NaN to ({x}, {y}) at Intensity {intensity}: {:?}", &out[idx..idx + 3]);
        }
    }
}

#[test]
fn enlarged_full_detail_keeps_pixel_next_to_huge_neighbors() {
    // A 1.0 pixel among 1e16 neighbors stands out fully and must come out like white, not black.
    let small = Rect::new(0, 0, 16, 16);
    let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, true));
    s.fill_rect(small, &[1e16, 1e16, 1e16, 1.0]);
    s.fill_rect(Rect::new(8, 8, 9, 9), &[1.0, 1.0, 1.0, 1.0]);
    let out = render(&s, grain_effect("enlarged", 40.0), small, 16);
    let idx = (8 * 16 + 8) * 4;
    assert!(out[idx] > 0.85 && out[idx + 1] > 0.85 && out[idx + 2] > 0.85, "full-detail endpoint lost: {:?}", &out[idx..idx + 3]);
}

#[test]
fn enlarged_ignores_hidden_neighbor_rgb() {
    // Enlarged ignores RGB stored in fully transparent neighbors.
    let small = Rect::new(0, 0, 16, 16);
    let mut hidden_black = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, true));
    hidden_black.fill_rect(small, &[0.0, 0.0, 0.0, 0.0]);
    hidden_black.fill_rect(Rect::new(7, 7, 9, 9), &[1.0, 1.0, 1.0, 1.0]);
    let mut hidden_white = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, true));
    hidden_white.fill_rect(small, &[1.0, 1.0, 1.0, 0.0]);
    hidden_white.fill_rect(Rect::new(7, 7, 9, 9), &[1.0, 1.0, 1.0, 1.0]);
    let out_hb = render(&hidden_black, grain_effect("enlarged", 40.0), small, 16);
    let out_hw = render(&hidden_white, grain_effect("enlarged", 40.0), small, 16);
    let idx = (7 * 16 + 7) * 4;
    assert!((out_hb[idx] - out_hw[idx]).abs() < 1e-5 && out_hb[idx] > 0.85, "hidden RGB leaked: {:?} vs {:?}", &out_hb[idx..idx + 4], &out_hw[idx..idx + 4]);
}
