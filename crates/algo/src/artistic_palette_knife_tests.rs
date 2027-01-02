//! Palette Knife (`filter.gallery.paletteKnife`): smooth ramps, soft patch blends, lost square corners, crisp checker, and area spread (#28483).

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{FilterParams, GalleryEffect, GalleryFilter, apply_tiled};

const SIDE: i32 = 256;
const BOUNDS: Rect = Rect::new(0, 0, SIDE, SIDE);

fn render_with(s: &Surface, bounds: Rect, size: f32, detail: f32, softness: f32, tile: i32) -> Vec<f32> {
    let mut e = GalleryEffect::new(GalleryFilter::PaletteKnife);
    e.set("strokeSize", size);
    e.set("strokeDetail", detail);
    e.set("softness", softness);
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
fn palette_knife_size_1_smooth_ramps_soft_patch_blends_and_corners() {
    let scene = rgb_surface(SIDE, SIDE, |x, y| {
        let a = if (x + y) % 5 == 0 { 0.45 } else { 0.9 };
        if y < 64 {
            let v = x as f32 / 255.0;
            [v, v, v, a]
        } else if y < 128 {
            if x < 128 { [200.0 / 255.0, 50.0 / 255.0, 50.0 / 255.0, a] } else { [50.0 / 255.0, 200.0 / 255.0, 50.0 / 255.0, a] }
        } else if y < 192 {
            if (112..144).contains(&x) && (144..176).contains(&y) {
                [128.0 / 255.0, 128.0 / 255.0, 128.0 / 255.0, a]
            } else {
                let v = if x < 128 { 0.0 } else { 1.0 };
                [v, v, v, a]
            }
        } else {
            let v = if ((x / 8) + (y / 8)) % 2 == 0 { 0.0 } else { 1.0 };
            [v, v, v, a]
        }
    });
    let orig = scene.read_region(BOUNDS);

    // Stroke Size 1 leaves the image visually unchanged.
    let ss1 = render_with(&scene, BOUNDS, 1.0, 3.0, 0.0, 256);
    let ss1_diff = ss1.iter().zip(&orig).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
    assert!(ss1_diff < 1e-3, "Stroke Size 1 must leave image unchanged, max diff={ss1_diff}");

    let def = render_with(&scene, BOUNDS, 25.0, 3.0, 0.0, 256);
    let ss50 = render_with(&scene, BOUNDS, 50.0, 3.0, 0.0, 256);
    let sd1 = render_with(&scene, BOUNDS, 25.0, 1.0, 0.0, 256);
    let soft10 = render_with(&scene, BOUNDS, 25.0, 3.0, 10.0, 256);

    // Transparency unchanged.
    for (idx, p) in def.as_chunks::<4>().0.iter().enumerate() {
        let x = idx as i32 % SIDE;
        let y = idx as i32 / SIDE;
        let expected_a = if (x + y) % 5 == 0 { 0.45 } else { 0.9 };
        assert!((p[3] - expected_a).abs() < 1e-6, "alpha changed at ({x},{y})");
    }

    // Smooth gray ramp stays smooth (no posterization bands) across settings.
    for (name, buf) in [("Defaults", &def), ("SS 1", &ss1), ("SS 50", &ss50), ("SD 1", &sd1), ("Soft 10", &soft10)] {
        let max_step = (20..235usize).map(|x| (buf[(32 * SIDE as usize + x + 1) * 4] - buf[(32 * SIDE as usize + x) * 4]).abs() * 255.0).fold(0.0, f32::max);
        assert!(max_step < 2.5, "{name}: gray ramp must not band (max step={max_step})");
    }

    // Soft blend across Red/Green patch border (~16px at defaults, wider at SS 50) while patch interiors stay clean.
    let blend_width = |buf: &[f32]| -> usize {
        (80..176usize)
            .filter(|&x| {
                let p = &buf[(96 * SIDE as usize + x) * 4..];
                p[0] > 60.0 / 255.0 && p[1] > 60.0 / 255.0
            })
            .count()
    };
    let w_def = blend_width(&def);
    let w_ss50 = blend_width(&ss50);
    assert!(w_def >= 10, "Defaults must softly blend patch border ({w_def}px)");
    assert!(w_ss50 > w_def + 6, "SS 50 blend ({w_ss50}px) must be wider than defaults ({w_def}px)");
    // Adjacent-pixel step across the Red/Green border must stay smooth (no stencil-boundary jump in `mx`).
    let def_ref = &def;
    let max_border_step = (100..156usize)
        .flat_map(|x| (0..3usize).map(move |c| (def_ref[(96 * SIDE as usize + x + 1) * 4 + c] - def_ref[(96 * SIDE as usize + x) * 4 + c]).abs() * 255.0))
        .fold(0.0f32, f32::max);
    assert!(max_border_step < 20.0, "patch border must transition smoothly without hard steps (max step={max_border_step})");
    let p_red = &def[(96 * SIDE as usize + 32) * 4..];
    assert!((p_red[0] * 255.0 - 200.0).abs() < 1.0 && (p_red[1] * 255.0 - 50.0).abs() < 1.0, "patch interior changed: {:?}", &p_red[..3]);

    // Gray square loses its corners at defaults.
    assert!(def[(144 * SIDE as usize + 112) * 4] < 0.1, "gray square top-left corner must be lost at defaults");
    assert!((def[(160 * SIDE as usize + 128) * 4] - 128.0 / 255.0).abs() < 0.02, "gray square center stays 128");
}

#[test]
fn palette_knife_checker_softness_detail_tiling_and_grayscale() {
    let bw_scene = rgb_surface(SIDE, SIDE, |x, y| {
        let v = if y < 128 {
            if (112..144).contains(&x) && (48..80).contains(&y) {
                128.0 / 255.0
            } else if x < 128 {
                0.0
            } else {
                1.0
            }
        } else if ((x / 8) + (y / 8)) % 2 == 0 {
            0.0
        } else {
            1.0
        };
        [v, v, v, 1.0]
    });

    let def = render_with(&bw_scene, BOUNDS, 25.0, 3.0, 0.0, 256);
    let soft10 = render_with(&bw_scene, BOUNDS, 25.0, 3.0, 10.0, 256);
    let sd1 = render_with(&bw_scene, BOUNDS, 25.0, 1.0, 0.0, 256);
    let ss50 = render_with(&bw_scene, BOUNDS, 50.0, 3.0, 0.0, 256);

    // Checker keeps crisp contrast at Softness 0 and softens slightly at Softness 10.
    let chk_sd = |buf: &[f32]| -> f32 {
        let vals: Vec<f32> = (144..240usize).flat_map(|y| (16..240usize).map(move |x| buf[(y * SIDE as usize + x) * 4])).collect();
        let mean = vals.iter().sum::<f32>() / vals.len() as f32;
        (vals.iter().map(|v| (v - mean).powi(2)).sum::<f32>() / vals.len() as f32).sqrt()
    };
    let sd_0 = chk_sd(&def);
    let sd_10 = chk_sd(&soft10);
    assert!(sd_0 > 0.45, "Softness 0 checker must keep full contrast (sd={sd_0})");
    assert!(sd_10 < sd_0 - 0.02 && sd_10 > 0.30, "Softness 10 must soften checker slightly (sd0={sd_0}, sd10={sd_10})");

    // A fine checker keeps both colours at Stroke Detail 1 (the wide stencil still samples the centre).
    let fine = rgb_surface(SIDE, SIDE, |x, y| {
        let v = if ((x / 2) + (y / 2)) % 2 == 0 { 0.0 } else { 1.0 };
        [v, v, v, 1.0]
    });
    let fine_sd1 = render_with(&fine, BOUNDS, 25.0, 1.0, 0.0, 256);
    let fine_sd3 = render_with(&fine, BOUNDS, 25.0, 3.0, 0.0, 256);
    let fine_sd = |buf: &[f32]| -> f32 {
        let vals: Vec<f32> = (64..192usize).flat_map(|y| (64..192usize).map(move |x| buf[(y * SIDE as usize + x) * 4])).collect();
        let mean = vals.iter().sum::<f32>() / vals.len() as f32;
        (vals.iter().map(|v| (v - mean).powi(2)).sum::<f32>() / vals.len() as f32).sqrt()
    };
    assert!(fine_sd(&fine_sd1) > 0.3, "fine checker must keep contrast at Stroke Detail 1 (sd={})", fine_sd(&fine_sd1));
    assert!(fine_sd(&fine_sd3) > 0.3, "fine checker must keep contrast at Stroke Detail 3 (sd={})", fine_sd(&fine_sd3));

    // Stroke Detail 1 spreads shapes clearly further than Stroke Detail 3 (square shrinks/rounds deeper).
    let sq_area = |buf: &[f32]| -> usize {
        (48..80usize).flat_map(|y| (112..144usize).map(move |x| buf[(y * SIDE as usize + x) * 4])).filter(|&v| v > 0.25 && v < 0.75).count()
    };
    assert!(sq_area(&sd1) < sq_area(&def), "Stroke Detail 1 must spread outer regions further into the square ({} vs {})", sq_area(&sd1), sq_area(&def));

    // Tile independence at Stroke Size 50 as well as Defaults.
    let t16_def = render_with(&bw_scene, BOUNDS, 25.0, 3.0, 0.0, 16);
    let t16_50 = render_with(&bw_scene, BOUNDS, 50.0, 3.0, 0.0, 16);
    let worst_def = t16_def.iter().zip(&def).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
    let worst_50 = t16_50.iter().zip(&ss50).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
    assert!(worst_def < 1e-3 && worst_50 < 1e-3, "must be tile-independent (def={worst_def}, ss50={worst_50})");

    // Grayscale document works without error and softens edges cleanly.
    let mut gray = Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::F32, true));
    for y in 0..64 {
        for x in 0..64 {
            gray.write_pixel(x, y, &[x as f32 / 63.0, 1.0]);
        }
    }
    let gout = render_with(&gray, Rect::new(0, 0, 64, 64), 25.0, 3.0, 0.0, 256);
    assert!((gout[(32 * 64 + 32) * 2] - 32.0 / 63.0).abs() < 0.03);

    // Near-white gradient adjacent to a saturated patch must not show a hard seam.
    let seam = rgb_surface(128, 128, |x, y| if x < 64 { [0.97 + 0.03 * y as f32 / 127.0, 1.0, 1.0, 1.0] } else { [0.8, 0.1, 0.1, 1.0] });
    let seam_out = render_with(&seam, Rect::new(0, 0, 128, 128), 25.0, 3.0, 0.0, 128);
    let max_g_jump = (40..80usize).map(|y| (seam_out[((y + 1) * 128 + 58) * 4 + 1] - seam_out[(y * 128 + 58) * 4 + 1]).abs()).fold(0.0, f32::max);
    assert!(max_g_jump < 0.04, "unexpected hard seam in green channel near (58,y): {max_g_jump}");

    // Colored 8px checker keeps texture instead of flattening into a uniform average.
    let color_chk = rgb_surface(128, 128, |x, y| if ((x / 8) + (y / 8)) % 2 == 0 { [1.0, 0.0, 0.0, 1.0] } else { [0.0, 1.0, 0.0, 1.0] });
    let color_out = render_with(&color_chk, Rect::new(0, 0, 128, 128), 25.0, 3.0, 0.0, 128);
    let r_vals: Vec<f32> = (32..96usize).flat_map(|y| (32..96usize).map(|x| color_out[(y * 128 + x) * 4]).collect::<Vec<_>>()).collect();
    let r_mean = r_vals.iter().sum::<f32>() / r_vals.len() as f32;
    let r_sd = (r_vals.iter().map(|v| (v - r_mean).powi(2)).sum::<f32>() / r_vals.len() as f32).sqrt();
    assert!(r_sd > 0.10, "colored checker lost texture (red sd={r_sd})");

    // Softness scales continuously across intermediate settings (no dead 1..=3 range or plateau on 4..=10).
    let soft1 = render_with(&bw_scene, BOUNDS, 25.0, 3.0, 1.0, 256);
    let soft5 = render_with(&bw_scene, BOUNDS, 25.0, 3.0, 5.0, 256);
    let sd_1 = chk_sd(&soft1);
    let sd_5 = chk_sd(&soft5);
    assert!(sd_1 < sd_0 - 0.005, "Softness 1 must soften beyond Softness 0 (sd0={sd_0}, sd1={sd_1})");
    assert!(sd_5 < sd_1 - 0.02 && sd_5 > sd_10 + 0.02, "Softness 5 must lie between 1 and 10 (sd1={sd_1}, sd5={sd_5}, sd10={sd_10})");

    // Thin 3px colored line on a colored ground stays a single soft band (center is at least as tinted as 2..=4px away).
    let line_img = rgb_surface(128, 128, |x, _| if (63..=65).contains(&x) { [1.0, 0.0, 0.0, 1.0] } else { [0.0, 1.0, 0.0, 1.0] });
    let line_out = render_with(&line_img, Rect::new(0, 0, 128, 128), 25.0, 3.0, 0.0, 128);
    let red_at = |x: usize| line_out[(64 * 128 + x) * 4];
    let center_r = red_at(64);
    assert!(center_r > 0.15, "3px red line center must keep red tint (r={center_r})");
    for dx in 2..=4 {
        assert!(center_r + 1e-4 >= red_at(64 - dx) && center_r + 1e-4 >= red_at(64 + dx), "line split at dx={dx}: center={center_r}, side={}", red_at(64 + dx));
    }

    // Fully transparent RGB must not contaminate adjacent opaque pixels.
    for (name, hidden_rgb) in [("black", [0.0, 0.0, 0.0]), ("white", [1.0, 1.0, 1.0]), ("red", [1.0, 0.0, 0.0])] {
        let img = rgb_surface(128, 128, |x, _| if x < 64 { [1.0, 0.0, 0.0, 1.0] } else { [hidden_rgb[0], hidden_rgb[1], hidden_rgb[2], 0.0] });
        let out = render_with(&img, Rect::new(0, 0, 128, 128), 25.0, 3.0, 0.0, 128);
        let p = &out[(64 * 128 + 63) * 4..];
        assert!((p[0] - 1.0).abs() < 1e-4 && p[1].abs() < 1e-4 && p[2].abs() < 1e-4, "hidden {name} leaked into opaque edge pixel: {:?}", &p[..3]);
    }

    // Colored-gradient tiling check (exercises `3 * r_blur` halo and softness reach).
    let color_grad_tile = rgb_surface(96, 96, |x, y| {
        if y < 48 {
            if x < 48 { [200.0 / 255.0, 50.0 / 255.0, 50.0 / 255.0, 1.0] } else { [50.0 / 255.0, 200.0 / 255.0, 50.0 / 255.0, 1.0] }
        } else if ((x / 8) + (y / 8)) % 2 == 0 {
            [1.0, 0.0, 0.0, 1.0]
        } else {
            [0.0, 1.0, 0.0, 1.0]
        }
    });
    let cg_bounds = Rect::new(0, 0, 96, 96);
    let cg_full = render_with(&color_grad_tile, cg_bounds, 25.0, 3.0, 5.0, 96);
    let cg_t16 = render_with(&color_grad_tile, cg_bounds, 25.0, 3.0, 5.0, 16);
    let cg_diff = cg_full.iter().zip(&cg_t16).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
    assert!(cg_diff < 1e-3, "colored scene must be tile-independent with softness (max diff={cg_diff})");
}
