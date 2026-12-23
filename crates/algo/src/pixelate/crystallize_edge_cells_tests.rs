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

fn colour(pixel: &[f32]) -> Vec<u32> {
    pixel.iter().map(|v| v.to_bits()).collect()
}

#[test]
fn cells_at_the_image_edge_only_use_source_colours() {
    let bounds = Rect::new(0, 0, 200, 120);
    let ctx = Ctx { bounds, mode: ColorMode::Rgb, alpha: false };
    let src = picture(bounds);
    let source: HashSet<_> = src.data.as_chunks::<3>().0.iter().map(|p| colour(p)).collect();
    for cell in [50.0, 300.0] {
        for seed in 0..8 {
            for result in [crystallize(&src, bounds, &ctx, cell, seed), crystallize_direct(&src, bounds, &ctx, cell, seed)] {
                assert!(result.as_chunks::<3>().0.iter().all(|p| source.contains(&colour(p))), "cell {cell}, seed {seed}");
            }
        }
    }
}
