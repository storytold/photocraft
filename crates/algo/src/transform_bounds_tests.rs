//! Bounds of image content, not of the padded warp allocation.

use super::*;

fn grid_layer() -> (Surface, Rect) {
    let mut src = Surface::new(PixelFormat::RGBA8);
    let area = Rect::new(100, 75, 300, 225);
    src.fill_rect(area, &[128.0 / 255.0, 128.0 / 255.0, 128.0 / 255.0, 1.0]);
    for x in (100..300).step_by(10) {
        src.fill_rect(Rect::new(x, 75, x + 1, 225), &[0.0, 0.0, 0.0, 1.0]);
    }
    for y in (75..225).step_by(10) {
        src.fill_rect(Rect::new(100, y, 300, y + 1), &[0.0, 0.0, 0.0, 1.0]);
    }
    (src, area)
}

#[test]
fn integer_edges_of_centered_scale_leave_no_ghost_colour() {
    let (src, area) = grid_layer();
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

/// Measured in the reference application (#25183): scaling the 200×150 layer at (100, 75) by
/// 91.3 % × 87.1 % with offset (0.37, 0.21) places edges at x 109.07 / 291.67 and
/// y 84.885 / 215.535. Every entry gives rounded bounds 109,85–292,216 with fully opaque edge
/// pixels, while the interior follows the exact unrounded transform.
#[test]
fn fractional_scale_edges_are_opaque_at_rounded_bounds() {
    let (src, area) = grid_layer();
    let (sx, sy) = (0.913, 0.871);
    let h = Homography([sx, 0.0, 200.0 * (1.0 - sx) + 0.37, 0.0, sy, 150.0 * (1.0 - sy) + 0.21, 0.0, 0.0, 1.0]);
    let expected = Rect::new(109, 85, 292, 216);
    let interior = Rect::new(112, 88, 289, 213);
    let edge_clip = Rect::new(280, 82, 295, 220);
    for interp in [Interp::Nearest, Interp::Bilinear, Interp::Bicubic] {
        let warped = warp_surface(&src, area, &h, interp).unwrap();
        assert_eq!(warped.covered_bounds(), expected, "{interp:?}: covered bounds");
        assert_eq!(warped.content_bounds(), expected, "{interp:?}: no ghost colour outside rounded bounds");
        for x in expected.x0..expected.x1 {
            for y in [expected.y0, expected.y1 - 1] {
                let a = warped.sample_channel(x, y, 3);
                assert!((a - 1.0).abs() < 1e-6, "{interp:?}: horizontal edge ({x}, {y}) alpha = {a}");
            }
        }
        for y in expected.y0..expected.y1 {
            for x in [expected.x0, expected.x1 - 1] {
                let a = warped.sample_channel(x, y, 3);
                assert!((a - 1.0).abs() < 1e-6, "{interp:?}: vertical edge ({x}, {y}) alpha = {a}");
            }
        }
        // Row 84 (covered 0.115) is completely empty.
        for x in expected.x0..expected.x1 {
            assert_eq!(warped.sample_channel(x, 84, 3), 0.0, "{interp:?}: row 84 at x={x} must be empty");
        }
        // Interior keeps the exact unrounded transform within 1 level.
        let reference = warp_surface_in_canvas(&src, area, &h, interp, area).unwrap();
        let got = warped.read_region(interior);
        let want = reference.read_region(interior);
        let max_diff = got.iter().zip(&want).map(|(a, b)| (a - b).abs()).fold(0.0f32, f32::max);
        assert!(max_diff <= 1.0 / 255.0 + 1e-6, "{interp:?}: interior differed by {} levels", max_diff * 255.0);
        // Clipped warp agrees pixel-for-pixel across fractional edges.
        let clipped = warp_surface_clipped(&src, area, &h, interp, edge_clip).unwrap();
        assert_eq!(clipped.read_region(edge_clip), warped.read_region(edge_clip), "{interp:?}: clipped mismatch");
    }
    // Along row 152, Bilinear matches an exact unrounded bilinear resample within half a level.
    let bilinear = warp_surface(&src, area, &h, Interp::Bilinear).unwrap();
    let inv = h.inverse().unwrap();
    for x in interior.x0..interior.x1 {
        let (u, v) = inv.apply(x as f64 + 0.5, 152.5);
        let (u, v) = (u - 0.5, v - 0.5);
        let (ix, iy) = (u.floor() as i32, v.floor() as i32);
        let (fx, fy) = (u - ix as f64, v - iy as f64);
        let mut exact = 0.0f64;
        for (dy, wy) in [(0, 1.0 - fy), (1, fy)] {
            for (dx, wx) in [(0, 1.0 - fx), (1, fx)] {
                exact += f64::from(src.sample_channel(ix + dx, iy + dy, 0)) * wx * wy;
            }
        }
        let got = f64::from(bilinear.sample_channel(x, 152, 0)) * 255.0;
        let want = exact * 255.0;
        assert!((got - want).abs() <= 0.51, "row 152 x={x}: got {got:.2}, exact {want:.2}");
    }
}
