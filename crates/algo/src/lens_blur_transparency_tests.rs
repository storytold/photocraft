//! #30687: Lens Blur mixes transparent pixels in as white.

use super::lens_blur_radius_tests::{CANVAS, lens};
use super::*;
use photocraft_color::{ColorMode, PixelFormat, SampleType};

fn blurred(alpha: bool, fill: impl Fn(&mut Surface)) -> Surface {
    let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::U8, alpha));
    fill(&mut s);
    apply_in(&s, &lens(15.0), CANVAS, CANVAS, None, CANVAS)
}

#[test]
fn the_edge_of_a_red_block_gets_the_measured_fringe() {
    let out = blurred(true, |s| s.fill_rect(Rect::new(50, 0, 150, 100), &[1.0, 0.0, 0.0, 1.0]));
    // Green and blue, and alpha, at a distance from the block's first column.
    let measured = [(-8, 255, 1), (-6, 242, 19), (-4, 199, 55), (-2, 157, 96), (0, 117, 137), (2, 76, 178), (4, 35, 219), (6, 7, 247), (8, 0, 255)];
    for (dx, other, alpha) in measured {
        let px = out.pixel(50 + dx, 50).iter().map(|v| (v * 255.0).round() as i32).collect::<Vec<_>>();
        assert_eq!(px[0], 255, "{dx}: {px:?}");
        for (got, want) in [(px[1], other), (px[2], other), (px[3], alpha)] {
            assert!((got - want).abs() <= 8, "{dx}: {px:?} instead of {other} with alpha {alpha}");
        }
    }
    assert_eq!(out.pixel(20, 50), [0.0; 4], "an empty area stays empty");
}

/// Only what is fully transparent counts as white. A soft brush stroke would turn pale otherwise.
#[test]
fn a_partly_transparent_colour_stays() {
    let half = [1.0, 0.0, 0.0, 128.0 / 255.0];
    let layer = |s: &mut Surface| s.fill_rect(CANVAS, &half);
    let out = blurred(true, layer);
    assert_eq!(out.pixel(100, 50), half, "all of one colour and opacity");
    let mut soft = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, true));
    for x in CANVAS.x0..CANVAS.x1 {
        soft.fill_rect(Rect::new(x, CANVAS.y0, x + 1, CANVAS.y1), &[1.0, 0.0, 0.0, ((x + 1) as f32 / 100.0).min(1.0)]);
    }
    for radius in [0.0, 3.0] {
        assert!(apply_in(&soft, &lens(radius), CANVAS, CANVAS, None, CANVAS) == soft, "radius {radius} changes nothing");
    }
    // In focus, beside something opaque that is not.
    let mut params = lens(30.0);
    if let FilterParams::LensBlur { depth, focal_distance, .. } = &mut params {
        (*depth, *focal_distance) = (DepthSource::Transparency, 128.0);
    }
    let mut two = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::U8, true));
    layer(&mut two);
    two.fill_rect(Rect::new(100, 0, 200, 100), &[0.0, 0.0, 1.0, 1.0]);
    let out = apply_in(&two, &params, CANVAS, CANVAS, None, CANVAS);
    assert!((0..100).all(|x| out.pixel(x, 50) == half) && out.pixel(101, 50) != two.pixel(101, 50), "the focal plane stays sharp");
}

#[test]
fn an_opaque_layer_blurs_as_one_without_transparency() {
    let picture = |s: &mut Surface| {
        let colour = |c: [f32; 3]| if s.format().alpha { [c[0], c[1], c[2], 1.0].to_vec() } else { c.to_vec() };
        let (blue, orange) = (colour([0.1, 0.2, 0.9]), colour([1.0, 0.6, 0.0]));
        s.fill_rect(CANVAS, &blue);
        s.fill_rect(Rect::new(80, 30, 130, 70), &orange);
    };
    let (with, without) = (blurred(true, picture), blurred(false, picture));
    for x in 60..150 {
        assert_eq!(with.pixel(x, 50)[..3], without.pixel(x, 50)[..], "at {x}");
    }
}
