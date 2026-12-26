//! Angled Strokes: clean flat areas and gradients with strokes at the edges (#28533), and Direction Balance (#28535).

use photocraft_color::PixelFormat;
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{FilterParams, GalleryEffect, GalleryFilter, apply_tiled};

const SIDE: i32 = 128;
const BOUNDS: Rect = Rect::new(0, 0, SIDE, SIDE);

/// A picture with an alpha of 0.6, after Angled Strokes with the values that differ from the defaults, from 0 to 255.
fn painted(color: impl Fn(i32, i32) -> [u8; 3], settings: &[(&str, f32)], tile: i32) -> Vec<[f32; 4]> {
    let mut s = Surface::new(PixelFormat::RGBA8);
    for y in 0..SIDE {
        for x in 0..SIDE {
            let [r, g, b] = color(x, y).map(|v| f32::from(v) / 255.0);
            s.write_pixel(x, y, &[r, g, b, 0.6]);
        }
    }
    let mut e = GalleryEffect::new(GalleryFilter::AngledStrokes);
    for (key, value) in settings {
        e.set(key, *value);
    }
    let out = apply_tiled(&s, &FilterParams::FilterGallery { effects: vec![e] }, BOUNDS, BOUNDS, None, tile, Some(BOUNDS)).read_region(BOUNDS);
    let out: Vec<_> = out.as_chunks::<4>().0.iter().map(|p| p.map(|v| (v * 255.0).round())).collect();
    assert!(out.iter().all(|p| p[3] == 153.0), "the transparency stays");
    out
}

fn at(pixels: &[[f32; 4]], x: i32, y: i32) -> [f32; 3] {
    let [r, g, b, _] = pixels[(y * SIDE + x) as usize];
    [r, g, b]
}

fn checker(x: i32, y: i32) -> [u8; 3] {
    [if (x / 8 + y / 8) % 2 == 0 { 0 } else { 255 }; 3]
}

/// A blue square of 48 px on red. Both are dark.
fn square(x: i32, y: i32) -> [u8; 3] {
    if (40..88).contains(&x) && (40..88).contains(&y) { [50, 50, 200] } else { [200, 50, 50] }
}

/// The same in light colours.
fn light_square(x: i32, y: i32) -> [u8; 3] {
    square(x, y).map(|v| if v == 50 { 170 } else { 255 })
}

/// The mean difference between pixels 4 px apart along the diagonal down to the right and along the one up to the right.
fn along_diagonals(pixels: &[[f32; 4]]) -> [f32; 2] {
    [1, -1].map(|dy| {
        let steps = (8..SIDE - 8).flat_map(|y| (8..SIDE - 8).map(move |x| (at(pixels, x, y)[0] - at(pixels, x + 4, y + 4 * dy)[0]).abs()));
        steps.sum::<f32>() / ((SIDE - 16) * (SIDE - 16)) as f32
    })
}

#[test]
fn flat_areas_and_gradients_stay_clean() {
    for settings in [vec![], vec![("sharpness", 10.0)], vec![("strokeLength", 3.0)], vec![("strokeLength", 50.0)]] {
        let pixels = painted(square, &settings, 64);
        assert_eq!(at(&pixels, 64, 64), [50.0, 50.0, 200.0], "{settings:?}");
        assert_eq!(at(&pixels, 4, 64), [200.0, 50.0, 50.0], "{settings:?}");
        let ramp = painted(|x, _| [2 * x as u8; 3], &settings, 64);
        for y in 0..SIDE {
            for x in 28..SIDE - 28 {
                assert!((at(&ramp, x, y)[0] - (2 * x) as f32).abs() <= 2.0, "{settings:?} at {x}, {y}");
            }
        }
    }
}

#[test]
fn borders_stay_straight_and_corners_are_cut() {
    let pixels = painted(square, &[], 64);
    // Between the corners every row looks the same, and only the sharpening touches the border.
    for x in 30..98 {
        assert!((52..76).all(|y| at(&pixels, x, y) == at(&pixels, x, 64)), "column {x}");
        assert!((x - 40).abs() < 4 || (x - 88).abs() < 4 || at(&pixels, x, 64).map(|v| v as u8) == square(x, 64), "column {x}");
    }
    let blue = |pixels: &[[f32; 4]], x, y| at(pixels, x, y)[2] > at(pixels, x, y)[0];
    // Dark strokes go down to the right and cut the corners that they cross, light ones the other two.
    let light = painted(light_square, &[], 64);
    for (x, y, dark_cuts) in [(40, 40, false), (87, 87, false), (87, 40, true), (40, 87, true)] {
        assert_eq!([blue(&pixels, x, y), blue(&light, x, y)], [!dark_cuts, dark_cuts], "the corner {x}, {y}");
    }
    let cut = |length: f32| {
        let pixels = painted(square, &[("strokeLength", length)], 64);
        (40..88).flat_map(|y| (40..88).map(move |x| (x, y))).filter(|&(x, y)| !blue(&pixels, x, y)).count()
    };
    let cuts = [3.0, 15.0, 50.0].map(cut);
    assert!(cuts[0] > 0 && cuts.is_sorted_by(|a, b| 4 * a < *b), "longer strokes cut more: {cuts:?}");
}

/// Not measured. Before, strokes carried the colour of a thin line along, so it could be seen.
#[test]
fn a_thin_line_stays_visible() {
    for width in [1, 3, 7] {
        for (ink, paper) in [(0u8, 255u8), (255, 0)] {
            let line = |v: i32| if (60..60 + width).contains(&v) { [ink; 3] } else { [paper; 3] };
            let (flat, steep) = (painted(|_, y| line(y), &[], 64), painted(|x, _| line(x), &[], 64));
            for along in 0..SIDE {
                let [a, b] = [at(&flat, along, 60), at(&steep, 60, along)].map(|px| (px[0] - f32::from(paper)).abs());
                assert!(a > 128.0 && b > 128.0, "{width} px of {ink} on {paper}, at {along}: {a} and {b}");
            }
        }
    }
}

#[test]
fn only_the_lowest_direction_balance_paints_one_direction() {
    let [low, middle, high] = [0.0, 50.0, 100.0].map(|balance| painted(checker, &[("directionBalance", balance)], 64));
    let [down, up] = along_diagonals(&low);
    assert!(up > 2.0 * down, "one direction at 0: {down} and {up}");
    let [down, up] = along_diagonals(&middle);
    assert!((up - down).abs() < 0.2 * up, "both at 50: {down} and {up}");
    assert_eq!(high, middle, "black and white look the same at 100 as at 50");

    let gray = |x, y| square(x, y).map(|v| if v == 200 { 100 } else { 60 });
    let [middle, high] = [50.0, 100.0].map(|balance| painted(gray, &[("directionBalance", balance)], 64));
    assert_ne!(high, middle, "middle tones change their direction");
}

#[test]
fn the_strokes_do_not_depend_on_the_tiles() {
    for settings in [&[("strokeLength", 50.0)][..], &[("strokeLength", 15.0), ("directionBalance", 20.0)]] {
        assert_eq!(painted(checker, settings, 256), painted(checker, settings, 40), "{settings:?}");
    }
}
