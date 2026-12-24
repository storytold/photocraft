//! #17533: Darker / Lighter Color compare whole levels in an 8-bit RGB document only. Indexed and
//! Multichannel documents keep their layers in RGB surfaces too, and keep the unrounded compare, as
//! the document render does.

use photocraft_color::{ColorMode, PixelFormat};
use photocraft_raster::Surface;

use super::{BlendMode, FillMode, GradientShape, Rect, in_document_mode, paint_gradient};

/// A flat (79, 140, 201) Lighter Color gradient over opaque grey 128: one whole level apart, equal
/// once rounded. Returns the painted pixel.
fn lighter_over_grey(mode: Option<ColorMode>) -> Vec<f32> {
    lighter_over_grey_with([79.0, 140.0, 201.0], mode)
}

/// A flat Lighter Color gradient of `levels` (0..=255, may be fractional) over opaque grey 128.
fn lighter_over_grey_with(levels: [f32; 3], mode: Option<ColorMode>) -> Vec<f32> {
    let mut surface = Surface::new(PixelFormat::RGBA8);
    let grey = 128.0 / 255.0;
    surface.fill_rect(Rect::new(0, 0, 4, 1), &[grey, grey, grey, 1.0]);
    let c = [levels[0] / 255.0, levels[1] / 255.0, levels[2] / 255.0, 1.0];
    in_document_mode(mode, || {
        paint_gradient(
            &mut surface,
            Rect::new(0, 0, 4, 1),
            (0.0, 0.0),
            (4.0, 0.0),
            GradientShape::Linear,
            &[(0.0, c), (1.0, c)],
            false,
            1.0,
            FillMode::Blend(BlendMode::LighterColor),
            false,
            None,
            false,
        );
    });
    surface.pixel(1, 0)
}

#[test]
fn only_an_rgb_document_compares_whole_levels() {
    let grey = 128.0 / 255.0;
    for mode in [None, Some(ColorMode::Rgb)] {
        let p = lighter_over_grey(mode);
        assert!((p[0] - grey).abs() < 0.5 / 255.0, "{mode:?}: the tie keeps the base, got {p:?}");
    }
    for mode in [ColorMode::Indexed, ColorMode::Multichannel] {
        let p = lighter_over_grey(Some(mode));
        assert!((p[0] - 79.0 / 255.0).abs() < 0.5 / 255.0, "{mode:?}: the unrounded compare takes the source, got {p:?}");
    }
}

#[test]
fn a_fractional_gradient_colour_compares_as_the_bytes_it_writes() {
    // (79.4, 140.4, 201.4) writes (79, 140, 201): a tie with grey 128, so the base stays. Its
    // unrounded luminosity (128.8) would round to 129 and take the source (#24444 review: the
    // #17533 switch columns moved).
    let p = lighter_over_grey_with([79.4, 140.4, 201.4], Some(ColorMode::Rgb));
    assert!((p[0] - 128.0 / 255.0).abs() < 0.5 / 255.0, "the tie keeps the base, got {p:?}");
}
