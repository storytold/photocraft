//! Bas Relief (`filter.gallery.basRelief`): lit relief across canvas/selection, directional edges, plain RGB average, and Detail/Smoothness controls (#28836).

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{FilterParams, GalleryEffect, GalleryFilter, apply_tiled};

const SIDE: i32 = 256;
const BOUNDS: Rect = Rect::new(0, 0, SIDE, SIDE);

fn bas_relief_effect(detail: f32, smoothness: f32, light: &str) -> GalleryEffect {
    let mut e = GalleryEffect::new(GalleryFilter::BasRelief);
    e.set("detail", detail);
    e.set("smoothness", smoothness);
    assert!(e.set_choice("light", light));
    e
}

fn render(s: &Surface, e: GalleryEffect, area: Rect, bounds: Rect, sel: Option<&Surface>, canvas: Rect, tile: i32) -> Vec<f32> {
    apply_tiled(s, &FilterParams::FilterGallery { effects: vec![e] }, area, bounds, sel, tile, Some(canvas)).read_region(canvas)
}

fn build_test_surface(mode: ColorMode, alpha: bool) -> Surface {
    let mut s = Surface::new(PixelFormat::new(mode, SampleType::F32, alpha));
    let ch = s.channels();
    let mut buf = vec![0.0f32; (SIDE * SIDE) as usize * ch];
    for y in 0..SIDE {
        for x in 0..SIDE {
            let [r, g, b] = if y < 64 {
                let v = x as f32 / 255.0;
                [v, v, v]
            } else if y < 128 {
                if x < 64 {
                    [200.0 / 255.0, 50.0 / 255.0, 50.0 / 255.0]
                } else if x < 128 {
                    [50.0 / 255.0, 200.0 / 255.0, 50.0 / 255.0]
                } else if x < 192 {
                    [50.0 / 255.0, 50.0 / 255.0, 200.0 / 255.0]
                } else {
                    [1.0, 128.0 / 255.0, 0.0]
                }
            } else if y < 192 {
                if (112..144).contains(&x) && (144..176).contains(&y) {
                    [128.0 / 255.0; 3]
                } else if x < 128 {
                    [0.0; 3]
                } else {
                    [1.0; 3]
                }
            } else if ((x / 8) + (y / 8)) % 2 == 1 {
                [1.0; 3]
            } else {
                [0.0; 3]
            };
            let o = (y * SIDE + x) as usize * ch;
            if mode == ColorMode::Grayscale {
                buf[o] = (r + g + b) / 3.0;
            } else {
                buf[o] = r;
                buf[o + 1] = g;
                buf[o + 2] = b;
            }
            if alpha {
                buf[o + ch - 1] = if x < 48 && (128..192).contains(&y) { 0.4 } else { 1.0 };
            }
        }
    }
    s.write_region(BOUNDS, &buf);
    s
}

