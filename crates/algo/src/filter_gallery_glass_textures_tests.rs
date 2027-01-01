//! Read the Glass textures back from where they sample the image (#28702).
use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{FilterParams, GalleryEffect, GalleryFilter, apply_tiled};

const SIDE: usize = 192;
const AREA: Rect = Rect::new(0, 0, SIDE as i32, SIDE as i32);

fn render(s: &Surface, kind: &str, tile: i32) -> Vec<f32> {
    let mut e = GalleryEffect::new(GalleryFilter::Glass);
    assert!(e.set_choice("texture", kind));
    apply_tiled(s, &FilterParams::FilterGallery { effects: vec![e] }, AREA, AREA, None, tile, Some(AREA)).read_region(AREA)
}

fn shifts(kind: &str) -> Vec<[f32; 2]> {
    let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, true));
    for y in 0..SIDE {
        for x in 0..SIDE {
            s.write_pixel(x as i32, y as i32, &[x as f32 / 256.0, y as f32 / 256.0, 0.5, if x % 2 == 0 { 0.25 } else { 0.75 }]);
        }
    }
    let out = render(&s, kind, 192);
    out.as_chunks::<4>()
        .0
        .iter()
        .enumerate()
        .map(|(i, p)| {
            assert_eq!(p[3], if i % 2 == 0 { 0.25 } else { 0.75 });
            [p[0] * 256.0 - (i % SIDE) as f32, p[1] * 256.0 - (i / SIDE) as f32]
        })
        .collect()
}

// Interior only, so clipping at the canvas cannot manufacture a pattern.
fn agreement(p: &[[f32; 2]], offset: usize) -> f32 {
    let (mut both, mut energy) = (0.0, 0.0);
    for y in 32..112 {
        for x in 32..112 {
            let i = y * SIDE + x;
            for (a, b) in p[i].into_iter().zip(p[i + offset]) {
                both += a * b;
                energy += a * a;
            }
        }
    }
    both / energy
}

#[test]
fn round_lenses_repeat_in_both_directions() {
    let p = shifts("tinyLens");
    assert!(agreement(&p, 22) > 0.98 && agreement(&p, 22 * SIDE) > 0.98);
    assert!(agreement(&p, 12) < 0.6);
    // Opposite sides bend towards the centre. The corners between lenses lie outside the disc.
    let at = |x: usize, y: usize| p[(66 + y) * SIDE + 66 + x];
    assert!(at(5, 11)[0] > 2.0 && at(17, 11)[0] < -2.0);
    assert!(at(11, 5)[1] > 2.0 && at(11, 17)[1] < -2.0);
    assert!(at(1, 1).iter().all(|v| v.abs() < 0.1));
}

#[test]
fn glass_canvas_is_irregular_on_both_axes() {
    let p = shifts("canvas");
    for d in 6..48 {
        assert!(agreement(&p, d) < 0.3 && agreement(&p, d * SIDE) < 0.3, "{d}");
    }
}

#[test]
fn wide_blocks_have_straight_bands_instead_of_small_repeating_tiles() {
    let p = shifts("blocks");
    for stride in [1, SIDE] {
        assert!(agreement(&p, 18 * stride) < 0.6);
        let k = usize::from(stride == SIDE);
        let bands: Vec<_> = (32..160).map(|a| (32..160).filter(|b| p[a * stride + b * (SIDE / stride)][k].abs() > 5.0).count()).collect();
        assert!(bands.iter().any(|&v| v > 80));
        assert!(bands.windows(19).any(|s| s.iter().all(|&v| v < 32)));
    }
}

#[test]
fn grayscale_textures_match_across_tile_sizes() {
    for vertical in [false, true] {
        let mut s = Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::U8, false));
        for i in 0..SIDE as i32 {
            let stripe = if vertical { Rect::new(0, i, AREA.x1, i + 1) } else { Rect::new(i, 0, i + 1, AREA.y1) };
            s.fill_rect(stripe, &[i as f32 / SIDE as f32]);
        }
        let input = s.read_region(AREA);
        for kind in ["blocks", "tinyLens", "canvas"] {
            let out = render(&s, kind, SIDE as i32);
            assert_ne!(out, input, "{kind}, vertical ramp: {vertical}");
            assert_eq!(out, render(&s, kind, 39), "{kind}, vertical ramp: {vertical}");
        }
    }
}
