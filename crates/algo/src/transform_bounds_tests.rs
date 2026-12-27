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

/// The test layer of #17885: 200×150 grey with a black line every 10 px, at (100,75) in a 400×300 document.
fn lined_layer() -> (Surface, Rect) {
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

/// Clockwise by `degrees` about the layer centre (200,150), as Free Transform's angle field turns it.
fn rotation(degrees: f64) -> Homography {
    let (s, c) = degrees.to_radians().sin_cos();
    Homography([c, -s, 200.0 - c * 200.0 + s * 150.0, s, c, 150.0 - s * 200.0 - c * 150.0, 0.0, 0.0, 1.0])
}

/// Every pixel the warp keeps is the one the unclipped sampler draws: only edge pixels go.
fn assert_interior_kept(src: &Surface, area: Rect, h: &Homography, interp: Interp, warped: &Surface, what: &str) {
    // A canvas far past the layer changes nothing but keeps every column the sampler touches.
    let open = warp_surface_in_canvas(src, area, h, interp, Rect::new(-1000, -1000, 1400, 1300)).unwrap();
    let kept = warped.covered_bounds();
    assert!(open.covered_bounds().contains_rect(&kept), "{what}: the bounds only shrink");
    assert_eq!(warped.read_region(kept), open.read_region(kept), "{what}: pixels inside the bounds are unchanged");
}

#[test]
fn smooth_rotations_keep_the_reference_columns_and_rows() {
    let (src, area) = lined_layer();
    // Measured in the reference application, Bilinear (left, top, right, bottom). Its columns are
    // matched exactly; its rows within one, as its resampler spreads a faint extra row at some angles.
    let measured = [
        (1.0, [99, 73, 301, 227]),
        (5.0, [94, 66, 306, 234]),
        (10.0, [88, 58, 312, 242]),
        (15.0, [84, 51, 316, 249]),
        (30.0, [76, 34, 324, 266]),
        (-30.0, [76, 34, 324, 266]),
        (45.0, [76, 25, 324, 274]),
        (60.0, [85, 25, 315, 275]),
        (90.0, [125, 50, 275, 250]),
    ];
    for (degrees, [x0, y0, x1, y1]) in measured {
        let h = rotation(degrees);
        for interp in [Interp::Bilinear, Interp::Bicubic] {
            let what = format!("{degrees}° {interp:?}");
            let warped = warp_surface(&src, area, &h, interp).unwrap();
            let b = warped.covered_bounds();
            assert_eq!((b.x0, b.x1), (x0, x1), "{what}: columns {b:?}");
            if degrees == 1.0 || degrees == 90.0 {
                assert_eq!((b.y0, b.y1), (y0, y1), "{what}: rows {b:?}");
            }
            assert!((b.y0 - y0).abs() <= 1 && (b.y1 - y1).abs() <= 1, "{what}: rows {b:?}");
            assert_interior_kept(&src, area, &h, interp, &warped, &what);
        }
    }
}

#[test]
fn distort_and_perspective_corners_do_not_spill_past_their_pixels() {
    let (src, area) = lined_layer();
    let quad = |q: [[f64; 2]; 4]| Homography::rect_to_quad([100.0, 75.0, 300.0, 225.0], q).unwrap();
    // Measured: the distort 90,60-321,240 (corners dragged by mouse, so the right edge is within a
    // pixel), the perspective 80,75-320,225, the same for Bilinear and Bicubic.
    let distort = quad([[90.0, 60.0], [320.0, 80.0], [290.0, 240.0], [110.0, 220.0]]);
    let perspective = quad([[80.0, 75.0], [320.0, 75.0], [300.0, 225.0], [100.0, 225.0]]);
    for interp in [Interp::Bilinear, Interp::Bicubic] {
        let warped = warp_surface(&src, area, &distort, interp).unwrap();
        let b = warped.covered_bounds();
        assert_eq!((b.x0, b.y0, b.y1), (90, 60, 240), "distort {interp:?}: {b:?}");
        assert!((b.x1 - 321).abs() <= 1, "distort {interp:?}: {b:?}");
        assert_interior_kept(&src, area, &distort, interp, &warped, &format!("distort {interp:?}"));
        let warped = warp_surface(&src, area, &perspective, interp).unwrap();
        assert_eq!(warped.covered_bounds(), Rect::new(80, 75, 320, 225), "perspective {interp:?}");
        assert_interior_kept(&src, area, &perspective, interp, &warped, &format!("perspective {interp:?}"));
    }
}

#[test]
fn a_reduced_bicubic_turn_keeps_the_columns_of_its_given_corners() {
    let (src, area) = lined_layer();
    let (s, c) = 20f64.to_radians().sin_cos();
    let k = 0.503;
    let h = Homography([k * c, -k * s, 200.0 - k * (c * 200.0 - s * 150.0), k * s, k * c, 150.0 - k * (s * 200.0 + c * 150.0), 0.0, 0.0, 1.0]);
    let xs = [(100.0, 75.0), (300.0, 75.0), (300.0, 225.0), (100.0, 225.0)].map(|(x, y)| h.apply(x, y).0);
    let (left, right) = (xs.iter().copied().fold(f64::MAX, f64::min).round() as i32, xs.iter().copied().fold(f64::MIN, f64::max).round() as i32);
    // Bicubic first reduces the layer to about half; its columns are still those of the given box,
    // as the preview shows them.
    let b = warp_surface(&src, area, &h, Interp::Bicubic).unwrap().covered_bounds();
    assert!(b.x0 >= left && b.x1 <= right, "{b:?} outside columns {left}..{right}");
    assert!(b.x0 <= left + 1 && b.x1 >= right - 1, "{b:?} lost columns of {left}..{right}");
}
