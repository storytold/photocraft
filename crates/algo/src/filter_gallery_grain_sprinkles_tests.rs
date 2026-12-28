use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{FilterParams, GalleryEffect, GalleryFilter, apply_tiled};

const INK: [f32; 4] = [1.0, 0.0, 0.0, 1.0];
const PAPER: [f32; 4] = [1.0, 0.9, 0.6, 1.0];
const FLAT: [f32; 4] = [0.1, 0.1, 0.1, 1.0];

/// Applies Sprinkles to a flat dark area and returns the share of background-colored pixels.
fn sprinkled_share(intensity: f32) -> f32 {
    let b = Rect::new(0, 0, 128, 128);
    let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, true));
    for y in 0..128 {
        for x in 0..128 {
            s.write_pixel(x, y, &FLAT);
        }
    }
    let mut e = GalleryEffect::new(GalleryFilter::Grain);
    assert!(e.set_choice("grainType", "sprinkles"));
    e.set("intensity", intensity);
    e.foreground = INK;
    e.background = PAPER;
    let fp = FilterParams::FilterGallery { effects: vec![e] };
    let out = apply_tiled(&s, &fp, b, b, None, 256, Some(b)).read_region(b);

    let is = |p: &[f32], c: [f32; 4]| p.iter().zip(c).all(|(a, b)| (a - b).abs() < 1e-5);
    let mut dots = 0;
    for p in out.as_chunks::<4>().0 {
        if is(p, PAPER) {
            dots += 1;
        } else {
            assert!(is(p, FLAT), "a pixel is neither a dot nor unchanged: {p:?}");
        }
    }
    dots as f32 / (128.0 * 128.0)
}

#[test]
fn sprinkles_share_follows_intensity() {
    assert_eq!(sprinkled_share(0.0), 0.0);
    let mut last = 0.0;
    for intensity in [10.0, 40.0, 70.0, 100.0] {
        let share = sprinkled_share(intensity);
        assert!((share - intensity / 100.0).abs() < 0.03, "intensity {intensity}: {share}");
        assert!(share >= last, "intensity {intensity} gives fewer dots: {share} < {last}");
        last = share;
    }
}
