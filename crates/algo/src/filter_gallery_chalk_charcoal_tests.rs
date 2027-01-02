//! Chalk & Charcoal (`filter.gallery.chalkCharcoal`): clean neutral gray midtones, directional bleed across borders, and area/pressure controls (#28780).

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{FilterParams, GalleryEffect, GalleryFilter, apply_tiled};

const SIDE: i32 = 256;
const BOUNDS: Rect = Rect::new(0, 0, SIDE, SIDE);

fn render_with(s: &Surface, bounds: Rect, charcoal: f32, chalk: f32, pressure: f32, colors: ([f32; 4], [f32; 4]), tile: i32) -> Vec<f32> {
    let mut e = GalleryEffect::new(GalleryFilter::ChalkCharcoal);
    e.set("charcoalArea", charcoal);
    e.set("chalkArea", chalk);
    e.set("strokePressure", pressure);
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
fn chalk_charcoal_midtones_neutral_areas_and_pressure() {
    let bw = ([0.0, 0.0, 0.0, 1.0], [1.0, 1.0, 1.0, 1.0]);
    let fg_blue = [0.0, 0.0, 160.0 / 255.0, 1.0];
    let bg_yellow = [1.0, 230.0 / 255.0, 150.0 / 255.0, 1.0];

    // Flat gray 128 becomes exact neutral 0.5 with default bw, blue/yellow, and swapped fg/bg; alpha kept.
    let g128 = rgb_surface(64, 64, |x, y| [128.0 / 255.0, 128.0 / 255.0, 128.0 / 255.0, if (x + y) % 5 == 0 { 0.4 } else { 0.9 }]);
    let b64 = Rect::new(0, 0, 64, 64);
    for (name, cols) in [("bw", bw), ("blue/yellow", (fg_blue, bg_yellow)), ("swapped", (bg_yellow, fg_blue))] {
        let out = render_with(&g128, b64, 6.0, 6.0, 1.0, cols, 256);
        for (idx, p) in out.as_chunks::<4>().0.iter().enumerate() {
            let x = idx as i32 % 64;
            let y = idx as i32 / 64;
            let expected_a = if (x + y) % 5 == 0 { 0.4 } else { 0.9 };
            assert!((p[3] - expected_a).abs() < 1e-6, "{name}: alpha changed at ({x},{y})");
            assert!((p[0] - 0.5).abs() < 1e-3 && (p[1] - 0.5).abs() < 1e-3 && (p[2] - 0.5).abs() < 1e-3, "{name}: mid gray 128 must stay clean 0.5: {p:?}");
        }
    }

    // Matching fg/bg gray 128 keeps a ramp completely flat 0.5.
    let ramp = rgb_surface(SIDE, 32, |x, _| {
        let v = x as f32 / 255.0;
        [v, v, v, 1.0]
    });
    let rbounds = Rect::new(0, 0, SIDE, 32);
    let flat = render_with(&ramp, rbounds, 6.0, 6.0, 1.0, ([0.5, 0.5, 0.5, 1.0], [0.5, 0.5, 0.5, 1.0]), 256);
    assert!(flat.as_chunks::<4>().0.iter().all(|p| (p[0] - 0.5).abs() < 1e-4 && (p[1] - 0.5).abs() < 1e-4));

    // Area 0 preserves black/white extremes; Area 20 pulls midtones (100/255) toward fg/bg.
    let blk = rgb_surface(64, 64, |_, _| [0.0, 0.0, 0.0, 1.0]);
    let wht = rgb_surface(64, 64, |_, _| [1.0, 1.0, 1.0, 1.0]);
    let p100 = rgb_surface(64, 64, |_, _| [100.0 / 255.0, 100.0 / 255.0, 100.0 / 255.0, 1.0]);
    let mean = |buf: &[f32]| buf.as_chunks::<4>().0.iter().map(|p| p[0]).sum::<f32>() / (buf.len() / 4) as f32;
    assert!(mean(&render_with(&blk, b64, 0.0, 6.0, 1.0, bw, 256)) < 0.15, "Charcoal Area 0 must keep black mostly fg");
    assert!(mean(&render_with(&wht, b64, 6.0, 0.0, 1.0, bw, 256)) > 0.85, "Chalk Area 0 must keep white mostly bg");
    let m_def = mean(&render_with(&p100, b64, 6.0, 6.0, 1.0, bw, 256));
    let m_ca20 = mean(&render_with(&p100, b64, 20.0, 6.0, 1.0, bw, 256));
    let m_ch20 = mean(&render_with(&p100, b64, 6.0, 20.0, 1.0, bw, 256));
    assert!(m_ca20 < m_def - 0.10, "Charcoal Area 20 must darken midtones ({m_ca20} vs {m_def})");
    assert!(m_ch20 > m_def + 0.05, "Chalk Area 20 must lighten midtones ({m_ch20} vs {m_def})");

    // Stroke Pressure 0 has softer contrast (no pure 0 or 1); Pressure 5 snaps most pixels to 0, 0.5, or 1.
    let pr0_b = render_with(&blk, b64, 6.0, 6.0, 0.0, bw, 256);
    let pr0_w = render_with(&wht, b64, 6.0, 6.0, 0.0, bw, 256);
    assert!(pr0_b.as_chunks::<4>().0.iter().all(|p| p[0] > 0.03), "Pressure 0 must not reach pure black");
    assert!(pr0_w.as_chunks::<4>().0.iter().all(|p| p[0] < 0.97), "Pressure 0 must not reach pure white");
    let pr5 = render_with(&ramp, rbounds, 6.0, 6.0, 5.0, bw, 256);
    let crisp_count = pr5.as_chunks::<4>().0.iter().filter(|p| p[0] < 0.02 || p[0] > 0.98 || (p[0] - 0.5).abs() < 0.02).count();
    assert!(crisp_count as f32 / (SIDE as f32 * 32.0) > 0.80, "Pressure 5 must snap >=80% to fg/mid/bg");
}

#[test]
fn chalk_charcoal_directions_border_bleed_grayscale_and_tiling() {
    let bw = ([0.0, 0.0, 0.0, 1.0], [1.0, 1.0, 1.0, 1.0]);
    let b64 = Rect::new(0, 0, 64, 64);

    // Directional difference check: along stroke axis variance < perpendicular axis variance.
    let dark = rgb_surface(64, 64, |_, _| [0.15, 0.15, 0.15, 1.0]);
    let light = rgb_surface(64, 64, |_, _| [0.85, 0.85, 0.85, 1.0]);
    let d_out = render_with(&dark, b64, 6.0, 6.0, 1.0, bw, 256);
    let l_out = render_with(&light, b64, 6.0, 6.0, 1.0, bw, 256);
    let axis_diff = |buf: &[f32], dx: isize, dy: isize| -> f32 {
        let mut s = 0.0f32;
        let mut n = 0usize;
        for y in 4..60isize {
            for x in 4..60isize {
                let a = buf[(y as usize * 64 + x as usize) * 4];
                let b = buf[((y + dy) as usize * 64 + (x + dx) as usize) * 4];
                s += (a - b).abs();
                n += 1;
            }
        }
        s / n as f32
    };
    // Foreground strokes along (1, 1): diff along (1,1) < diff along (1,-1).
    assert!(axis_diff(&d_out, 1, 1) < axis_diff(&d_out, 1, -1), "charcoal strokes must run upper-left to lower-right");
    // Background strokes along (1, -1): diff along (1,-1) < diff along (1,1).
    assert!(axis_diff(&l_out, 1, -1) < axis_diff(&l_out, 1, 1), "chalk strokes must run lower-left to upper-right");

    // Strokes cross shape borders: dark strokes bleed into adjacent white side across x=128.
    let step = rgb_surface(SIDE, SIDE, |x, _| {
        let v = if x < SIDE / 2 { 0.0 } else { 1.0 };
        [v, v, v, 1.0]
    });
    let st_out = render_with(&step, BOUNDS, 6.0, 6.0, 1.0, bw, 256);
    let bleed_mean = (32..224).map(|y| st_out[(y * SIDE as usize + 129) * 4]).sum::<f32>() / 192.0;
    assert!(bleed_mean < 0.85, "charcoal strokes must bleed past border into white side: {bleed_mean}");

    // Tile independence across step edge.
    let t16 = render_with(&step, BOUNDS, 6.0, 6.0, 1.0, bw, 16);
    let worst = t16.iter().zip(&st_out).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
    assert!(worst < 1e-3, "Chalk & Charcoal must be tile-independent across borders, worst diff={worst}");

    // Grayscale document works without error and produces dark/mid/light tones.
    let mut gray = Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::F32, true));
    for y in 0..32 {
        for x in 0..SIDE {
            gray.write_pixel(x, y, &[x as f32 / 255.0, 1.0]);
        }
    }
    let g_out = render_with(&gray, Rect::new(0, 0, SIDE, 32), 6.0, 6.0, 1.0, bw, 256);
    assert!(
        g_out[(16 * SIDE as usize + 8) * 2] < 0.15
            && (g_out[(16 * SIDE as usize + 114) * 2] - 0.5).abs() < 0.02
            && g_out[(16 * SIDE as usize + 248) * 2] > 0.85
    );

    // Hidden RGB under zero alpha must not alter adjacent opaque pixels or source alpha.
    let hidden_white = rgb_surface(64, 64, |x, _| if x < 32 { [1.0, 1.0, 1.0, 0.0] } else { [1.0, 1.0, 1.0, 1.0] });
    let hidden_black = rgb_surface(64, 64, |x, _| if x < 32 { [0.0, 0.0, 0.0, 0.0] } else { [1.0, 1.0, 1.0, 1.0] });
    let out_hw = render_with(&hidden_white, b64, 6.0, 6.0, 1.0, bw, 256);
    let out_hb = render_with(&hidden_black, b64, 6.0, 6.0, 1.0, bw, 256);
    for (idx, (pw, pb)) in out_hw.as_chunks::<4>().0.iter().zip(out_hb.as_chunks::<4>().0.iter()).enumerate() {
        let x = idx % 64;
        if x >= 32 {
            assert_eq!(pw, pb, "hidden RGB leaked into opaque pixel {idx}");
            assert!((pw[3] - 1.0).abs() < 1e-6);
        } else {
            assert_eq!(pw[3], 0.0);
            assert_eq!(pb[3], 0.0);
        }
    }
}

