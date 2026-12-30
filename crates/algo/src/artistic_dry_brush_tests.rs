//! Dry Brush (`filter.gallery.dryBrush`): clean flats and smooth ramps, octagon corner rounding, dark edge rims, and crisp checker (#28463).

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{FilterParams, GalleryEffect, GalleryFilter, apply_tiled};

const SIDE: i32 = 256;
const BOUNDS: Rect = Rect::new(0, 0, SIDE, SIDE);

fn render_with(s: &Surface, bounds: Rect, filter: GalleryFilter, size: f32, detail: f32, tex: f32, tile: i32) -> Vec<f32> {
    let mut e = GalleryEffect::new(filter);
    e.set("brushSize", size);
    e.set("brushDetail", detail);
    e.set("texture", tex);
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
fn dry_brush_keeps_ramps_and_flats_clean_and_rims_edges() {
    let test_img = rgb_surface(SIDE, SIDE, |x, y| {
        let a = if (x + y) % 5 == 0 { 0.4 } else { 0.9 };
        if y < 64 {
            let v = x as f32 / 255.0;
            [v, v, v, a]
        } else if y < 128 {
            if x < 64 {
                [200.0 / 255.0, 50.0 / 255.0, 50.0 / 255.0, a]
            } else if x < 128 {
                [50.0 / 255.0, 200.0 / 255.0, 50.0 / 255.0, a]
            } else if x < 192 {
                [50.0 / 255.0, 50.0 / 255.0, 200.0 / 255.0, a]
            } else {
                [1.0, 128.0 / 255.0, 0.0, a]
            }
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

    let def = render_with(&test_img, BOUNDS, GalleryFilter::DryBrush, 2.0, 8.0, 1.0, 256);
    let bd0 = render_with(&test_img, BOUNDS, GalleryFilter::DryBrush, 2.0, 0.0, 1.0, 256);
    let bd10 = render_with(&test_img, BOUNDS, GalleryFilter::DryBrush, 2.0, 10.0, 1.0, 256);
    let tex3 = render_with(&test_img, BOUNDS, GalleryFilter::DryBrush, 2.0, 8.0, 3.0, 256);

    // Transparency unchanged.
    for (idx, p) in def.as_chunks::<4>().0.iter().enumerate() {
        let x = idx as i32 % SIDE;
        let y = idx as i32 / SIDE;
        let expected_a = if (x + y) % 5 == 0 { 0.4 } else { 0.9 };
        assert!((p[3] - expected_a).abs() < 1e-6, "alpha changed at ({x},{y})");
    }

    // Smooth gray ramp stays smooth (within 3/255 of source) at Texture 1 and Texture 3.
    for (name, buf) in [("Texture 1", &def), ("Texture 3", &tex3)] {
        for x in 16..240usize {
            let v = buf[(32 * SIDE as usize + x) * 4] * 255.0;
            assert!((v - x as f32).abs() <= 3.0, "{name}: ramp banded/noisy at x={x}: {v}");
        }
    }

    // Insides of flat patches keep exact color at Brush Detail 0, 8, 10 and Texture 3.
    for (name, buf) in [("BD 8", &def), ("BD 0", &bd0), ("BD 10", &bd10), ("Tex 3", &tex3)] {
        let p = &buf[(96 * SIDE as usize + 32) * 4..];
        assert!(
            (p[0] * 255.0 - 200.0).abs() < 1.0 && (p[1] * 255.0 - 50.0).abs() < 1.0 && (p[2] * 255.0 - 50.0).abs() < 1.0,
            "{name}: red interior changed: {:?}",
            &p[..3]
        );
        let sq_mid = buf[(160 * SIDE as usize + 128) * 4] * 255.0;
        assert!((sq_mid - 128.0).abs() < 1.0, "{name}: gray square center changed: {sq_mid}");
    }

    // Dark rims appear where two patches meet (Red/Green border around x=63..65), and BD 0 has stronger outlines than defaults.
    let min_lum_near_border = |buf: &[f32]| -> f32 {
        (61..=66)
            .map(|x| {
                let p = &buf[(96 * SIDE as usize + x) * 4..];
                0.299 * p[0] + 0.587 * p[1] + 0.114 * p[2]
            })
            .fold(f32::MAX, f32::min)
    };
    let interior_lum = 0.299 * (200.0 / 255.0) + 0.587 * (50.0 / 255.0) + 0.114 * (50.0 / 255.0);
    assert!(min_lum_near_border(&def) < interior_lum - 0.05, "expected dark rim between Red and Green patches");

    let orig = test_img.read_region(BOUNDS);
    let mean_diff_src = |buf: &[f32]| -> f32 {
        buf.as_chunks::<4>()
            .0
            .iter()
            .zip(orig.as_chunks::<4>().0.iter())
            .map(|(p, q)| (p[0] - q[0]).abs() + (p[1] - q[1]).abs() + (p[2] - q[2]).abs())
            .sum::<f32>()
            / (SIDE as f32 * SIDE as f32 * 3.0)
    };
    assert!(mean_diff_src(&bd0) > mean_diff_src(&def) * 1.5, "Brush Detail 0 must make stronger outlines than defaults");
}

#[test]
fn dry_brush_rounds_corners_keeps_checker_crisp_and_preserves_fresco() {
    let scene = rgb_surface(SIDE, SIDE, |x, y| {
        if y < 64 {
            if x < 128 { [200.0 / 255.0, 50.0 / 255.0, 50.0 / 255.0, 1.0] } else { [50.0 / 255.0, 200.0 / 255.0, 50.0 / 255.0, 1.0] }
        } else if y < 160 {
            if (112..144).contains(&x) && (96..128).contains(&y) {
                [128.0 / 255.0, 128.0 / 255.0, 128.0 / 255.0, 1.0]
            } else {
                let v = if x < 128 { 0.0 } else { 1.0 };
                [v, v, v, 1.0]
            }
        } else {
            let v = if ((x / 8) + (y / 8)) % 2 == 0 { 0.0 } else { 1.0 };
            [v, v, v, 1.0]
        }
    });

    let def = render_with(&scene, BOUNDS, GalleryFilter::DryBrush, 2.0, 8.0, 1.0, 256);
    let bs10 = render_with(&scene, BOUNDS, GalleryFilter::DryBrush, 10.0, 8.0, 1.0, 256);

    // Gray square corners (e.g. top-left (112, 96)) are rounded away from gray 128 at defaults and chamfered deeper at BS 10.
    assert!(def[(96 * SIDE as usize + 112) * 4] < 0.1, "top-left corner of gray square must round at defaults");
    assert!(bs10[(97 * SIDE as usize + 113) * 4] < 0.1 && bs10[(96 * SIDE as usize + 114) * 4] < 0.1, "BS 10 must chamfer gray square into an octagon");
    assert!((bs10[(102 * SIDE as usize + 118) * 4] - 128.0 / 255.0).abs() < 0.02, "gray square interior stays 128 at BS 10");
    assert!((bs10[(112 * SIDE as usize + 128) * 4] - 128.0 / 255.0).abs() < 0.02, "gray square center stays 128 at BS 10");

    // BS 10 gives wider dark rims across patch borders than defaults.
    let rim_cols =
        |buf: &[f32]| (118..138).filter(|&x| (buf[(32 * SIDE as usize + x) * 4] - (if x < 128 { 200.0 / 255.0 } else { 50.0 / 255.0 })).abs() > 0.02).count();
    assert!(rim_cols(&bs10) > rim_cols(&def), "BS 10 rims must be wider than defaults");

    // 8px checker stays crisp black & white at both BS 2 and BS 10 (std dev near 0.5 / 128 in 8-bit).
    for (name, buf) in [("defaults", &def), ("BS 10", &bs10)] {
        let chk: Vec<f32> = (176..240usize).flat_map(|y| (16..240usize).map(move |x| buf[(y * SIDE as usize + x) * 4])).collect();
        let mean = chk.iter().sum::<f32>() / chk.len() as f32;
        let sd = (chk.iter().map(|v| (v - mean).powi(2)).sum::<f32>() / chk.len() as f32).sqrt();
        assert!(sd > 0.42, "{name}: 8px checker must stay crisp black & white (sd={sd})");
    }

    // Tile independence at Brush Size 10.
    let t16 = render_with(&scene, BOUNDS, GalleryFilter::DryBrush, 10.0, 8.0, 1.0, 16);
    let worst = t16.iter().zip(&bs10).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
    assert!(worst < 1e-3, "Dry Brush must be tile-independent at BS 10, worst diff={worst}");

    // Grayscale document works without error.
    let mut gray = Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::F32, true));
    for y in 0..64 {
        for x in 0..64 {
            gray.write_pixel(x, y, &[x as f32 / 63.0, 1.0]);
        }
    }
    let gout = render_with(&gray, Rect::new(0, 0, 64, 64), GalleryFilter::DryBrush, 2.0, 8.0, 1.0, 256);
    assert!((gout[(32 * 64 + 32) * 2] - 32.0 / 63.0).abs() < 0.03);

    // Fresco remains distinct from DryBrush and still applies its posterized contrast.
    let fresco = render_with(&scene, BOUNDS, GalleryFilter::Fresco, 2.0, 8.0, 1.0, 256);
    assert!(fresco.iter().zip(&def).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max) > 0.1);
}

#[test]
fn dry_brush_large_brush_keeps_64px_ramp_smooth() {
    let ramp64 = rgb_surface(64, 64, |x, _| {
        let v = x as f32 / 63.0;
        [v, v, v, 1.0]
    });
    let out = render_with(&ramp64, Rect::new(0, 0, 64, 64), GalleryFilter::DryBrush, 10.0, 0.0, 3.0, 64);
    for y in 0..64usize {
        for x in 0..64usize {
            let v = out[(y * 64 + x) * 4] * 255.0;
            let expected = x as f32 / 63.0 * 255.0;
            assert!((v - expected).abs() <= 1.0, "64px ramp banded at ({x},{y}): {v} vs {expected}");
        }
    }
}
