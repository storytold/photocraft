//! A texture drawn below 100 % shows all of its pattern: several texels fall on each pixel, and
//! picking single ones loses fine grain and turns a halftone into moiré.

use photocraft_color::PixelFormat;
use photocraft_raster::Surface;

use crate::{BrushSettings, GrayTile, Pattern, StrokePoint, Texture, TipShape, render_stroke};

/// Mean paint inside a solid stroke textured with `tile` at `scale`.
fn mean_paint(tile: GrayTile, scale: f32, each_tip: bool) -> f32 {
    let brush = BrushSettings {
        size: 80.0,
        tip: TipShape::Round.into(),
        texture: Texture { enabled: true, pattern: Pattern::Tile(tile), scale, each_tip, ..Texture::default() },
        ..BrushSettings::default()
    };
    let mut surface = Surface::new(PixelFormat::RGBA32F);
    render_stroke(&mut surface, &brush, &[StrokePoint::new(60.0, 60.0, 1.0)], None, false, 1.0);
    let pixels = (40..80).flat_map(|y| (40..80).map(move |x| (x, y)));
    pixels.map(|(x, y)| surface.rgba(x, y)[3]).sum::<f32>() / 1600.0
}

#[test]
fn a_reduced_texture_keeps_the_ink_of_its_pattern() {
    // One dark line in every three: at a third of its size, single samples hit either every dark
    // line or none, depending only on where the lines start.
    let lines = |phase: u32| GrayTile::from_fn(48, 48, move |x, _| if (x + phase).is_multiple_of(3) { 0.0 } else { 1.0 });
    for each_tip in [false, true] {
        let full = mean_paint(lines(0), 1.0, each_tip);
        for scale in [0.8, 0.5, 1.0 / 3.0, 0.21, 0.05] {
            for phase in 0..3 {
                let got = mean_paint(lines(phase), scale, each_tip);
                assert!((got - full).abs() < 0.05, "scale {scale}, phase {phase}, each tip {each_tip}: {got}, at 100 % {full}");
            }
        }
    }
}

/// The averaging starts from nothing at 100 %, so scrubbing Scale past it has no jump.
#[test]
fn averaging_grows_smoothly_from_the_full_size_pattern() {
    let image = |scale| {
        let t = Texture { scale, ..Texture::default() };
        crate::pattern_cache::bitmap_pattern(&GrayTile::from_fn(16, 8, |x, y| ((x * 7 + y * 5) % 11) as f32 / 10.0), &t)
    };
    let gap = |scale| image(scale).data.iter().zip(&image(1.0).data).map(|(a, b)| (a - b).abs()).fold(0.0f32, f32::max);
    assert!(gap(2.0) == 0.0 && gap(0.999) < 0.01 && gap(0.5) > gap(0.999), "{} {} {}", gap(2.0), gap(0.999), gap(0.5));
}
