//! Note Paper (`filter.gallery.notePaper`): lifted paper tones, color ordering, embossed grain, crisp edges (#28811).

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{FilterParams, GalleryEffect, GalleryFilter, apply_tiled};

const SIDE: i32 = 128;
const BOUNDS: Rect = Rect::new(0, 0, SIDE, SIDE);

fn render_with(s: &Surface, bounds: Rect, params: (f32, f32, f32), colors: ([f32; 3], [f32; 3]), tile: i32) -> Vec<f32> {
    let (bal, gr, rel) = params;
    let (fg, bg) = colors;
    let mut e = GalleryEffect::new(GalleryFilter::NotePaper);
    e.set("imageBalance", bal);
    e.set("graininess", gr);
    e.set("relief", rel);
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
fn note_paper_tones_swap_invariance_and_blue_yellow_pair() {
    let split = rgb_surface(SIDE, SIDE, |x, y| {
        let v = if x < SIDE / 2 { 0.0 } else { 1.0 };
        let a = if (x + y) % 3 == 0 { 0.4 } else { 0.9 };
        [v, v, v, a]
    });

    let def = render_with(&split, BOUNDS, (25.0, 10.0, 11.0), ([0.0; 3], [1.0; 3]), 256);
    let swapped = render_with(&split, BOUNDS, (25.0, 10.0, 11.0), ([1.0; 3], [0.0; 3]), 256);

    let dark_vals = |buf: &[f32]| -> Vec<f32> {
        (8..(SIDE - 8)).flat_map(|y| (8..(SIDE / 2 - 8)).map(move |x| buf[(y as usize * SIDE as usize + x as usize) * 4] * 255.0)).collect()
    };
    let light_vals = |buf: &[f32]| -> Vec<f32> {
        (8..(SIDE - 8)).flat_map(|y| ((SIDE / 2 + 8)..(SIDE - 8)).map(move |x| buf[(y as usize * SIDE as usize + x as usize) * 4] * 255.0)).collect()
    };

    let (dm, ds) = mean_std(&dark_vals(&def));
    let (lm, ls) = mean_std(&light_vals(&def));
    assert!((140.0..=205.0).contains(&dm), "dark paper should be mid-light gray (~174), got {dm}");
    assert!((200.0..=255.0).contains(&lm) && lm > dm + 25.0, "light paper should be near white (~237 > {dm}), got {lm}");
    assert!(ds > 10.0 && ls > 8.0, "default grain std should be non-trivial, got ({ds}, {ls})");

    // Swapping FG and BG keeps dark and light areas in place.
    let (sdm, _) = mean_std(&dark_vals(&swapped));
    let (slm, _) = mean_std(&light_vals(&swapped));
    assert!(slm > sdm + 25.0 && (sdm - dm).abs() < 10.0 && (slm - lm).abs() < 10.0, "swap broke dark/light roles: ({sdm}, {slm}) vs ({dm}, {lm})");

    // Transparency unchanged.
    for (idx, p) in def.as_chunks::<4>().0.iter().enumerate() {
        let x = idx as i32 % SIDE;
        let y = idx as i32 / SIDE;
        let expected_a = if (x + y) % 3 == 0 { 0.4 } else { 0.9 };
        assert!((p[3] - expected_a).abs() < 1e-6, "transparency changed at ({x},{y})");
    }

    // Dark blue + light yellow keeps dark part dark blue and light part slightly darker yellow.
    let blue = [0.0, 0.0, 160.0 / 255.0];
    let yellow = [1.0, 230.0 / 255.0, 150.0 / 255.0];
    let colored = render_with(&split, BOUNDS, (25.0, 10.0, 11.0), (blue, yellow), 256);
    let dp = &colored[(32 * SIDE as usize + 32) * 4..][..3];
    let lp = &colored[(32 * SIDE as usize + (SIDE as usize - 32)) * 4..][..3];
    assert!(dp[2] > dp[0] + 0.3 && dp[2] > dp[1] + 0.3, "dark blue part lost blue hue: {dp:?}");
    assert!(lp[0] > lp[2] + 0.2 && lp[1] > lp[2] + 0.15, "light yellow part lost yellow hue: {lp:?}");

    // Equal-luminance colors keep swap-independent ordering, and lifting never inverts dark/light order.
    let eq_a = [0.587, 0.0, 0.0];
    let eq_b = [0.0, 0.299, 0.0];
    let eq_1 = render_with(&split, BOUNDS, (25.0, 0.0, 0.0), (eq_a, eq_b), 256);
    let eq_2 = render_with(&split, BOUNDS, (25.0, 0.0, 0.0), (eq_b, eq_a), 256);
    assert_eq!(eq_1, eq_2, "equal-luminance fg/bg swap changed output");

    let near_d = [0.6, 0.6, 0.6];
    let near_l = [0.65, 0.65, 0.65];
    let near_out = render_with(&split, BOUNDS, (25.0, 0.0, 0.0), (near_d, near_l), 256);
    let dark_v = near_out[(32 * SIDE as usize + 32) * 4];
    let light_v = near_out[(32 * SIDE as usize + (SIDE as usize - 32)) * 4];
    assert!(dark_v < light_v, "dark paper ({dark_v}) must stay darker than light paper ({light_v})");

    // Near-black dark colors lift to (almost) neutral gray instead of a strongly tinted paper,
    // and the lift is continuous from black up to a colour already at the lift target.
    for dark in [[1.0 / 255.0, 0.0, 0.0], [0.0, 0.0, 1.0 / 255.0], [2.0 / 255.0, 1.0 / 255.0, 1.0 / 255.0]] {
        let out = render_with(&split, BOUNDS, (25.0, 0.0, 0.0), (dark, [1.0; 3]), 256);
        let p = &out[(32 * SIDE as usize + 32) * 4..][..3];
        let spread = p[0].max(p[1]).max(p[2]) - p[0].min(p[1]).min(p[2]);
        assert!(spread < 0.02, "near-black {dark:?} gave tinted dark paper {p:?}");
        assert!(p[0].max(p[1]).max(p[2]) > 0.65, "near-black {dark:?} was not lifted: {p:?}");
    }
    let mut prev: Option<[f32; 3]> = None;
    for k in 0..=40 {
        let dark = [0.0, 0.0, k as f32 / 40.0 * 0.7];
        let out = render_with(&split, BOUNDS, (25.0, 0.0, 0.0), (dark, [1.0; 3]), 256);
        let p = &out[(32 * SIDE as usize + 32) * 4..][..3];
        if let Some(q) = prev {
            for c in 0..3 {
                assert!((p[c] - q[c]).abs() < 0.1, "lift jumps between neighbouring darks at step {k}: {q:?} -> {p:?}");
            }
        }
        prev = Some([p[0], p[1], p[2]]);
    }
}

#[test]
fn note_paper_embossed_grain_scales_with_relief_and_graininess() {
    let flat_black = rgb_surface(SIDE, SIDE, |_, _| [0.0, 0.0, 0.0, 1.0]);
    let flat_white = rgb_surface(SIDE, SIDE, |_, _| [1.0, 1.0, 1.0, 1.0]);

    let sample_lums = |s: &Surface, gr: f32, rel: f32| -> (Vec<f32>, f32, f32) {
        let buf = render_with(s, BOUNDS, (25.0, gr, rel), ([0.0; 3], [1.0; 3]), 256);
        let grid: Vec<f32> = buf.as_chunks::<4>().0.iter().map(|p| p[0] * 255.0).collect();
        let (mut r0, mut r1, mut c0, mut c1) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        for y in 0..(SIDE as usize - 1) {
            for x in 0..(SIDE as usize - 1) {
                let i = y * SIDE as usize + x;
                r0.push(grid[i]);
                r1.push(grid[i + 1]);
                c0.push(grid[i]);
                c1.push(grid[i + SIDE as usize]);
            }
        }
        (grid, pearson(&r0, &r1), pearson(&c0, &c1))
    };

    let (d_g0, _, _) = sample_lums(&flat_black, 0.0, 11.0);
    let (d_r0, r0_row, _) = sample_lums(&flat_black, 10.0, 0.0);
    let (d_def, def_row, def_col) = sample_lums(&flat_black, 10.0, 11.0);
    let (d_g20, _, _) = sample_lums(&flat_black, 20.0, 11.0);
    let (d_r25, _, _) = sample_lums(&flat_black, 10.0, 25.0);

    let (_, s_g0) = mean_std(&d_g0);
    let (_, s_r0) = mean_std(&d_r0);
    let (_, s_def) = mean_std(&d_def);
    let (_, s_g20) = mean_std(&d_g20);
    let (_, s_r25) = mean_std(&d_r25);

    assert!(s_g0 < 1e-3, "graininess 0 must have zero std, got {s_g0}");
    assert!(s_r0 > 2.0 && s_r0 < s_def, "relief 0 should keep fine grain < default, got {s_r0} vs {s_def}");
    assert!(r0_row.abs() < 0.2, "relief 0 grain should be fine single-pixel noise (low row corr {r0_row})");
    assert!(def_row > def_col + 0.35 && def_row > 0.3, "default embossed grain must stretch horizontally: row={def_row}, col={def_col}");
    assert!(s_g20 > s_def * 1.4, "graininess 20 must amplify std over defaults: {s_g20} vs {s_def}");
    assert!(s_r25 > s_def * 2.0, "relief 25 must strongly amplify embossed std: {s_r25} vs {s_def}");

    let (l_r0, _, _) = sample_lums(&flat_white, 10.0, 0.0);
    let (l_def, _, _) = sample_lums(&flat_white, 10.0, 11.0);
    let (l_r25, _, _) = sample_lums(&flat_white, 10.0, 25.0);
    assert!(mean_std(&l_r25).1 > mean_std(&l_def).1 && mean_std(&l_def).1 > mean_std(&l_r0).1);
}

#[test]
fn note_paper_ignores_hidden_colors_in_both_shadow_rows() {
    let tile = 16;
    let bounds = Rect::new(0, 0, tile * 2, tile * 2);
    let render = |hidden_rgb| {
        let surface = rgb_surface(tile * 2, tile * 2, |_, y| if y == tile - 1 { [hidden_rgb, hidden_rgb, hidden_rgb, 0.0] } else { [0.0, 0.0, 0.0, 1.0] });
        render_with(&surface, bounds, (25.0, 0.0, 11.0), ([0.0; 3], [1.0; 3]), tile)
    };
    let black = render(0.0);
    let white = render(1.0);
    for (i, (a, b)) in black.as_chunks::<4>().0.iter().zip(white.as_chunks::<4>().0).enumerate() {
        let y = i / bounds.width() as usize;
        if y != (tile - 1) as usize {
            assert_eq!(a, b, "hidden color changed visible pixels on row {y}");
            assert_eq!(b, &white[..4], "transparent row cast a shadow on row {y}");
        }
    }
}

#[test]
fn note_paper_balance_zero_keeps_light_tone_after_water_paper() {
    let bounds = Rect::new(0, 0, 32, 32);
    let surface = rgb_surface(32, 32, |_, _| [0.0, 0.0, 0.0, 1.0]);
    let mut note_paper = GalleryEffect::new(GalleryFilter::NotePaper);
    note_paper.set("imageBalance", 0.0);
    note_paper.set("graininess", 0.0);
    let effects = vec![GalleryEffect::new(GalleryFilter::WaterPaper), note_paper];
    let out = apply_tiled(&surface, &FilterParams::FilterGallery { effects }, bounds, bounds, None, 16, Some(bounds));
    assert!(out.read_region(bounds).as_chunks::<4>().0.iter().all(|p| p[0] > 0.95), "balance 0 must select light paper throughout the stack");
}

#[test]
fn note_paper_relief_changes_grain_at_large_offsets() {
    let size = 16;
    let patch = rgb_surface(size, size, |_, _| [0.0, 0.0, 0.0, 1.0]);
    let patch_bounds = Rect::new(0, 0, size, size);
    for origin in [67_108_864, -67_108_864] {
        let bounds = patch_bounds.translate(origin, origin);
        let surface = patch.translated(origin, origin, patch_bounds);
        let colors = ([0.0; 3], [1.0; 3]);
        let fine = render_with(&surface, bounds, (25.0, 10.0, 0.0), colors, size);
        let embossed = render_with(&surface, bounds, (25.0, 10.0, 25.0), colors, size);
        let interior_start = (2 * size * 4) as usize;
        assert!(fine[interior_start..].iter().zip(&embossed[interior_start..]).any(|(a, b)| (a - b).abs() > 0.01), "relief must emboss grain at {origin}");
    }
}

#[test]
fn note_paper_crisp_outlines_checker_balance_and_grayscale() {
    let w = 128;
    let h = 128;
    let bounds = Rect::new(0, 0, w, h);

    // Light on top, dark on bottom -> ~2px dark horizontal line on dark side at Graininess 0, gone at Relief 0.
    let horiz = rgb_surface(w, h, |_, y| {
        let v = if y < h / 2 { 1.0 } else { 0.0 };
        [v, v, v, 1.0]
    });
    let h_g0 = render_with(&horiz, bounds, (25.0, 0.0, 11.0), ([0.0; 3], [1.0; 3]), 256);
    let h_r0 = render_with(&horiz, bounds, (25.0, 0.0, 0.0), ([0.0; 3], [1.0; 3]), 256);
    let px_at = |buf: &[f32], y: i32| buf[(y as usize * w as usize + 64) * 4];
    let interior_dark = px_at(&h_g0, h / 2 + 10);
    assert!(px_at(&h_g0, h / 2) < interior_dark * 0.65, "row at light->dark edge must have dark outline");
    assert!(px_at(&h_g0, h / 2 + 1) < interior_dark * 0.85, "second row at light->dark edge must carry outline");
    assert!((px_at(&h_g0, h / 2 + 3) - interior_dark).abs() < 1e-4, "line should stay 2 px tall");
    assert!((px_at(&h_r0, h / 2) - px_at(&h_r0, h / 2 + 10)).abs() < 1e-4, "relief 0 removes edge lines");

    // Vertical edge and dark-on-top edge get no dark outline.
    let vert = rgb_surface(w, h, |x, _| {
        let v = if x < w / 2 { 1.0 } else { 0.0 };
        [v, v, v, 1.0]
    });
    let v_g0 = render_with(&vert, bounds, (25.0, 0.0, 11.0), ([0.0; 3], [1.0; 3]), 256);
    let v_dark = v_g0[(64 * w as usize + (w as usize / 2 + 10)) * 4];
    assert!((v_g0[(64 * w as usize + w as usize / 2) * 4] - v_dark).abs() < 1e-4, "vertical edge has no dark line");

    let dark_top = rgb_surface(w, h, |_, y| {
        let v = if y < h / 2 { 0.0 } else { 1.0 };
        [v, v, v, 1.0]
    });
    let dt_g0 = render_with(&dark_top, bounds, (25.0, 0.0, 11.0), ([0.0; 3], [1.0; 3]), 256);
    let dt_interior = px_at(&dt_g0, h / 2 - 10);
    assert!((px_at(&dt_g0, h / 2 - 1) - dt_interior).abs() < 1e-4, "dark-on-top row h/2-1 must match interior dark value");
    assert!((px_at(&dt_g0, h / 2 - 2) - dt_interior).abs() < 1e-4, "dark-on-top row h/2-2 must match interior dark value");

    let tiled_h = render_with(&horiz, bounds, (25.0, 10.0, 11.0), ([0.0; 3], [1.0; 3]), 16);
    let untiled_h = render_with(&horiz, bounds, (25.0, 10.0, 11.0), ([0.0; 3], [1.0; 3]), 256);
    let worst = tiled_h.iter().zip(&untiled_h).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
    assert!(worst < 1e-4, "Note Paper must be tile-independent, worst diff={worst}");

    // Crisp 8x8 checker corners at Graininess 0: corners of 8x8 light square stay light, dark stays dark.
    let checker = rgb_surface(w, h, |x, y| {
        let v = if ((x / 8) + (y / 8)) % 2 == 0 { 0.0 } else { 1.0 };
        [v, v, v, 1.0]
    });
    let chk = render_with(&checker, bounds, (25.0, 0.0, 0.0), ([0.0; 3], [1.0; 3]), 256);
    // Cell (x: 8..16, y: 16..24) has (1 + 2) % 2 == 1 -> white corner at (8, 16) and (15, 23).
    assert!(chk[(16 * w as usize + 8) * 4] > 0.9, "top-left corner of 8x8 white checker square rounded off");
    assert!(chk[(23 * w as usize + 15) * 4] > 0.9, "bottom-right corner of 8x8 white checker square rounded off");
    assert!(chk[(8 * w as usize + 8) * 4] < 0.8, "corner of 8x8 black checker square turned light");

    // Image Balance: 0 keeps pure black light; 50 makes gray 240 dark while keeping white 255 light.
    let ramp = rgb_surface(256, 16, |x, _| {
        let v = x as f32 / 255.0;
        [v, v, v, 1.0]
    });
    let rbounds = Rect::new(0, 0, 256, 16);
    let r_b0 = render_with(&ramp, rbounds, (0.0, 0.0, 0.0), ([0.0; 3], [1.0; 3]), 256);
    let r_b25 = render_with(&ramp, rbounds, (25.0, 0.0, 0.0), ([0.0; 3], [1.0; 3]), 256);
    let r_b50 = render_with(&ramp, rbounds, (50.0, 0.0, 0.0), ([0.0; 3], [1.0; 3]), 256);
    assert!(r_b0[0] > 0.95, "balance 0 must keep pure black in light part, got {}", r_b0[0]);
    let sw25 = (0..256).find(|&x| r_b25[(8 * 256 + x) * 4] > 0.9).unwrap_or(256);
    assert!((120..=132).contains(&sw25), "balance 25 ramp switch expected ~126, got {sw25}");
    assert!(r_b50[(8 * 256 + 240) * 4] < 0.85, "balance 50 must make gray 240 dark");
    assert!(r_b50[(8 * 256 + 255) * 4] > 0.95, "balance 50 must keep pure white 255 light");

    // Grayscale document support.
    let mut gray = Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::F32, true));
    for y in 0..h {
        for x in 0..w {
            let v = if x < w / 2 { 0.0 } else { 1.0 };
            gray.write_pixel(x, y, &[v, 1.0]);
        }
    }
    let out_g = render_with(&gray, bounds, (25.0, 10.0, 11.0), ([0.0; 3], [1.0; 3]), 256);
    let out_ref = &out_g;
    let gd: Vec<f32> = (8..(SIDE - 8)).flat_map(|y| (8..(SIDE / 2 - 8)).map(move |x| out_ref[(y as usize * SIDE as usize + x as usize) * 2] * 255.0)).collect();
    let gl: Vec<f32> =
        (8..(SIDE - 8)).flat_map(|y| ((SIDE / 2 + 8)..(SIDE - 8)).map(move |x| out_ref[(y as usize * SIDE as usize + x as usize) * 2] * 255.0)).collect();
    assert!(mean_std(&gl).0 > mean_std(&gd).0 + 25.0);
}
