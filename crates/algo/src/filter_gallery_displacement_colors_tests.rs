//! Glass and Ocean Ripple displace colours without interpolating across edges (#28724).

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{FilterParams, GalleryEffect, GalleryFilter, apply_tiled};

const BOUNDS: Rect = Rect::new(0, 0, 64, 48);

fn displace(source: &Surface, effect: GalleryEffect, tile: i32) -> Vec<f32> {
    let params = FilterParams::FilterGallery { effects: vec![effect] };
    apply_tiled(source, &params, BOUNDS, BOUNDS, None, tile, Some(BOUNDS)).read_region(BOUNDS)
}

#[test]
fn glass_and_ocean_ripple_keep_the_source_palette_and_destination_alpha() {
    let palette = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    let mut source = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::U8, true));
    for y in 0..BOUNDS.y1 {
        for x in 0..BOUNDS.x1 {
            let [r, g, b] = palette[((x / 8 + y / 8) % 3) as usize];
            source.write_pixel(x, y, &[r, g, b, (x % 3) as f32 * 0.5]);
        }
    }
    let input = source.read_region(BOUNDS);
    let check = |effect: GalleryEffect| {
        let out = displace(&source, effect.clone(), 128);
        assert!(out != input, "no movement for {effect:?}");
        for (src, dst) in input.as_chunks::<4>().0.iter().zip(out.as_chunks::<4>().0) {
            assert_eq!(dst[3], src[3], "alpha for {effect:?}");
            assert!(palette.contains(&[dst[0], dst[1], dst[2]]), "mixed {dst:?} for {effect:?}");
        }
    };
    for texture in ["frosted", "blocks", "canvas", "tinyLens"] {
        let mut glass = GalleryEffect::new(GalleryFilter::Glass);
        assert!(glass.set_choice("texture", texture));
        check(glass);
    }
    for (field, value) in [("distortion", 20.0), ("smoothness", 1.0), ("smoothness", 15.0), ("scaling", 50.0), ("scaling", 200.0), ("invert", 1.0)] {
        let mut glass = GalleryEffect::new(GalleryFilter::Glass);
        glass.set(field, value);
        check(glass);
    }
    check(GalleryEffect::new(GalleryFilter::OceanRipple));
    for (field, value) in [("rippleSize", 1.0), ("rippleSize", 15.0), ("rippleMagnitude", 20.0)] {
        let mut ripple = GalleryEffect::new(GalleryFilter::OceanRipple);
        ripple.set(field, value);
        check(ripple);
    }
}

#[test]
fn a_small_shift_moves_black_and_white_pixels_without_gray_or_tile_seams() {
    let mut source = Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::U8, false));
    for y in 0..BOUNDS.y1 {
        for x in 0..BOUNDS.x1 {
            source.write_pixel(x, y, &[((x / 4 + y / 4) % 2) as f32]);
        }
    }
    let input = source.read_region(BOUNDS);
    for (filter, field) in [(GalleryFilter::Glass, "distortion"), (GalleryFilter::OceanRipple, "rippleMagnitude")] {
        let mut effect = GalleryEffect::new(filter);
        effect.set(field, 0.0);
        assert!(displace(&source, effect.clone(), 128) == input);
        effect.set(field, 1.0);
        let out = displace(&source, effect.clone(), 128);
        assert!(out != input, "{field} 1 must still move pixels");
        assert!(out.iter().all(|&v| v == 0.0 || v == 1.0), "{field} mixed black and white");
        assert!(out == displace(&source, effect, 19), "{field} depends on tile size");
    }
}