#[test]
fn bas_relief_flat_lighting_directions_edges_and_rgb_average() {
    let s = build_test_surface(ColorMode::Rgb, true);
    let bottom = render(&s, bas_relief_effect(13.0, 3.0, "bottom"), BOUNDS, BOUNDS, None, BOUNDS, 256);
    let top = render(&s, bas_relief_effect(13.0, 3.0, "top"), BOUNDS, BOUNDS, None, BOUNDS, 256);
    let left = render(&s, bas_relief_effect(13.0, 3.0, "left"), BOUNDS, BOUNDS, None, BOUNDS, 256);
    let right = render(&s, bas_relief_effect(13.0, 3.0, "right"), BOUNDS, BOUNDS, None, BOUNDS, 256);
    let top_left = render(&s, bas_relief_effect(13.0, 3.0, "topLeft"), BOUNDS, BOUNDS, None, BOUNDS, 256);
    let px = |buf: &[f32], x: i32, y: i32| buf[(y * SIDE + x) as usize * 4];

    // Flat areas of different colors in the same row take the exact same vertical light.
    for &y in &[16i32, 96, 160] {
        let expected = y as f32 / 255.0;
        for &x in &[32i32, 96, 160, 224] {
            let v = px(&bottom, x, y);
            assert!((v - expected).abs() < 0.02, "Light Bottom flat ({x},{y}) expected ~{expected}, got {v}");
            assert!((px(&top, x, y) + v - 1.0).abs() < 1e-3, "Light Top must invert Light Bottom at ({x},{y})");
        }
    }

    // Light Left runs right-to-left (255 - x on flat areas), Right is its inverse, Top Left is mean(Top, Left).
    for &x in &[20i32, 96, 160, 236] {
        let expected_left = 1.0 - x as f32 / 255.0;
        let v_left = px(&left, x, 96);
        assert!((v_left - expected_left).abs() < 0.02, "Light Left at ({x},96) expected ~{expected_left}, got {v_left}");
        assert!((px(&right, x, 96) + v_left - 1.0).abs() < 1e-3, "Light Right must invert Left at ({x},96)");
        let mean_tl = 0.5 * (px(&top, x, 96) + v_left);
        assert!((px(&top_left, x, 96) - mean_tl).abs() < 0.02, "Top Left flat area must match mean(Top, Left)");
    }

    // Diagonal light symmetries (other 4 directions built by the same rule).
    let bl = render(&s, bas_relief_effect(13.0, 3.0, "bottomLeft"), BOUNDS, BOUNDS, None, BOUNDS, 256);
    let tr = render(&s, bas_relief_effect(13.0, 3.0, "topRight"), BOUNDS, BOUNDS, None, BOUNDS, 256);
    let br = render(&s, bas_relief_effect(13.0, 3.0, "bottomRight"), BOUNDS, BOUNDS, None, BOUNDS, 256);
    for (&x, &y) in [20, 160, 230].iter().zip([20, 96, 170].iter()) {
        assert!((px(&bl, x, y) + px(&tr, x, y) - 1.0).abs() < 1e-3, "Bottom Left and Top Right must invert");
        assert!((px(&top_left, x, y) + px(&br, x, y) - 1.0).abs() < 1e-3, "Top Left and Bottom Right must invert");
    }

    // Light runs once over a 512x512 canvas too.
    let big_b = Rect::new(0, 0, 512, 512);
    let mut big = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, false));
    big.fill_rect(big_b, &[0.4, 0.4, 0.4, 1.0]);
    let big_out = render(&big, bas_relief_effect(13.0, 3.0, "bottom"), big_b, big_b, None, big_b, 256);
    assert!((big_out[(100 * 512 + 256) * 3] - 100.0 / 511.0).abs() < 0.01);
    assert!((big_out[(400 * 512 + 256) * 3] - 400.0 / 511.0).abs() < 0.01);

    // Edges: Light Bottom darkens red->black (y=128, x=32) toward Foreground and brightens orange->white (x=224) toward Background.
    let red_to_black = (123..133).map(|y| px(&bottom, 32, y)).fold(1.0f32, f32::min);
    let orange_to_white = (123..133).map(|y| px(&bottom, 224, y)).fold(0.0f32, f32::max);
    assert!(red_to_black < 0.15, "red->black under Light Bottom must go near Foreground, got {red_to_black}");
    assert!(orange_to_white > 0.85, "orange->white under Light Bottom must go near Background, got {orange_to_white}");

    // Light Left darkens black->white edge (x=128, y=140).
    let black_to_white = (123..133).map(|x| px(&left, x, 140)).fold(1.0f32, f32::min);
    assert!(black_to_white < 0.15, "black->white under Light Left must go near Foreground, got {black_to_white}");

    // Equal plain RGB averages (200,50,50), (50,200,50), (50,50,200) produce NO edge line at x=64 or x=128 under Light Left,
    // while blue (avg 100) to orange (avg 127.7) DOES show a line at x=192.
    let max_err_rg = (60..=68).map(|x| (px(&left, x, 96) - (1.0 - x as f32 / 255.0)).abs()).fold(0.0f32, f32::max);
    let max_err_gb = (124..=132).map(|x| (px(&left, x, 96) - (1.0 - x as f32 / 255.0)).abs()).fold(0.0f32, f32::max);
    let line_bo = (188..=196).map(|x| (px(&left, x, 96) - (1.0 - x as f32 / 255.0)).abs()).fold(0.0f32, f32::max);
    assert!(max_err_rg < 0.01 && max_err_gb < 0.01, "equal RGB-avg patches must show no edge line: rg={max_err_rg}, gb={max_err_gb}");
    assert!(line_bo > 0.03, "blue->orange edge must show a line, got {line_bo}");

    // Alpha stays completely unchanged.
    for y in 0..SIDE {
        for x in 0..SIDE {
            let expected_a = if x < 48 && (128..192).contains(&y) { 0.4 } else { 1.0 };
            assert!((bottom[(y * SIDE + x) as usize * 4 + 3] - expected_a).abs() < 1e-5);
        }
    }
}

