//! Bounds of image content, not of the padded warp allocation.

use super::*;

#[test]
fn integer_edges_of_centered_scale_leave_no_ghost_colour() {
    let mut src = Surface::new(PixelFormat::RGBA8);
    let area = Rect::new(100, 75, 300, 225);
    src.fill_rect(area, &[128.0 / 255.0, 128.0 / 255.0, 128.0 / 255.0, 1.0]);
    for x in (100..300).step_by(10) {
        src.fill_rect(Rect::new(x, 75, x + 1, 225), &[0.0, 0.0, 0.0, 1.0]);
    }
    for y in (75..225).step_by(10) {
        src.fill_rect(Rect::new(100, y, 300, y + 1), &[0.0, 0.0, 0.0, 1.0]);
    }
    let scale = 1.73;
    let h = Homography([scale, 0.0, 200.0 * (1.0 - scale), 0.0, scale, 150.0 * (1.0 - scale), 0.0, 0.0, 1.0]);
    for interp in [Interp::Nearest, Interp::Bilinear, Interp::Bicubic] {
        let warped = warp_surface(&src, area, &h, interp).unwrap();
        assert_eq!(warped.covered_bounds(), Rect::new(27, 20, 373, 280), "{interp:?}");
        assert_eq!(warped.content_bounds(), warped.covered_bounds(), "{interp:?}: fully transparent pixels must not extend the layer");
        let padded = warp_surface_in_canvas(&src, area, &h, interp, area).unwrap();
        let interior = Rect::new(28, 21, 372, 279);
        assert_eq!(warped.read_region(interior), padded.read_region(interior), "{interp:?}: interior is unchanged");
    }
}

#[test]
fn a_fractionally_translated_scale_keeps_its_real_edge_alpha() {
    let area = Rect::new(100, 75, 300, 225);
    let mut src = Surface::new(PixelFormat::RGBA8);
    src.fill_rect(area, &[0.5, 0.5, 0.5, 1.0]);
    let scale = 1.73;
    let h = Homography([scale, 0.0, 200.0 * (1.0 - scale) + 0.25, 0.0, scale, 150.0 * (1.0 - scale), 0.0, 0.0, 1.0]);
    for interp in [Interp::Bilinear, Interp::Bicubic] {
        let warped = warp_surface(&src, area, &h, interp).unwrap();
        assert_eq!(warped.covered_bounds().x1, 374, "{interp:?}: the last column really is painted");
        let edge = warped.sample_channel(373, 150, 3);
        assert!((edge - 0.25).abs() < 1.0 / 255.0, "{interp:?}: the last column is one-quarter covered ({edge})");
    }
}
