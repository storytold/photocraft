use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{FilterParams, GalleryEffect, GalleryFilter, apply_tiled};

/// Stained Glass over a flat `side` x `side` picture, as RGBA samples.
fn glass(px: [f32; 4], side: i32, light: f32) -> Vec<f32> {
    let b = Rect::new(0, 0, side, side);
    let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, true));
    s.write_region(b, &px.repeat((side * side) as usize));
    let mut e = GalleryEffect::new(GalleryFilter::StainedGlass);
    e.set("lightIntensity", light);
    apply_tiled(&s, &FilterParams::FilterGallery { effects: vec![e] }, b, b, None, 64, Some(b)).read_region(b)
}

/// The largest brightening of the first channel over an unlit result, in a 16 px square at `(x0, y0)`.
fn gain(lit: &[f32], unlit: &[f32], side: i32, x0: i32, y0: i32) -> f32 {
    let mut best = 0.0f32;
    for y in y0..y0 + 16 {
        for x in x0..x0 + 16 {
            let i = (y * side + x) as usize * 4;
            best = best.max(lit[i] - unlit[i]);
        }
    }
    best
}

#[test]
fn light_is_added_round_the_middle_and_stops_before_the_edges() {
    for side in [128, 256] {
        let mid = side / 2 - 8;
        // Black stays black under a multiplied light, so this needs an added one.
        for v in [0.0, 0.5] {
            let px = [v, v, v, 0.5];
            let (dark, lit) = (glass(px, side, 0.0), glass(px, side, 3.0));
            assert!(gain(&lit, &dark, side, mid, mid) > 60.0 / 255.0, "middle of {side} at {v}");
            for (x, y) in [(0, 0), (side - 16, 0), (0, side - 16), (side - 16, side - 16)] {
                assert_eq!(gain(&lit, &dark, side, x, y), 0.0, "corner ({x}, {y}) of {side} at {v}");
            }
            assert!(lit.chunks(4).zip(dark.chunks(4)).all(|(a, b)| a[3] == b[3]), "transparency changed");
            // Where the unlit gray is already the black foreground, it is a border and stays one.
            assert!(v == 0.0 || lit.chunks(4).zip(dark.chunks(4)).all(|(a, b)| b[0] > 0.0 || a[0] == 0.0), "border lit");
        }
    }
}

#[test]
fn full_light_turns_a_colour_white() {
    let lit = glass([50.0 / 255.0, 200.0 / 255.0, 50.0 / 255.0, 1.0], 128, 10.0);
    assert!(lit.chunks(4).any(|p| p[..3].iter().all(|v| *v > 0.99)), "nothing turned white");
}
