//! #30697: Remove Distortion scales the middle of the picture as measured and leaves its corners in place.

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use super::{LensCorrection, LensMap, auto_scale, correct, generic_profile};

const FRAME: Rect = Rect { x0: 0, y0: 0, x1: 800, y1: 600 };

fn slider(distortion: f64) -> LensCorrection {
    LensCorrection { distortion, ..Default::default() }
}

#[test]
fn a_centred_square_gets_the_measured_height() {
    let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::U8, false));
    s.fill_rect(FRAME, &[1.0, 1.0, 1.0]);
    s.fill_rect(Rect::new(300, 200, 500, 400), &[1.0, 0.0, 0.0]);
    for (distortion, want) in [(0.0, 200), (50.0, 134), (100.0, 101), (-50.0, 354), (-100.0, 584)] {
        let out = correct(&s, FRAME, &slider(distortion));
        let height = (0..FRAME.y1).filter(|&y| out.pixel(400, y)[0] > 0.5 && out.pixel(400, y)[1] < 0.5).count() as i32;
        assert!((height - want).abs() <= 2, "{distortion}: {height}, not {want}");
    }
}

#[test]
fn the_corners_stay_at_every_value() {
    for distortion in [-100.0, -50.0, 20.0, 50.0, 100.0] {
        let map = LensMap::new(&slider(distortion), FRAME);
        for (x, y) in [(0.0, 0.0), (800.0, 0.0), (0.0, 600.0), (800.0, 600.0)] {
            let p = map.sample(x, y).unwrap().p;
            assert!((p[0] - x).abs() < 1e-6 && (p[1] - y).abs() < 1e-6, "{distortion}: ({x}, {y}) reads {p:?}");
        }
    }
}

/// The lowest alpha in a grey picture of the size of `frame` after `lc`.
fn lowest_alpha(frame: Rect, lc: &LensCorrection) -> f32 {
    let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::U8, false));
    s.fill_rect(frame, &[0.5, 0.5, 0.5]);
    correct(&s, frame, lc).read_region(frame).as_chunks::<4>().0.iter().map(|px| px[3]).fold(1.0f32, f32::min)
}

#[test]
fn auto_scale_leaves_no_uncovered_edge() {
    let frame = Rect::new(0, 0, 200, 150);
    let lc = slider(50.0);
    assert!(lowest_alpha(frame, &lc) < 0.01, "without it the sides are uncovered");
    assert!(lowest_alpha(frame, &LensCorrection { scale: auto_scale(&lc, frame, ColorMode::Rgb), ..lc.clone() }) > 0.998);
}

/// Scaled down to 50 %, the border of this picture samples inside it again, but a ring within does not.
#[test]
fn auto_scale_covers_the_inside_too() {
    let frame = Rect::new(0, 0, 200, 200);
    let lc = LensCorrection { scale: 50.0, angle: 30.0, ..slider(46.0) };
    assert!(lowest_alpha(frame, &LensCorrection { scale: auto_scale(&lc, frame, ColorMode::Rgb), ..lc.clone() }) > 0.998);
}

/// At 0 the slider adds nothing to a lens profile.
#[test]
fn a_profile_alone_keeps_its_own_curve() {
    let profile = generic_profile(16.0);
    let map = LensMap::new(&LensCorrection { profile: Some(profile.clone()), ..Default::default() }, FRAME);
    for distance in [100.0, 300.0, 500.0] {
        let r2: f64 = (distance / 500.0f64).powi(2);
        let p = map.sample(400.0 + distance * 0.8, 300.0 + distance * 0.6).unwrap().p;
        let want = 400.0 + distance * 0.8 * (1.0 + profile.k1 * r2 + profile.k2 * r2 * r2);
        assert!((p[0] - want).abs() < 1e-6, "{distance} px: {p:?}, not {want}");
    }
}
