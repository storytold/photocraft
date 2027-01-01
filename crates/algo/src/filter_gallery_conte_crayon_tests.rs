//! Conté Crayon (`filter.gallery.conteCrayon`): neutral gray middle, paper texture displacement, and selection-aligned origin (#28808).

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{FilterParams, GalleryEffect, GalleryFilter, apply_tiled};

const SIDE: i32 = 256;
const BOUNDS: Rect = Rect::new(0, 0, SIDE, SIDE);

fn render_with(s: &Surface, bounds: Rect, mut e: GalleryEffect, tile: i32) -> Vec<f32> {
    if !e.values.contains_key("relief") {
        e = GalleryEffect::new(GalleryFilter::ConteCrayon);
    }
    apply_tiled(s, &FilterParams::FilterGallery { effects: vec![e] }, bounds, bounds, None, tile, Some(bounds)).read_region(bounds)
}

fn make_effect(fg_lvl: f32, bg_lvl: f32, tex: &str, scaling: f32, relief: f32, invert: bool, colors: ([f32; 4], [f32; 4])) -> GalleryEffect {
    let mut e = GalleryEffect::new(GalleryFilter::ConteCrayon);
    e.set("foregroundLevel", fg_lvl);
    e.set("backgroundLevel", bg_lvl);
    assert!(e.set_choice("texture", tex));
    e.set("scaling", scaling);
    e.set("relief", relief);
    e.set("invert", if invert { 1.0 } else { 0.0 });
    e.foreground = colors.0;
    e.background = colors.1;
    e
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
fn conte_crayon_tone_curve_neutral_mid_levels_and_flat_colors() {
    let bw = ([0.0, 0.0, 0.0, 1.0], [1.0, 1.0, 1.0, 1.0]);
    let ramp = rgb_surface(SIDE, 16, |x, y| {
        let v = x as f32 / 255.0;
        let a = if (x + y) % 4 == 0 { 0.4 } else { 0.9 };
        [v, v, v, a]
    });
    let rbounds = Rect::new(0, 0, SIDE, 16);

    // Relief 0: flat regions stay flat (no strokes/texture), ramp maps dark->fg, 128..169->mid, light->bg.
    let rel0 = render_with(&ramp, rbounds, make_effect(11.0, 7.0, "canvas", 100.0, 0.0, false, bw), 256);
    for (idx, p) in rel0.as_chunks::<4>().0.iter().enumerate() {
        let x = idx as i32 % SIDE;
        let y = idx as i32 / SIDE;
        let expected_a = if (x + y) % 4 == 0 { 0.4 } else { 0.9 };
        assert!((p[3] - expected_a).abs() < 1e-6, "alpha changed at ({x},{y})");
    }
    let px = |buf: &[f32], x: usize| buf[(8 * SIDE as usize + x) * 4];
    assert!(px(&rel0, 32) < 0.01 && px(&rel0, 64) < 0.02, "dark tones 0..64 must be Foreground");
    assert!((px(&rel0, 136) - 0.5).abs() < 0.02 && (px(&rel0, 164) - 0.5).abs() < 0.02, "mid plateau 128..169 must be flat 0.5");
    assert!(px(&rel0, 224) > 0.99 && px(&rel0, 250) > 0.99, "light tones >212 must be Background");
    // No strokes/texture at Relief 0 on flat gray 100.
    let mid_col = px(&rel0, 100);
    for y in 4..12usize {
        assert!((rel0[(y * SIDE as usize + 100) * 4] - mid_col).abs() < 1e-4, "Relief 0 must have zero texture variance");
    }

    // Middle color stays neutral gray (0.5, 0.5, 0.5) even when fg and bg are chromatic.
    let fg_blue = [0.0, 0.0, 160.0 / 255.0, 1.0];
    let bg_cream = [1.0, 230.0 / 255.0, 150.0 / 255.0, 1.0];
    let colored = render_with(&ramp, rbounds, make_effect(11.0, 7.0, "canvas", 100.0, 0.0, false, (fg_blue, bg_cream)), 256);
    let mid_i = (8 * SIDE as usize + 145) * 4;
    let mp = &colored[mid_i..mid_i + 3];
    assert!((mp[0] - 0.5).abs() < 0.02 && (mp[1] - 0.5).abs() < 0.02 && (mp[2] - 0.5).abs() < 0.02, "mid must be neutral 0.5 gray: {mp:?}");

    // Foreground and Background both gray 128 -> completely flat 0.5 everywhere.
    let both_mid = ([0.5, 0.5, 0.5, 1.0], [0.5, 0.5, 0.5, 1.0]);
    let flat_out = render_with(&ramp, rbounds, make_effect(11.0, 7.0, "canvas", 100.0, 4.0, false, both_mid), 256);
    for p in flat_out.as_chunks::<4>().0 {
        assert!((p[0] - 0.5).abs() < 1e-4 && (p[1] - 0.5).abs() < 1e-4 && (p[2] - 0.5).abs() < 1e-4, "matching fg/bg gray 128 must stay flat");
    }

    // Levels move Foreground/Background shares and preserve dark black / light white at level 1.
    let def = render_with(&ramp, rbounds, make_effect(11.0, 7.0, "canvas", 100.0, 4.0, false, bw), 256);
    let fl1 = render_with(&ramp, rbounds, make_effect(1.0, 7.0, "canvas", 100.0, 4.0, false, bw), 256);
    let fl15 = render_with(&ramp, rbounds, make_effect(15.0, 7.0, "canvas", 100.0, 4.0, false, bw), 256);
    let bl1 = render_with(&ramp, rbounds, make_effect(11.0, 1.0, "canvas", 100.0, 4.0, false, bw), 256);
    let bl15 = render_with(&ramp, rbounds, make_effect(11.0, 15.0, "canvas", 100.0, 4.0, false, bw), 256);

    let fg_count = |buf: &[f32]| buf.as_chunks::<4>().0.iter().filter(|p| p[0] < 0.02).count();
    let bg_count = |buf: &[f32]| buf.as_chunks::<4>().0.iter().filter(|p| p[0] > 0.98).count();
    assert!(fg_count(&fl15) > fg_count(&def) && fg_count(&def) > fg_count(&fl1), "higher Foreground Level must increase Foreground");
    assert!(bg_count(&bl15) > bg_count(&def) && bg_count(&def) > bg_count(&bl1), "higher Background Level must increase Background");
    assert!(px(&fl1, 4) < 0.30 && px(&bl1, 250) > 0.80, "FL 1 keeps black dark and BL 1 keeps white light");
}

#[test]
fn conte_crayon_textures_scaling_relief_invert_selection_and_tiling() {
    let bw = ([0.0, 0.0, 0.0, 1.0], [1.0, 1.0, 1.0, 1.0]);
    let patch = rgb_surface(128, 128, |_, _| [100.0 / 255.0, 100.0 / 255.0, 100.0 / 255.0, 1.0]);
    let pbounds = Rect::new(0, 0, 128, 128);

    // Defaults show clear texture in midtones; black stays dark; white mostly light.
    let canvas_def = render_with(&patch, pbounds, make_effect(11.0, 7.0, "canvas", 100.0, 4.0, false, bw), 256);
    let vals: Vec<f32> = canvas_def.as_chunks::<4>().0.iter().map(|p| p[0]).collect();
    let mean = vals.iter().sum::<f32>() / vals.len() as f32;
    let sd = (vals.iter().map(|v| (v - mean).powi(2)).sum::<f32>() / vals.len() as f32).sqrt();
    assert!(sd > 0.05, "default relief must texture midtones cleanly: sd={sd}");

    let black = rgb_surface(64, 64, |_, _| [0.0, 0.0, 0.0, 1.0]);
    let white = rgb_surface(64, 64, |_, _| [1.0, 1.0, 1.0, 1.0]);
    let blk_def = render_with(&black, Rect::new(0, 0, 64, 64), make_effect(11.0, 7.0, "canvas", 100.0, 4.0, false, bw), 256);
    let wht_def = render_with(&white, Rect::new(0, 0, 64, 64), make_effect(11.0, 7.0, "canvas", 100.0, 4.0, false, bw), 256);
    let blk_mean = blk_def.as_chunks::<4>().0.iter().map(|p| p[0]).sum::<f32>() / 4096.0;
    let wht_mean = wht_def.as_chunks::<4>().0.iter().map(|p| p[0]).sum::<f32>() / 4096.0;
    assert!(blk_mean < 0.05 && wht_mean > 0.90, "black stays dark ({blk_mean}) and white mostly light ({wht_mean})");

    // Relief 50 pushes even black and white into ~half fg / half gray 0.5.
    let rel50_w = render_with(&white, Rect::new(0, 0, 64, 64), make_effect(11.0, 7.0, "canvas", 100.0, 50.0, false, bw), 256);
    let w50_mean = rel50_w.as_chunks::<4>().0.iter().map(|p| p[0]).sum::<f32>() / 4096.0;
    assert!(w50_mean < 0.45 && w50_mean > 0.12, "Relief 50 white should sit near fg/mid mix: {w50_mean}");

    // Four textures, Scaling 50 vs 200, and Invert are all distinct; two runs are identical.
    let diff = |a: &[f32], b: &[f32]| a.iter().zip(b).map(|(x, y)| (x - y).abs()).sum::<f32>() / a.len() as f32;
    let brick = render_with(&patch, pbounds, make_effect(11.0, 7.0, "brick", 100.0, 4.0, false, bw), 256);
    let burlap = render_with(&patch, pbounds, make_effect(11.0, 7.0, "burlap", 100.0, 4.0, false, bw), 256);
    let sand = render_with(&patch, pbounds, make_effect(11.0, 7.0, "sandstone", 100.0, 4.0, false, bw), 256);
    let sc50 = render_with(&patch, pbounds, make_effect(11.0, 7.0, "canvas", 50.0, 4.0, false, bw), 256);
    let sc200 = render_with(&patch, pbounds, make_effect(11.0, 7.0, "canvas", 200.0, 4.0, false, bw), 256);
    let inv = render_with(&patch, pbounds, make_effect(11.0, 7.0, "canvas", 100.0, 4.0, true, bw), 256);
    assert!(diff(&canvas_def, &brick) > 0.03 && diff(&canvas_def, &burlap) > 0.03 && diff(&canvas_def, &sand) > 0.03);
    assert!(diff(&brick, &burlap) > 0.03 && diff(&sc50, &sc200) > 0.03 && diff(&canvas_def, &inv) > 0.03);
    assert_eq!(canvas_def, render_with(&patch, pbounds, make_effect(11.0, 7.0, "canvas", 100.0, 4.0, false, bw), 256));

    // Selection bounds set the texture origin.
    let big = rgb_surface(SIDE, SIDE, |_, _| [100.0 / 255.0, 100.0 / 255.0, 100.0 / 255.0, 1.0]);
    let sel_b = Rect::new(37, 29, 101, 93);
    let sel_out = render_with(&big, sel_b, make_effect(11.0, 7.0, "brick", 100.0, 4.0, false, bw), 256);
    let orig_b = Rect::new(0, 0, 64, 64);
    let orig_out = render_with(&big, orig_b, make_effect(11.0, 7.0, "brick", 100.0, 4.0, false, bw), 256);
    let sel_diff = sel_out.iter().zip(&orig_out).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
    assert!(sel_diff < 1e-4, "selection texture must start at selection top-left corner, diff={sel_diff}");
    for (x, y) in [(1 << 23, 0), (0, -(1 << 24))] {
        let shifted = Rect::new(x, y, x + 64, y + 64);
        let mut far = Surface::new(big.format());
        far.fill_rect(shifted, &[100.0 / 255.0, 100.0 / 255.0, 100.0 / 255.0, 1.0]);
        let out = render_with(&far, shifted, make_effect(11.0, 7.0, "brick", 100.0, 4.0, false, bw), 16);
        assert_eq!(out, orig_out, "the texture must keep its phase at origin ({x},{y})");
    }

    // Tile independence & Grayscale document.
    let step = rgb_surface(SIDE, SIDE, |x, _| {
        let v = if x < SIDE / 2 { 0.0 } else { 1.0 };
        [v, v, v, 1.0]
    });
    let t16 = render_with(&step, BOUNDS, make_effect(11.0, 7.0, "canvas", 100.0, 4.0, false, bw), 16);
    let t256 = render_with(&step, BOUNDS, make_effect(11.0, 7.0, "canvas", 100.0, 4.0, false, bw), 256);
    let worst = t16.iter().zip(&t256).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
    assert!(worst < 1e-3, "Conte Crayon must be tile-independent, worst diff={worst}");

    let mut gray = Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::F32, true));
    gray.fill_rect(Rect::new(0, 0, 64, 64), &[100.0 / 255.0, 1.0]);
    let gout = render_with(&gray, Rect::new(0, 0, 64, 64), make_effect(11.0, 7.0, "canvas", 100.0, 4.0, false, bw), 256);
    let g_lo = gout.iter().step_by(2).copied().fold(f32::MAX, f32::min);
    let g_hi = gout.iter().step_by(2).copied().fold(f32::MIN, f32::max);
    assert!(g_lo < 0.1 && g_hi > 0.4, "grayscale midtone should show texture: {g_lo}..{g_hi}");

    // Light direction changes the paper relief highlights/shadows at Relief > 0.
    let mut e_bottom = make_effect(11.0, 7.0, "canvas", 100.0, 4.0, false, bw);
    assert!(e_bottom.set_choice("light", "bottom"));
    let bottom_out = render_with(&patch, pbounds, e_bottom, 256);
    assert!(diff(&canvas_def, &bottom_out) > 0.01, "Light control should affect textured relief");

    // Inside the first brick, the slope at row 1 faces Top and the slope at row 10 faces Bottom.
    let columns = 4..20;
    let brightness = |out: &[f32], row: usize| columns.clone().map(|x| out[(row * 128 + x) * 4]).sum::<f32>() / columns.len() as f32;
    for invert in [false, true] {
        let mut effect = make_effect(11.0, 7.0, "brick", 100.0, 4.0, invert, bw);
        let top = render_with(&patch, pbounds, effect.clone(), 256);
        assert!(effect.set_choice("light", "bottom"));
        let bottom = render_with(&patch, pbounds, effect, 256);
        let (top_facing, bottom_facing) = if invert { (10, 1) } else { (1, 10) };
        let top_gain = brightness(&top, top_facing) - brightness(&bottom, top_facing);
        let bottom_gain = brightness(&bottom, bottom_facing) - brightness(&top, bottom_facing);
        assert!(top_gain > 0.01, "Top must brighten the slope it faces (Invert: {invert}, gain: {top_gain})");
        assert!(bottom_gain > 0.01, "Bottom must brighten the slope it faces (Invert: {invert}, gain: {bottom_gain})");
    }

    // Hidden RGB under zero alpha must not alter adjacent opaque pixels or source alpha.
    let b64 = Rect::new(0, 0, 64, 64);
    let hidden_black = rgb_surface(64, 64, |x, _| if x < 32 { [0.0, 0.0, 0.0, 0.0] } else { [145.0 / 255.0, 145.0 / 255.0, 145.0 / 255.0, 1.0] });
    let hidden_gray = rgb_surface(64, 64, |x, _| {
        let a = if x < 32 { 0.0 } else { 1.0 };
        [145.0 / 255.0, 145.0 / 255.0, 145.0 / 255.0, a]
    });
    let out_hb = render_with(&hidden_black, b64, make_effect(11.0, 7.0, "canvas", 100.0, 0.0, false, bw), 256);
    let out_hg = render_with(&hidden_gray, b64, make_effect(11.0, 7.0, "canvas", 100.0, 0.0, false, bw), 256);
    for (idx, (pb, pg)) in out_hb.as_chunks::<4>().0.iter().zip(out_hg.as_chunks::<4>().0.iter()).enumerate() {
        let x = idx % 64;
        if x >= 32 {
            assert_eq!(pb, pg, "hidden RGB leaked into opaque pixel {idx}");
            assert!((pb[3] - 1.0).abs() < 1e-6);
        } else {
            assert_eq!(pb[3], 0.0);
            assert_eq!(pg[3], 0.0);
        }
    }
}