#[test]
fn bas_relief_detail_smoothness_selection_swap_tiling_and_grayscale() {
    let s = build_test_surface(ColorMode::Rgb, false);
    let px = |buf: &[f32], x: i32, y: i32| buf[(y * SIDE + x) as usize * 3];

    let measure = |detail: f32, smoothness: f32| {
        let out = render(&s, bas_relief_effect(detail, smoothness, "bottom"), BOUNDS, BOUNDS, None, BOUNDS, 256);
        let deps: Vec<f32> = (96..160).map(|y| (px(&out, 32, y) - y as f32 / 255.0).abs() * 255.0).collect();
        let strength = deps.iter().copied().fold(0.0f32, f32::max);
        let height = deps.iter().filter(|&&d| d > 20.0).count();
        let mut chk = Vec::with_capacity(48 * 128);
        for y in 200..248 {
            for x in 64..192 {
                chk.push(px(&out, x, y) * 255.0);
            }
        }
        let mean = chk.iter().sum::<f32>() / chk.len() as f32;
        let std = (chk.iter().map(|v| (v - mean).powi(2)).sum::<f32>() / chk.len() as f32).sqrt();
        (strength, height, std, out)
    };

    let (_, h_d1, _, out_d1) = measure(1.0, 3.0);
    let (str_def, h_def, std_def, out_def) = measure(13.0, 3.0);
    let (str_d15, h_d15, _, _) = measure(15.0, 3.0);
    let (str_s1, h_s1, std_s1, _) = measure(13.0, 1.0);
    let (str_s15, h_s15, std_s15, _) = measure(13.0, 15.0);

    // Lower Detail -> wider, coarser shapes; higher Detail -> finer and weaker lines.
    assert!(h_d1 > h_def * 2, "Detail 1 must produce much wider relief than Detail 13 ({h_d1} vs {h_def})");
    assert!(
        str_d15 < str_def * 0.6 && h_d15 <= h_def,
        "Detail 15 must give finer/weaker lines than Detail 13: d15=({str_d15},{h_d15}) vs def=({str_def},{h_def})"
    );
    // Higher Smoothness -> softer (wider edge, weaker strength & checker).
    assert!(h_s15 > h_s1 && str_s15 < str_s1 * 0.6 && std_s15 < std_def * 0.4 && std_s1 >= std_def, "Smoothness 15 must soften relative to Smoothness 1/3");

    // Rectangular selection (64..192, 64..192): Light Bottom starts at 0 at top edge (y=64) and rises with canvas slope (16 at y=80, 116 at y=180).
    let sel_rect = Rect::new(64, 64, 192, 192);
    let mut sel_surf = Surface::new(PixelFormat::GRAY8);
    sel_surf.fill_rect(sel_rect, &[1.0]);
    let sel_out = render(&s, bas_relief_effect(13.0, 3.0, "bottom"), sel_rect, sel_rect, Some(&sel_surf), BOUNDS, 64);
    assert!((px(&sel_out, 96, 80) - 16.0 / 255.0).abs() < 0.02, "Selection at y=80 expected ~16/255, got {}", px(&sel_out, 96, 80));
    assert!((px(&sel_out, 96, 180) - 116.0 / 255.0).abs() < 0.02, "Selection at y=180 expected ~116/255, got {}", px(&sel_out, 96, 180));
    let before = s.read_region(BOUNDS);
    assert!((sel_out[20 * SIDE as usize * 3 + 20 * 3] - before[20 * SIDE as usize * 3 + 20 * 3]).abs() < 1e-6, "Outside selection must stay unchanged");

    // Foreground / Background swap inverts, equal colors produce flat color.
    let mut swapped = bas_relief_effect(13.0, 3.0, "bottom");
    swapped.foreground = [1.0, 1.0, 1.0, 1.0];
    swapped.background = [0.0, 0.0, 0.0, 1.0];
    let out_swap = render(&s, swapped, BOUNDS, BOUNDS, None, BOUNDS, 256);
    let max_inv = out_def.iter().zip(&out_swap).map(|(a, b)| (a + b - 1.0).abs()).fold(0.0f32, f32::max);
    assert!(max_inv < 1e-4, "Swapping FG/BG must invert Bas Relief, max err={max_inv}");

    let mut equal = bas_relief_effect(13.0, 3.0, "bottom");
    equal.foreground = [0.3, 0.6, 0.9, 1.0];
    equal.background = [0.3, 0.6, 0.9, 1.0];
    let out_eq = render(&s, equal, BOUNDS, BOUNDS, None, BOUNDS, 256);
    for c in out_eq.as_chunks::<3>().0 {
        assert!((c[0] - 0.3).abs() < 1e-5 && (c[1] - 0.6).abs() < 1e-5 && (c[2] - 0.9).abs() < 1e-5);
    }

    // Tile independence at Detail 1 (wide reach).
    let t16 = render(&s, bas_relief_effect(1.0, 3.0, "bottom"), BOUNDS, BOUNDS, None, BOUNDS, 16);
    let diff = out_d1.iter().zip(&t16).map(|(a, b)| (a - b).abs()).fold(0.0f32, f32::max);
    assert!(diff < 1e-4, "Bas Relief Detail 1 must be tile-independent, diff={diff}");

    // Grayscale document works with the same vertical ramp.
    let gray = build_test_surface(ColorMode::Grayscale, false);
    let gray_out = render(&gray, bas_relief_effect(13.0, 3.0, "bottom"), BOUNDS, BOUNDS, None, BOUNDS, 256);
    assert!((gray_out[96 * SIDE as usize + 32] - 96.0 / 255.0).abs() < 0.02);
    assert!((gray_out[160 * SIDE as usize + 160] - 160.0 / 255.0).abs() < 0.02);
}
