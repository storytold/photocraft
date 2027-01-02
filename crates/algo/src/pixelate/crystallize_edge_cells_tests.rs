use super::*;
use photocraft_color::ColorMode;
use std::collections::HashSet;

/// Flat grey, flat orange and a ramp above a black and white strip.
fn picture(bounds: Rect) -> Image {
    let mut image = Image::new(bounds, 3);
    for (i, pixel) in image.data.as_chunks_mut::<3>().0.iter_mut().enumerate() {
        let (x, y) = xy(bounds, i);
        let rgb = match (x, y) {
            (..100, 100..) => [0.0; 3],
            (_, 100..) => [1.0; 3],
            (..64, _) => [0.5; 3],
            (..128, _) => [1.0, 0.5, 0.0],
            _ => [(x - 128) as f32 / 71.0; 3],
        };
        *pixel = rgb;
    }
    image
}

/// Allow f32 rounding when checking that all channels share one blend weight.
fn lies_between(pixel: [f32; 3], a: [f32; 3], b: [f32; 3]) -> bool {
    let channel = |c: usize| (b[c] - a[c]).abs();
    let strongest = (0..3).max_by(|&i, &j| channel(i).total_cmp(&channel(j))).unwrap();
    let t = ((pixel[strongest] - a[strongest]) / (b[strongest] - a[strongest])).clamp(0.0, 1.0);
    (0..3).all(|c| (pixel[c] - (a[c] * (1.0 - t) + b[c] * t)).abs() <= 4.0 * f32::EPSILON)
}

/// True when pixel `(x, y)` has the same colour as every in-bounds 4-neighbour (i.e. lies inside a
/// cell, away from anti-aliased borders).
fn is_interior(result: &[f32], w: usize, h: usize, x: usize, y: usize) -> bool {
    let at = |xx: usize, yy: usize| &result[(yy * w + xx) * 3..(yy * w + xx + 1) * 3];
    let p = at(x, y);
    let same = |q: &[f32]| p.iter().zip(q).all(|(a, b)| a.to_bits() == b.to_bits());
    (x == 0 || same(at(x - 1, y))) && (x + 1 == w || same(at(x + 1, y))) && (y == 0 || same(at(x, y - 1))) && (y + 1 == h || same(at(x, y + 1)))
}

#[test]
fn cells_at_the_image_edge_only_use_source_colours() {
    let bounds = Rect::new(0, 0, 200, 120);
    let (w, h) = (bounds.width() as usize, bounds.height() as usize);
    let ctx = Ctx { bounds, mode: ColorMode::Rgb, alpha: false };
    let src = picture(bounds);
    let source: HashSet<_> = src.data.as_chunks::<3>().0.iter().map(|p| p.map(f32::to_bits)).collect();
    let source_colours: Vec<_> = source.iter().map(|p| p.map(f32::from_bits)).collect();
    for cell in [20.0, 50.0, 300.0] {
        for seed in 0..8 {
            for result in [crystallize(&src, bounds, &ctx, cell, seed), crystallize_direct(&src, bounds, &ctx, cell, seed)] {
                let mut interior = 0usize;
                let pixels = result.as_chunks::<3>().0;
                for y in 0..h {
                    for x in 0..w {
                        let p = pixels[y * w + x];
                        let is_source = source.contains(&p.map(f32::to_bits));
                        if is_interior(&result, w, h, x, y) {
                            interior += 1;
                            assert!(is_source, "cell {cell}, seed {seed} at ({x}, {y})");
                        } else if !is_source {
                            let is_blend = source_colours.iter().enumerate().any(|(i, &a)| source_colours[i + 1..].iter().any(|&b| lies_between(p, a, b)));
                            assert!(is_blend, "cell {cell}, seed {seed} at ({x}, {y}): {p:?} is outside every source colour pair");
                        }
                    }
                }
                assert!(interior > w * h / 2, "cell {cell}, seed {seed}: expected cell interiors");
            }
        }
    }
}