#[test]
fn conte_crayon_blur_excludes_non_finite_tones_and_hidden_rgb() {
    let bounds = Rect::new(0, 0, 32, 16);
    let mut surface = rgb_surface(32, 16, |_, _| [0.4, 0.4, 0.4, 1.0]);
    let effect = || make_effect(11.0, 7.0, "canvas", 100.0, 0.0, false, ([0.0, 0.0, 0.0, 1.0], [1.0; 4]));
    for with_hidden in [false, true] {
        surface.write_pixel(15, 7, &[0.4, 0.4, 0.4, 1.0]);
        if with_hidden {
            surface.write_pixel(16, 7, &[1.0, 1.0, 1.0, 0.0]);
        }
        let expected = render_with(&surface, bounds, effect(), 32);
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            surface.write_pixel(15, 7, &[0.4, bad, 0.4, 1.0]);
            for tile in [16, 32] {
                let out = render_with(&surface, bounds, effect(), tile);
                assert!(out.iter().zip(&expected).all(|(a, b)| (a - b).abs() < 1e-5), "tone {bad}, tile {tile}, hidden RGB present: {with_hidden}");
            }
        }
    }
}

#[test]
fn conte_crayon_blur_keeps_extreme_finite_tones_local() {
    let bounds = Rect::new(0, 0, 32, 1);
    let mut surface = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, false));
    surface.fill_rect(bounds, &[0.4; 3]);
    let effect = || make_effect(11.0, 7.0, "canvas", 100.0, 0.0, false, ([0.0, 0.0, 0.0, 1.0], [1.0; 4]));
    let clean = render_with(&surface, bounds, effect(), 32);
    for extreme in [-2e38, 2e38] {
        surface.write_pixel(15, 0, &[extreme; 3]);
        let out = render_with(&surface, bounds, effect(), 32);
        let neighbor = 16 * 3;
        assert!((out[neighbor] - clean[neighbor]) * extreme.signum() > 0.1, "finite tone {extreme} should affect the adjacent pixel");
        assert!(out[20 * 3..].iter().zip(&clean[20 * 3..]).all(|(a, b)| (a - b).abs() < 1e-5), "finite tone {extreme} should leave distant pixels alone");
        assert_eq!(out, render_with(&surface, bounds, effect(), 16), "finite tone {extreme} must render the same across a tile boundary");
    }
}
