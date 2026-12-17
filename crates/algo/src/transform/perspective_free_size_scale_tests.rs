//! Both-axis projective crop sizing on the reference 800 by 500 document (#18079).

use super::quad_free_size;

const CENTER: [f64; 2] = [400.0, 250.0];
const SKEWED: [[f64; 2]; 4] = [[100.0, 50.0], [700.0, 80.0], [760.0, 450.0], [40.0, 420.0]];

#[test]
fn the_larger_vertical_scale_keeps_detail_in_a_foreshortened_crop() {
    let quad = [[100.0, 150.0], [750.0, 50.0], [700.0, 450.0], [50.0, 350.0]];
    let (width, height) = quad_free_size(&quad, CENTER);
    assert!(((width / height) / 3.347 - 1.0).abs() <= 0.01, "{width} x {height}");
    assert!((width.round() / 1446.0 - 1.0).abs() <= 0.05, "width: {width}");
    assert!((height.round() / 432.0 - 1.0).abs() <= 0.05, "height: {height}");
}

#[test]
fn horizontal_scale_controls_stay_in_the_measured_ranges() {
    let (width, height) = quad_free_size(&SKEWED, CENTER);
    assert!((width.round() - 731.0).abs() <= 1.0 && (height.round() - 588.0).abs() <= 1.0, "{width} x {height}");

    let (width, height) = quad_free_size(&[[20.0, 100.0], [320.0, 160.0], [300.0, 360.0], [40.0, 440.0]], CENTER);
    assert!((width.round() / 522.0 - 1.0).abs() <= 0.05, "width: {width}");
    assert!((height.round() / 586.0 - 1.0).abs() <= 0.05, "height: {height}");
}

#[test]
fn winding_and_start_corner_swap_the_axes_without_shrinking_the_crop() {
    let [tl, tr, br, bl] = SKEWED;
    for quad in [[tl, bl, br, tr], [tr, br, bl, tl]] {
        let (width, height) = quad_free_size(&quad, CENTER);
        assert!((width.round() - 588.0).abs() <= 1.0 && (height.round() - 732.0).abs() <= 1.0, "{width} x {height}");
    }
}

/// Measured on a 4000 by 4000 document: the reference application keeps the aspect 1.0575 and
/// grows the crop far past the longest edges (1237 x 1473) and the horizontal-only 3711 x 3510.
#[test]
fn a_very_strong_perspective_keeps_its_proportions_and_does_not_shrink() {
    let quad = [[2000.0, 2000.0], [2256.0, 2000.0], [3716.0, 2192.0], [2540.0, 2576.0]];
    let (width, height) = quad_free_size(&quad, [2000.0, 2000.0]);
    assert!(((width / height) / 1.0575 - 1.0).abs() <= 0.01, "{width} x {height}");
    assert!(width > 3711.0 && height > 3510.0, "{width} x {height}");
}