#[test]
fn chalk_charcoal_holds_out_of_range_32_bit_pixels_to_the_tone_range() {
    // Black ink on a colored paper: a stroke strength above 1 would run past the paper color.
    let colors = ([0.0, 0.0, 0.0, 1.0], [0.6, 0.3, 0.2, 1.0]);
    let b64 = Rect::new(0, 0, 64, 64);
    // Out-of-range pixels on a gray ramp, each with the in-range tone it must render as.
    let odd = [(4.0, 1.0), (1.5, 1.0), (-3.0, 0.0), (f32::MAX, 1.0), (f32::INFINITY, 1.0), (f32::NEG_INFINITY, 0.0), (f32::NAN, 0.5)];
    let surface = |in_range: bool| {
        rgb_surface(64, 64, |x, y| {
            let v = match odd.get((x / 9) as usize) {
                Some(&(raw, held)) if y % 16 < 4 => {
                    if in_range {
                        held
                    } else {
                        raw
                    }
                }
                _ => x as f32 / 63.0,
            };
            [v, v, v, 1.0]
        })
    };
    for pressure in [0.0, 1.0, 5.0] {
        let out = render_with(&surface(false), b64, 6.0, 6.0, pressure, colors, 256);
        assert!(out.iter().all(|v| (0.0..=1.0).contains(v)), "pressure {pressure}: every sample stays finite and in range");
        assert_eq!(out, render_with(&surface(true), b64, 6.0, 6.0, pressure, colors, 256), "pressure {pressure}");
    }
}
