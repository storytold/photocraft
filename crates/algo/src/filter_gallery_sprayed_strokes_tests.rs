//! Sprayed Strokes (`filter.gallery.sprayedStrokes`): whole-pixel displacement, directional streaks, length/radius scaling, and reach (#28580).

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{FilterParams, GalleryEffect, GalleryFilter, apply_tiled};

const SIDE: i32 = 256;
const BOUNDS: Rect = Rect::new(0, 0, SIDE, SIDE);

fn render_with(s: &Surface, bounds: Rect, len: f32, rad: f32, dir: &str, tile: i32) -> Vec<f32> {
    let mut e = GalleryEffect::new(GalleryFilter::SprayedStrokes);
    e.set("strokeLength", len);
    e.set("sprayRadius", rad);
    assert!(e.set_choice("strokeDirection", dir));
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
fn sprayed_strokes_keeps_exact_palette_scales_with_length_and_radius_and_tiles() {
    let palette = [
        [200.0 / 255.0, 50.0 / 255.0, 50.0 / 255.0],
        [50.0 / 255.0, 200.0 / 255.0, 50.0 / 255.0],
        [50.0 / 255.0, 50.0 / 255.0, 200.0 / 255.0],
        [1.0, 128.0 / 255.0, 0.0],
    ];
    let patches = rgb_surface(SIDE, SIDE, |x, y| {
        let c = palette[((y / 64) as usize + (x / 64) as usize) % 4];
        let a = if (x + y) % 5 == 0 { 0.4 } else { 0.9 };
        [c[0], c[1], c[2], a]
    });
    let orig = patches.read_region(BOUNDS);

    let is_palette = |p: &[f32]| palette.iter().any(|c| (p[0] - c[0]).abs() < 1e-4 && (p[1] - c[1]).abs() < 1e-4 && (p[2] - c[2]).abs() < 1e-4);

    // Zero new colors across Stroke Length, Spray Radius, and all 4 directions; transparency preserved.
    for (len, rad, dir) in [
        (12.0, 7.0, "rightDiagonal"),
        (0.0, 7.0, "rightDiagonal"),
        (20.0, 7.0, "rightDiagonal"),
        (12.0, 0.0, "rightDiagonal"),
        (12.0, 25.0, "rightDiagonal"),
        (12.0, 7.0, "horizontal"),
        (12.0, 7.0, "vertical"),
        (12.0, 7.0, "leftDiagonal"),
    ] {
        let out = render_with(&patches, BOUNDS, len, rad, dir, 256);
        for (idx, p) in out.as_chunks::<4>().0.iter().enumerate() {
            let x = idx as i32 % SIDE;
            let y = idx as i32 / SIDE;
            let expected_a = if (x + y) % 5 == 0 { 0.4 } else { 0.9 };
            assert!((p[3] - expected_a).abs() < 1e-6, "len={len} rad={rad} dir={dir}: alpha changed at ({x},{y})");
            assert!(is_palette(p), "len={len} rad={rad} dir={dir}: invented new color {p:?} at ({x},{y})");
        }
    }

    // Longer Stroke Length changes fewer pixels.
    let changed_frac = |buf: &[f32]| -> usize {
        buf.as_chunks::<4>()
            .0
            .iter()
            .zip(orig.as_chunks::<4>().0.iter())
            .filter(|(a, b)| (a[0] - b[0]).abs() > 1e-4 || (a[1] - b[1]).abs() > 1e-4 || (a[2] - b[2]).abs() > 1e-4)
            .count()
    };
    let c_sl0 = changed_frac(&render_with(&patches, BOUNDS, 0.0, 7.0, "rightDiagonal", 256));
    let c_sl12 = changed_frac(&render_with(&patches, BOUNDS, 12.0, 7.0, "rightDiagonal", 256));
    let c_sl20 = changed_frac(&render_with(&patches, BOUNDS, 20.0, 7.0, "rightDiagonal", 256));
    assert!(c_sl0 > c_sl12 && c_sl12 > c_sl20, "longer Stroke Length must change fewer pixels: sl0={c_sl0}, sl12={c_sl12}, sl20={c_sl20}");

    // Spray Radius 0 leaves small <=2px edge displacement; Spray Radius 25 throws pixels >20px outside a central band.
    let band = rgb_surface(SIDE, SIDE, |_, y| {
        let v = if (112..144).contains(&y) { 1.0 } else { 0.0 };
        [v, v, v, 1.0]
    });
    let sr0 = render_with(&band, BOUNDS, 12.0, 0.0, "rightDiagonal", 256);
    let sr25 = render_with(&band, BOUNDS, 12.0, 25.0, "rightDiagonal", 256);
    let max_dist = |buf: &[f32]| -> i32 {
        let mut furthest = 0;
        for y in 0..SIDE {
            for x in 0..SIDE {
                if !(112..144).contains(&y) && buf[(y as usize * SIDE as usize + x as usize) * 4] > 0.5 {
                    let d = if y < 112 { 112 - y } else { y - 143 };
                    furthest = furthest.max(d);
                }
            }
        }
        furthest
    };
    let over_10px = (0..SIDE)
        .flat_map(|y| (0..SIDE).map(move |x| (x, y)))
        .filter(|&(x, y)| {
            !(112..144).contains(&y) && sr25[(y as usize * SIDE as usize + x as usize) * 4] > 0.5 && (if y < 112 { 112 - y } else { y - 143 }) > 10
        })
        .count();
    assert!(max_dist(&sr0) <= 3 && max_dist(&sr0) >= 1, "SR 0 should have small ragged edges: {}", max_dist(&sr0));
    assert!(max_dist(&sr25) > 20 && over_10px > 100, "SR 25 must spray >20px (max={}, >10px={over_10px})", max_dist(&sr25));

    // Tile independence even at Spray Radius 25 (reach covers furthest pixels).
    let sr25_t16 = render_with(&band, BOUNDS, 12.0, 25.0, "rightDiagonal", 16);
    let worst = sr25_t16.iter().zip(&sr25).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
    assert!(worst < 1e-4, "Sprayed Strokes must be tile-independent at SR 25, worst diff={worst}");
}

#[test]
fn sprayed_strokes_directions_align_streaks_and_grayscale_works() {
    let checker = rgb_surface(SIDE, SIDE, |x, y| {
        let v = if ((x / 8) + (y / 8)) % 2 == 0 { 0.0 } else { 1.0 };
        [v, v, v, 1.0]
    });
    let axis_diff = |buf: &[f32], dx: isize, dy: isize| -> f32 {
        let mut s = 0.0f32;
        let mut n = 0usize;
        for y in 4..(SIDE - 4) as isize {
            for x in 4..(SIDE - 4) as isize {
                let a = buf[(y as usize * SIDE as usize + x as usize) * 4];
                let b = buf[((y + dy) as usize * SIDE as usize + (x + dx) as usize) * 4];
                s += (a - b).abs();
                n += 1;
            }
        }
        s / n as f32
    };

    let horiz = render_with(&checker, BOUNDS, 12.0, 7.0, "horizontal", 256);
    let vert = render_with(&checker, BOUNDS, 12.0, 7.0, "vertical", 256);
    let ldiag = render_with(&checker, BOUNDS, 12.0, 7.0, "leftDiagonal", 256);
    let rdiag = render_with(&checker, BOUNDS, 12.0, 7.0, "rightDiagonal", 256);
    assert!(axis_diff(&horiz, 1, 0) < axis_diff(&horiz, 0, 1), "horizontal streaks must run along x");
    assert!(axis_diff(&vert, 0, 1) < axis_diff(&vert, 1, 0), "vertical streaks must run along y");
    assert!(axis_diff(&ldiag, 1, 1) < axis_diff(&ldiag, 1, -1), "leftDiagonal streaks must run along (1,1)");
    assert!(axis_diff(&rdiag, 1, -1) < axis_diff(&rdiag, 1, 1), "rightDiagonal streaks must run along (1,-1)");

    // Grayscale document works and invents no new grays.
    let mut gray = Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::F32, true));
    for y in 0..64 {
        for x in 0..64 {
            gray.write_pixel(x, y, &[if x < 32 { 0.25 } else { 0.75 }, 1.0]);
        }
    }
    let gout = render_with(&gray, Rect::new(0, 0, 64, 64), 12.0, 7.0, "rightDiagonal", 256);
    assert!(gout.iter().step_by(2).all(|&v| (v - 0.25).abs() < 1e-4 || (v - 0.75).abs() < 1e-4), "grayscale must invent no intermediate grays");

    // Extreme coordinate near i32::MAX saturates safely without overflow panic.
    let edge = Rect::new(i32::MAX - 16, 0, i32::MAX, 16);
    let mut far = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, true));
    far.fill_rect(edge, &[0.5, 0.25, 0.75, 1.0]);
    let fout = render_with(&far, edge, 12.0, 25.0, "horizontal", 256);
    assert!(fout.iter().all(|v| v.is_finite()));
}
