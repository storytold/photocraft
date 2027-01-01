//! Halftone Pattern (`filter.gallery.halftonePattern`): 6px/55px screen scale, gentle low-contrast tones, hard Contrast 50, and selection origin (#28810).

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{FilterParams, GalleryEffect, GalleryFilter, apply_tiled};

const SIDE: i32 = 256;
const BOUNDS: Rect = Rect::new(0, 0, SIDE, SIDE);

fn render_with(s: &Surface, bounds: Rect, size: f32, contrast: f32, pattern: &str, tile: i32) -> Vec<f32> {
    let mut e = GalleryEffect::new(GalleryFilter::HalftonePattern);
    e.set("size", size);
    e.set("contrast", contrast);
    assert!(e.set_choice("patternType", pattern));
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
fn halftone_pattern_spacing_selection_origin_and_center_rings() {
    let mid = rgb_surface(SIDE, SIDE, |_, _| [0.5, 0.5, 0.5, 1.0]);

    // Measure repeat spacing via autocorrelation peak around expected period.
    let period_x = |buf: &[f32], y: usize, min_lag: usize, max_lag: usize| -> usize {
        (min_lag..=max_lag)
            .min_by(|&a, &b| {
                let err = |lag: usize| (32..160).map(|x| (buf[(y * SIDE as usize + x) * 4] - buf[(y * SIDE as usize + x + lag) * 4]).abs()).sum::<f32>();
                err(a).total_cmp(&err(b))
            })
            .unwrap_or(0)
    };
    let period_y = |buf: &[f32], x: usize, min_lag: usize, max_lag: usize| -> usize {
        (min_lag..=max_lag)
            .min_by(|&a, &b| {
                let err = |lag: usize| (32..160).map(|y| (buf[(y * SIDE as usize + x) * 4] - buf[((y + lag) * SIDE as usize + x) * 4]).abs()).sum::<f32>();
                err(a).total_cmp(&err(b))
            })
            .unwrap_or(0)
    };

    // At Size 1: lines repeat every 6px vertically, dots repeat every 6px along both x and y, rings repeat every 6px radially.
    let dot1 = render_with(&mid, BOUNDS, 1.0, 5.0, "dot", 256);
    let line1 = render_with(&mid, BOUNDS, 1.0, 5.0, "line", 256);
    let circ1 = render_with(&mid, BOUNDS, 1.0, 5.0, "circle", 256);
    assert_eq!(period_x(&dot1, 128, 4, 10), 6, "dot Size 1 must repeat every 6px along x");
    assert_eq!(period_y(&dot1, 128, 4, 10), 6, "dot Size 1 must repeat every 6px along y");
    assert_eq!(period_y(&line1, 128, 4, 10), 6, "line Size 1 must repeat every 6px");
    assert_eq!(period_x(&circ1, 128, 4, 10), 6, "circle Size 1 must repeat every 6px radially");

    // Lines stay horizontal and rings stay centered.
    for x in 10..240usize {
        assert!((line1[(128 * SIDE as usize + x) * 4] - line1[(128 * SIDE as usize + 10) * 4]).abs() < 1e-4, "lines must stay horizontal");
    }
    assert!((circ1[(128 * SIDE as usize + 100) * 4] - circ1[(128 * SIDE as usize + 155) * 4]).abs() < 1e-4, "rings must stay centered radially");

    // Size 12 is roughly 9x as wide (~54-56px), never finer.
    let line12 = render_with(&mid, BOUNDS, 12.0, 5.0, "line", 256);
    let p12 = period_y(&line12, 128, 40, 70);
    assert!((50..=60).contains(&p12), "Size 12 period expected ~54-56px (9x Size 1), got {p12}");

    // With a selection (63..191, 61..189), dots align to its top-left corner.
    let sel = Rect::new(63, 61, 191, 189);
    let sel_out = render_with(&mid, sel, 1.0, 5.0, "dot", 256);
    let orig = render_with(&mid, Rect::new(0, 0, 128, 128), 1.0, 5.0, "dot", 256);
    let sel_diff = sel_out.iter().zip(&orig).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
    assert!(sel_diff < 1e-4, "dot grid must start at selection top-left corner, max diff={sel_diff}");

    let selected_lines = render_with(&mid, sel, 1.0, 5.0, "line", 256);
    for (row, y) in selected_lines.chunks_exact(sel.width() as usize * 4).zip(sel.y0..sel.y1) {
        let image_row = (y * SIDE + sel.x0) as usize * 4;
        assert!((row[0] - line1[image_row]).abs() < 1e-4, "line phase must follow image row {y}");
    }

    // The checker exposes blur seams if the Size 12 halo is too small.
    let checker = rgb_surface(SIDE, SIDE, |x, y| {
        let v = ((x / 8 + y / 8) % 2) as f32;
        [v, v, v, 1.0]
    });
    let t16 = render_with(&checker, BOUNDS, 12.0, 5.0, "dot", 16);
    let t256 = render_with(&checker, BOUNDS, 12.0, 5.0, "dot", 256);
    let worst = t16.iter().zip(&t256).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
    assert!(worst < 1e-3, "Halftone Pattern must be tile-independent at Size 12, worst diff={worst}");
}

#[test]
fn halftone_pattern_tones_contrast_white_screen_alpha_and_grayscale() {
    let gray128 = rgb_surface(64, 64, |x, y| [128.0 / 255.0, 128.0 / 255.0, 128.0 / 255.0, if (x + y) % 5 == 0 { 0.45 } else { 0.9 }]);
    let white = rgb_surface(64, 64, |_, _| [1.0, 1.0, 1.0, 1.0]);
    let black = rgb_surface(64, 64, |_, _| [0.0, 0.0, 0.0, 1.0]);
    let b64 = Rect::new(0, 0, 64, 64);

    let vals = |buf: &[f32]| buf.as_chunks::<4>().0.iter().map(|p| p[0]).collect::<Vec<f32>>();
    let stats = |v: &[f32]| -> (f32, f32, f32) {
        let mean = v.iter().sum::<f32>() / v.len() as f32;
        let lo = v.iter().copied().fold(f32::MAX, f32::min);
        let hi = v.iter().copied().fold(f32::MIN, f32::max);
        (mean, lo, hi)
    };

    // At default Contrast 5: mid gray varies only slightly (~10-25 levels) for all 3 pattern types; alpha kept.
    for pat in ["dot", "circle", "line"] {
        let out = render_with(&gray128, b64, 1.0, 5.0, pat, 256);
        for (idx, p) in out.as_chunks::<4>().0.iter().enumerate() {
            let x = idx as i32 % 64;
            let y = idx as i32 / 64;
            let expected_a = if (x + y) % 5 == 0 { 0.45 } else { 0.9 };
            assert!((p[3] - expected_a).abs() < 1e-6, "{pat}: alpha changed at ({x},{y})");
        }
        let v = vals(&out);
        let (mean, lo, hi) = stats(&v);
        assert!(lo > 0.25 && hi < 0.70 && (hi - lo) < 0.30, "{pat} default Contrast 5 must vary gently around midtone: mean={mean} ({lo}..{hi})");
    }

    // Default white shows the screen faintly (not solid 1.0); default black stays solid 0.0.
    let w5 = vals(&render_with(&white, b64, 1.0, 5.0, "dot", 256));
    let (wm, wlo, whi) = stats(&w5);
    assert!(wm > 0.85 && wlo < 0.97 && whi > 0.98, "default white must show screen faintly: mean={wm} ({wlo}..{whi})");
    let b5 = vals(&render_with(&black, b64, 1.0, 5.0, "dot", 256));
    assert!(b5.iter().all(|&v| v < 0.01), "pure black must stay solid");

    // Contrast 50: gray 128 and white become solid Background (1.0), dark (80/255) becomes solid Foreground (0.0),
    // and transition tone (105/255) snaps almost purely binary (harder than Contrast 0 & 5).
    let dark80 = rgb_surface(64, 64, |_, _| [80.0 / 255.0, 80.0 / 255.0, 80.0 / 255.0, 1.0]);
    let trans = rgb_surface(64, 64, |_, _| [105.0 / 255.0, 105.0 / 255.0, 105.0 / 255.0, 1.0]);
    assert!(vals(&render_with(&gray128, b64, 1.0, 50.0, "dot", 256)).iter().all(|&v| v > 0.99), "Contrast 50 gray 128 must be solid bg");
    assert!(vals(&render_with(&white, b64, 1.0, 50.0, "dot", 256)).iter().all(|&v| v > 0.99), "Contrast 50 white must be solid bg");
    assert!(vals(&render_with(&dark80, b64, 1.0, 50.0, "dot", 256)).iter().all(|&v| v < 0.01), "Contrast 50 dark must be solid fg");

    for pat in ["circle", "line"] {
        let white0 = vals(&render_with(&white, b64, 1.0, 0.0, pat, 256));
        assert!(white0.iter().all(|&v| v > 0.99), "{pat}: Contrast 0 white stays clean paper");
        let mid50 = vals(&render_with(&gray128, b64, 1.0, 50.0, pat, 256));
        let (mean, lo, hi) = stats(&mid50);
        assert!((0.4..0.6).contains(&mean) && lo < 0.01 && hi > 0.99, "{pat}: Contrast 50 mid-gray keeps both ink and paper ({mean}, {lo}..{hi})");
    }

    let spread_sd = |c: f32| {
        let v = vals(&render_with(&trans, b64, 1.0, c, "dot", 256));
        let m = v.iter().sum::<f32>() / v.len() as f32;
        (v.iter().map(|x| (x - m).powi(2)).sum::<f32>() / v.len() as f32).sqrt()
    };
    let sd0 = spread_sd(0.0);
    let sd5 = spread_sd(5.0);
    let sd25 = spread_sd(25.0);
    let sd50 = spread_sd(50.0);
    assert!(sd0 < sd5 && sd5 < sd25 && sd25 < sd50, "Contrast 0..50 must steadily harden screen: {sd0} < {sd5} < {sd25} < {sd50}");

    // Grayscale document works without error and keeps Contrast 5 gentle + pure black solid.
    let mut g = Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::F32, true));
    g.fill_rect(b64, &[0.5, 1.0]);
    let gout = render_with(&g, b64, 1.0, 5.0, "dot", 256);
    let gvals: Vec<f32> = gout.iter().step_by(2).copied().collect();
    let (_, glo, ghi) = stats(&gvals);
    assert!(glo > 0.25 && ghi < 0.70 && ghi - glo > 0.02, "grayscale midtone should show gentle screen: {glo}..{ghi}");
}

#[test]
fn circle_and_line_change_gradually_through_the_contrast_range() {
    // A Contrast step of 0.1 changes no pixel much, at either end and around the default 5: the
    // kept Contrast 0 and 50 tone mapping must not jump to the soft screen one step away.
    let b64 = Rect::new(0, 0, 64, 64);
    let tones = [0.2f32, 105.0 / 255.0, 0.5, 0.8, 1.0];
    for pat in ["circle", "line"] {
        for tone in tones {
            let flat = rgb_surface(64, 64, |_, _| [tone, tone, tone, 1.0]);
            let pix = |c: f32| render_with(&flat, b64, 1.0, c, pat, 256);
            for (from, to) in [(0.0, 0.1), (4.9, 5.0), (5.0, 5.1), (25.0, 25.1), (49.9, 50.0)] {
                let (a, b) = (pix(from), pix(to));
                let worst = a.iter().zip(&b).map(|(x, y)| (x - y).abs()).fold(0.0, f32::max);
                assert!(worst < 0.1, "{pat} tone {tone}: Contrast {from} to {to} moves a pixel by {worst}");
            }
        }
    }
}
