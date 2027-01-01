//! Spatter moves colours between pixels without moving their alpha (#28567).

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{FilterParams, GalleryEffect, GalleryFilter, apply_tiled};

fn spatter(source: &Surface, bounds: Rect, radius: f32, smoothness: f32, tile: i32) -> Vec<f32> {
    let mut effect = GalleryEffect::new(GalleryFilter::Spatter);
    effect.set("sprayRadius", radius);
    effect.set("smoothness", smoothness);
    let params = FilterParams::FilterGallery { effects: vec![effect] };
    apply_tiled(source, &params, bounds, bounds, None, tile, Some(bounds)).read_region(bounds)
}

#[test]
fn spatter_keeps_whole_colours_and_destination_alpha_across_tiles() {
    let b = Rect::new(-11, 7, 85, 71);
    let mut source = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::U8, true));
    for y in b.y0..b.y1 {
        for x in b.x0..b.x1 {
            let red = ((x.div_euclid(8) + y / 8) & 1) as f32;
            let alpha = [0.0, 0.5, 1.0][x.rem_euclid(3) as usize];
            source.write_pixel(x, y, &[red, 0.0, 1.0 - red, alpha]);
        }
    }
    let input = source.read_region(b);
    for (radius, smooth) in [(1.0, 5.0), (10.0, 5.0), (25.0, 5.0), (10.0, 1.0), (10.0, 15.0)] {
        let out = spatter(&source, b, radius, smooth, 256);
        assert!(out != input, "no movement at {radius}/{smooth}");
        for (src, dst) in input.as_chunks::<4>().0.iter().zip(out.as_chunks::<4>().0) {
            assert_eq!(dst[3], src[3], "alpha at {radius}/{smooth}");
            assert!(matches!(dst[..3], [1.0, 0.0, 0.0] | [0.0, 0.0, 1.0]), "mixed {dst:?} at {radius}/{smooth}");
        }
        assert!(out == spatter(&source, b, radius, smooth, 17), "tile seam at {radius}/{smooth}");
    }
}

#[test]
fn radius_one_moves_gray_by_at_most_one_column_and_zero_leaves_it_alone() {
    let b = Rect::new(0, 0, 128, 48);
    let mut source = Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::U8, false));
    for x in 0..b.x1 {
        source.fill_rect(Rect::new(x, 0, x + 1, b.y1), &[x as f32 / 128.0]);
    }
    let input = source.read_region(b);
    assert!(spatter(&source, b, 0.0, 5.0, 32) == input);
    let out = spatter(&source, b, 1.0, 5.0, 32);
    assert!(out != input);
    for (x, pixel) in out.iter().enumerate() {
        let col = x % 128;
        assert!(input[col.saturating_sub(1)..=(col + 1).min(127)].contains(pixel), "column {col} received {pixel}");
    }
}
