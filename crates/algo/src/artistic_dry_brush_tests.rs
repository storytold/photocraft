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

/// Fresco output rendered before Dry Brush was split from it: flat, gradient and edge pixels.
#[test]
fn fresco_matches_its_pre_split_output() {
    let bounds = Rect::new(0, 0, 32, 12);
    let source = rgb_surface(32, 12, |x, _| match x {
        0..=9 => [0.2, 0.4, 0.6, 1.0],
        10..=19 => {
            let v = (x - 10) as f32 / 9.0;
            [v, v, v, 1.0]
        }
        _ => [0.9, 0.7, 0.1, 1.0],
    });
    let out = render_with(&source, bounds, GalleryFilter::Fresco, 2.0, 8.0, 1.0, 32);
    let reference: [(usize, [f32; 3]); 8] = [
        (2, [0.03480831, 0.26385856, 0.5280743]),
        (5, [0.041248057, 0.27216774, 0.53716224]),
        (12, [0.0, 0.043963745, 0.1325373]),
        (15, [0.7825458, 0.7893178, 0.8096791]),
        (19, [0.89093506, 0.7256322, 0.1304048]),
        (20, [0.91388476, 0.6313238, 0.0]),
        (21, [0.9488574, 0.66191983, 0.0]),
        (26, [0.97324455, 0.6817631, 0.0]),
    ];
    for (x, rgb) in reference {
        let p = &out[(6 * 32 + x) * 4..];
        assert_same_pixels(&p[..3], &rgb);
    }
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

#[test]
fn dry_brush_keeps_steep_ramps_smooth_at_canvas_edges() {
    let bounds = Rect::new(0, 0, 24, 24);
    for ramp in [|x, _| 24 + 9 * x, |_, y| 231 - 9 * y, |x, y| 24 + 4 * x + 5 * y] as [fn(i32, i32) -> i32; 3] {
        let source = rgb_surface(24, 24, |x, y| {
            let v = ramp(x, y) as f32 / 255.0;
            [v, v, v, 1.0]
        });
        let out = render_with(&source, bounds, GalleryFilter::DryBrush, 10.0, 0.0, 3.0, 24);
        assert_same_pixels(&out, &source.read_region(bounds));
        assert_same_pixels(&out, &render_with(&source, bounds, GalleryFilter::DryBrush, 10.0, 0.0, 3.0, 16));
    }

    let step = rgb_surface(24, 24, |x, _| {
        let v = if x < 2 { 0.3 } else { 0.8 };
        [v, v, v, 1.0]
    });
    let out = render_with(&step, bounds, GalleryFilter::DryBrush, 10.0, 0.0, 3.0, 24);
    assert!(out[12 * 24 * 4] < 0.25, "a real step touching the canvas edge must still draw a rim");
}

#[test]
fn dry_brush_keeps_canvas_ramps_smooth_around_a_transparent_sample() {
    let bounds = Rect::new(0, 0, 24, 24);
    // Transparent samples at a neighbourhood corner of the top-left pixel and inside the ramp.
    for hole in [(9, 9), (0, 0), (5, 3)] {
        for beneath in [0.0, 1.0] {
            let source = rgb_surface(24, 24, |x, y| {
                let v = (24 + 4 * x + 5 * y) as f32 / 255.0;
                if (x, y) == hole { [beneath, beneath, beneath, 0.0] } else { [v, v, v, 1.0] }
            });
            for tile in [24, 16] {
                let out = render_with(&source, bounds, GalleryFilter::DryBrush, 10.0, 0.0, 3.0, tile);
                for (i, p) in out.as_chunks::<4>().0.iter().enumerate() {
                    let (x, y) = ((i % 24) as i32, (i / 24) as i32);
                    // Pixels whose neighbourhood reaches past the canvas edge.
                    let at_edge = !(9..=14).contains(&x) || !(9..=14).contains(&y);
                    if at_edge && (x, y) != hole {
                        let v = (24 + 4 * x + 5 * y) as f32 / 255.0;
                        assert!((p[0] - v).abs() <= 1e-4, "ramp moved at ({x},{y}) with a hole at {hole:?}: {} vs {v}", p[0]);
                    }
                }
            }
        }
    }
}

#[test]
fn dry_brush_ignores_a_distant_transparent_pixel_across_tile_sizes() {
    let bounds = Rect::new(0, 0, 64, 32);
    let render = |hole: bool, tile| {
        let source = rgb_surface(64, 32, |x, y| {
            let v = if (x, y) == (8, 16) { 0.5 + 1.0 / 255.0 } else { 0.5 };
            [v, v, v, if hole && (x, y) == (60, 16) { 0.0 } else { 1.0 }]
        });
        render_with(&source, bounds, GalleryFilter::DryBrush, 2.0, 8.0, 1.0, tile)
    };
    let opaque = render(false, 64);
    for tile in [64, 16] {
        let out = render(true, tile);
        // The hole is outside the reach of every pixel left of x = 40.
        for (i, (a, b)) in out.as_chunks::<4>().0.iter().zip(opaque.as_chunks::<4>().0).enumerate() {
            if i % 64 < 40 {
                assert_same_pixels(a, b);
            }
        }
    }
}

#[test]
fn dry_brush_keeps_a_ramp_constant_along_the_edge_of_a_transparent_area() {
    let bounds = Rect::new(0, 0, 24, 24);
    let source = rgb_surface(24, 24, |x, _| {
        let v = (24 + 9 * x) as f32 / 255.0;
        [v, v, v, if x < 12 { 0.0 } else { 1.0 }]
    });
    for tile in [24, 16] {
        let out = render_with(&source, bounds, GalleryFilter::DryBrush, 10.0, 8.0, 1.0, tile);
        for (i, p) in out.as_chunks::<4>().0.iter().enumerate() {
            let (x, y) = ((i % 24) as i32, (i / 24) as i32);
            if x >= 12 {
                let v = (24 + 9 * x) as f32 / 255.0;
                assert!((p[0] - v).abs() <= 1e-4, "ramp moved at ({x},{y}) with tile {tile}: {} vs {v}", p[0]);
            }
        }
    }
}

#[test]
fn dry_brush_preserves_high_depth_ramp_levels() {
    let bounds = Rect::new(0, 0, 2048, 8);
    let source = rgb_surface(2048, 8, |x, _| [x as f32 / 2047.0, 1.0 - x as f32 / 2047.0, x as f32 / 4094.0, 1.0]);
    let out = render_with(&source, bounds, GalleryFilter::DryBrush, 2.0, 8.0, 1.0, 2048);
    let row = out[4 * 2048 * 4..5 * 2048 * 4].as_chunks::<4>().0;
    for pair in row[4..2044].windows(2) {
        let (a, b) = (pair[0], pair[1]);
        assert!(a[0] < b[0] && a[1] > b[1] && a[2] < b[2], "ramp levels merged: {a:?}, {b:?}");
    }
}

#[test]
fn dry_brush_hdr_neighborhoods_are_tile_independent() {
    let bounds = Rect::new(0, 0, 64, 32);
    for (edge, dark, light, hdr_x, detail, texture) in [(40, 0.0, 0.98, 0, 8.0, 1.0), (32, 0.522483, 1.0, 60, 0.0, 3.0)] {
        let source = rgb_surface(64, 32, |x, y| {
            let v = if (x, y) == (hdr_x, 16) {
                2.0
            } else if x < edge {
                dark
            } else {
                light
            };
            [v, v, v, 1.0]
        });
        let tiled = render_with(&source, bounds, GalleryFilter::DryBrush, 2.0, detail, texture, 16);
        let whole = render_with(&source, bounds, GalleryFilter::DryBrush, 2.0, detail, texture, 64);
        assert_same_pixels(&tiled, &whole);
    }
}

#[test]
fn dry_brush_ignores_rgb_under_transparency() {
    let bounds = Rect::new(0, 0, 48, 48);
    let render = |background: [f32; 3], tile| {
        let source = rgb_surface(48, 48, |x, y| {
            if (15..33).contains(&x) && (15..33).contains(&y) { [1.0, 1.0, 1.0, 1.0] } else { [background[0], background[1], background[2], 0.0] }
        });
        render_with(&source, bounds, GalleryFilter::DryBrush, 2.0, 8.0, 1.0, tile)
    };
    let black = render([0.0; 3], 48);
    let other = render([0.2, 1.0, 2.0], 48);
    let tiled = render([0.2, 1.0, 2.0], 16);
    for (i, p) in black.as_chunks::<4>().0.iter().enumerate() {
        let opaque = (15..33).contains(&(i % 48)) && (15..33).contains(&(i / 48));
        assert_eq!(p[3], f32::from(opaque));
        assert_eq!(other[i * 4 + 3], p[3]);
        assert_eq!(tiled[i * 4 + 3], p[3]);
        if opaque {
            assert_same_pixels(p, &[1.0; 4]);
            assert_same_pixels(p, &other[i * 4..i * 4 + 4]);
        }
    }
    assert_same_pixels(&tiled, &other);
}

#[test]
fn dry_brush_confines_invalid_and_extreme_hdr_samples_to_their_neighborhoods() {
    let bounds = Rect::new(0, 0, 64, 64);
    let source = rgb_surface(64, 64, |x, y| {
        if (8..13).contains(&x) && (8..13).contains(&y) {
            [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 1.0]
        } else if (8..13).contains(&x) && (28..33).contains(&y) {
            [f32::MAX, f32::MIN, 2.0, 1.0]
        } else {
            [0.4, 0.5, 0.6, 1.0]
        }
    });
    let whole = render_with(&source, bounds, GalleryFilter::DryBrush, 2.0, 8.0, 1.0, 64);
    let tiled = render_with(&source, bounds, GalleryFilter::DryBrush, 2.0, 8.0, 1.0, 16);
    assert_same_pixels(&whole, &tiled);
    for (i, p) in whole.as_chunks::<4>().0.iter().enumerate() {
        if i % 64 >= 16 || i / 64 >= 36 {
            assert_same_pixels(p, &[0.4, 0.5, 0.6, 1.0]);
        }
    }
}

fn assert_same_pixels(actual: &[f32], expected: &[f32]) {
    assert_eq!(actual.len(), expected.len());
    for (i, (a, b)) in actual.iter().zip(expected).enumerate() {
        assert!((a - b).abs() <= 1e-6, "sample {i} differs: {a} vs {b}");
    }
}
