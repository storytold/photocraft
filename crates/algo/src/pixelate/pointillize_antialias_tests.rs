//! #31652: Touching Pointillize dot borders anti-alias smoothly over ~1 px for both small (< 32 px) and certified
//! (>= 32 px) cells, match across tile splits, keep dot interiors flat, and leave Crystallize unchanged.

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{FilterParams, apply, apply_tiled};

/// 200 x 120 split into Red / Blue quadrants so neighbouring dots meet along both horizontal and
/// vertical slanted boundaries without sharing a colour.
fn quadrants_surface() -> Surface {
    let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, true));
    s.fill_rect(Rect::new(0, 0, 100, 60), &[1.0, 0.0, 0.0, 1.0]);
    s.fill_rect(Rect::new(100, 0, 200, 60), &[0.0, 0.0, 1.0, 1.0]);
    s.fill_rect(Rect::new(0, 60, 100, 120), &[0.0, 0.0, 1.0, 1.0]);
    s.fill_rect(Rect::new(100, 60, 200, 120), &[1.0, 0.0, 0.0, 1.0]);
    s
}

fn is_red(c: [f32; 4]) -> bool {
    c[0] > 0.85 && c[1] < 0.1 && c[2] < 0.1
}

fn is_blue(c: [f32; 4]) -> bool {
    c[2] > 0.85 && c[1] < 0.1 && c[0] < 0.1
}

fn is_red_blue_mix(c: [f32; 4]) -> bool {
    c[1] < 0.1 && c[0] >= 0.08 && c[2] >= 0.08 && c[0] <= 0.92 && c[2] <= 0.92
}

fn count_scan_crossings(line: &[[f32; 4]]) -> (usize, usize) {
    let (mut crossings, mut mixed) = (0usize, 0usize);
    let mut i = 1usize;
    while i + 2 < line.len() {
        let a = line[i - 1];
        let b = line[i];
        if (is_red(a) && is_blue(b)) || (is_blue(a) && is_red(b)) {
            crossings += 1;
        } else if (is_red(a) || is_blue(a)) && is_red_blue_mix(b) {
            let want_blue = is_red(a);
            if let Some(d) = (1..=3).find(|&d| i + d < line.len() && if want_blue { is_blue(line[i + d]) } else { is_red(line[i + d]) }) {
                crossings += 1;
                mixed += 1;
                i += d + 1;
                continue;
            }
        }
        i += 1;
    }
    (crossings, mixed)
}

#[test]
fn touching_dot_borders_anti_alias_for_small_and_large_cells() {
    let s = quadrants_surface();
    let r = s.content_bounds();
    let bg = [0.0, 1.0, 0.0, 1.0];

    for cell_size in [12.0, 50.0] {
        let out = apply(&s, &FilterParams::Pointillize { cell_size, seed: 3, background: bg }, r, r, None);
        let px = out.read_region(r);
        let (w, h) = (r.width() as usize, r.height() as usize);
        let at = |x: usize, y: usize| -> [f32; 4] {
            let i = (y * w + x) * 4;
            [px[i], px[i + 1], px[i + 2], px[i + 3]]
        };

        let mut crossings = 0usize;
        let mut mixed_crossings = 0usize;
        for y in 0..h {
            let row: Vec<_> = (0..w).map(|x| at(x, y)).collect();
            let (c, m) = count_scan_crossings(&row);
            crossings += c;
            mixed_crossings += m;
        }
        for x in 0..w {
            let col: Vec<_> = (0..h).map(|y| at(x, y)).collect();
            let (c, m) = count_scan_crossings(&col);
            crossings += c;
            mixed_crossings += m;
        }
        assert!(crossings >= 20, "cell {cell_size}: expected Red/Blue crossings ({crossings})");
        assert!(mixed_crossings * 10 >= crossings * 9, "cell {cell_size}: expected >=90% mixed crossings, got {mixed_crossings}/{crossings}");

        // Tiled execution matches single-pass output bit for bit.
        let tiled = apply_tiled(&s, &FilterParams::Pointillize { cell_size, seed: 3, background: bg }, r, r, None, 17, None);
        let a: Vec<u32> = px.iter().map(|v| v.to_bits()).collect();
        let b: Vec<u32> = tiled.read_region(r).into_iter().map(f32::to_bits).collect();
        assert_eq!(a, b, "cell {cell_size}: tile split changed pixels");
    }
}
