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
