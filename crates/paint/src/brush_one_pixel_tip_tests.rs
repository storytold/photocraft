//! A 1 px computed tip paints a 1 x 1 px square, shared out by area (#31954). The expected alphas
//! are 255 minus the values measured in the reference, black on white in a 16-bit document.
use crate::{BrushSettings, Control, StrokePoint, render_stroke};
use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_raster::Surface;

fn brush(size: f32, hardness: f32) -> BrushSettings {
    BrushSettings { size, hardness, spacing: 0.25, pressure_size: false, ..Default::default() }
}

/// The alpha (0 to 255) of the pixels 8..13 in x and y after a stroke through `points`.
fn alphas(b: &BrushSettings, points: &[(f64, f64)]) -> Vec<Vec<f32>> {
    let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, true));
    let points: Vec<_> = points.iter().map(|&(x, y)| StrokePoint::new(x, y, 1.0)).collect();
    render_stroke(&mut s, b, &points, None, false, 1.0);
    (8..13).map(|y| (8..13).map(|x| s.rgba(x, y)[3] * 255.0).collect()).collect()
}

fn assert_close(got: &[Vec<f32>], want: [[f32; 5]; 5], what: &str) {
    for (g, w) in got.iter().flatten().zip(want.iter().flatten()) {
        assert!((g - w).abs() <= 1.5, "{what}: {got:?}");
    }
}

#[test]
fn a_click_on_a_pixel_centre_fills_that_pixel_only() {
    for hardness in [0.0, 0.5, 1.0] {
        let mut want = [[0.0; 5]; 5];
        want[2][2] = 255.0;
        assert_close(&alphas(&brush(1.0, hardness), &[(10.5, 10.5)]), want, &format!("hardness {hardness}"));
    }
}

#[test]
fn a_click_between_pixel_centres_shares_one_pixel_by_area() {
    for hardness in [0.0, 1.0] {
        let mut want = [[0.0; 5]; 5];
        want[1][1..3].copy_from_slice(&[15.0, 64.0]);
        want[2][1..3].copy_from_slice(&[33.0, 143.0]);
        let got = alphas(&brush(1.0, hardness), &[(10.31, 10.19)]);
        assert_close(&got, want, &format!("hardness {hardness}"));
        let total: f32 = got.iter().flatten().sum();
        assert!((total - 255.0).abs() < 1.0, "one pixel in all, got {total}");
    }
}

#[test]
fn a_line_keeps_each_dabs_share_of_its_two_rows() {
    // Dabs closer than a pixel would build the rows up past the measured 80 % and 20 %.
    for spacing in [0.01, 0.25, 1.0] {
        let b = BrushSettings { spacing, ..brush(1.0, 1.0) };
        let mut want = [[0.0; 5]; 5];
        want[2] = [204.0; 5];
        want[3] = [51.0; 5];
        assert_close(&alphas(&b, &[(2.5, 10.7), (18.5, 10.7)]), want, &format!("spacing {spacing}"));
    }
}

#[test]
fn a_larger_tip_thinned_to_a_pixel_by_pressure_keeps_its_round_dab() {
    // Only a tip set to 1 px was measured; the thin end of a tapered stroke stays as it was.
    let thin = |size: f32| {
        let b = BrushSettings { pressure_size: true, ..brush(size, 1.0) };
        let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, true));
        render_stroke(&mut s, &b, &[StrokePoint::new(10.5, 10.5, 0.05)], None, false, 1.0);
        s.rgba(10, 10)[3]
    };
    assert!(thin(1.0) > 0.99);
    assert!(thin(13.0) < 0.8, "{}", thin(13.0));
}

#[test]
fn a_leaning_pen_still_stretches_a_one_pixel_tip() {
    // Tilt Scale on a 1 px tip was not measured, so it keeps stretching the round dab.
    let mut b = brush(1.0, 1.0);
    b.shape_dynamics.enabled = true;
    b.shape_dynamics.size.control = Control::PenTilt;
    b.shape_dynamics.tilt_scale = 2.0;
    let above = |tilt_x: f32| {
        let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, true));
        render_stroke(&mut s, &b, &[StrokePoint { tilt_x, ..StrokePoint::new(10.5, 10.5, 1.0) }], None, false, 1.0);
        s.rgba(10, 9)[3]
    };
    assert_eq!(above(0.0), 0.0);
    assert!(above(90.0) > 0.1, "{}", above(90.0));
}
