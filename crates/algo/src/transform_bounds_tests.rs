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

/// A scale about the layer centre (200,150), then a move.
fn scale_about_centre(sx: f64, sy: f64, dx: f64, dy: f64) -> Homography {
    Homography([sx, 0.0, 200.0 * (1.0 - sx) + dx, 0.0, sy, 150.0 * (1.0 - sy) + dy, 0.0, 0.0, 1.0])
}

/// Measured in the reference application (#28926): the 200×150 layer at (100,75), enlarged, reduced
/// or both, gives these bounds at 8, 16 and 32 bits, with every edge pixel opaque.
#[test]
fn a_scale_has_opaque_edges_at_rounded_bounds_at_every_depth() {
    let (src8, area) = lined_layer();
    let measured = [
        ((1.73, 1.73, 0.0, 0.0), Rect::new(27, 20, 373, 280)),
        ((0.57, 0.57, 0.0, 0.0), Rect::new(143, 107, 257, 193)),
        ((1.303, 1.177, 0.37, 0.21), Rect::new(70, 62, 331, 238)),
        ((0.913, 0.871, 0.37, 0.21), Rect::new(109, 85, 292, 216)),
        ((1.303, 0.871, 0.0, 0.0), Rect::new(70, 85, 330, 215)),
    ];
    for sample in [photocraft_color::SampleType::U8, photocraft_color::SampleType::U16, photocraft_color::SampleType::F32] {
        let src = src8.try_convert(PixelFormat::new(src8.format().mode, sample, true)).unwrap();
        for ((sx, sy, dx, dy), bounds) in measured {
            let h = scale_about_centre(sx, sy, dx, dy);
            for interp in [Interp::Bilinear, Interp::Bicubic] {
                let what = format!("{sample:?} {interp:?} {sx} x {sy}");
                let warped = warp_surface(&src, area, &h, interp).unwrap();
                assert_eq!(warped.content_bounds(), bounds, "{what}");
                let px = warped.read_region(bounds);
                // Nearer to 1 than a 16-bit step, with room for the rounding of 32-bit pixels.
                assert!(px.as_chunks::<4>().0.iter().all(|p| p[3] > 1.0 - 1e-6), "{what}: a partly transparent pixel");
                // Only the edges changed: inside them the unclipped sampler draws the same.
                let inside = Rect::new(bounds.x0 + 3, bounds.y0 + 3, bounds.x1 - 3, bounds.y1 - 3);
                let open = warp_surface_in_canvas(&src, area, &h, interp, area).unwrap().read_region(inside);
                let far = warped.read_region(inside).iter().zip(&open).map(|(a, b)| (a - b).abs()).fold(0.0f32, f32::max);
                assert!(far <= 1.0 / 255.0 + 1e-6, "{what}: the interior moved by {far}");
            }
        }
    }
}

/// A line scaled to a box that rounds to no pixel keeps a trace instead of vanishing: reduced on a
/// deep layer, or thinned while it gets longer at any depth.
#[test]
fn a_line_scaled_below_a_pixel_does_not_vanish() {
    let line = Rect::new(101, 75, 102, 225);
    let reduced = Homography([0.5, 0.0, 0.0, 0.0, 0.5, 0.0, 0.0, 0.0, 1.0]);
    let thinned = Homography([0.3, 0.0, -0.2, 0.0, 2.0, 0.0, 0.0, 0.0, 1.0]);
    let cases = [
        (PixelFormat::RGBA16, reduced),
        (PixelFormat::RGBA32F, reduced),
        (PixelFormat::RGBA8, thinned),
        (PixelFormat::RGBA16, thinned),
        (PixelFormat::RGBA32F, thinned),
    ];
    for (format, h) in cases {
        let mut src = Surface::new(format);
        src.fill_rect(line, &[0.5, 0.5, 0.5, 1.0]);
        for interp in [Interp::Bilinear, Interp::Bicubic] {
            let warped = warp_surface(&src, line, &h, interp).unwrap();
            assert!(!warped.content_bounds().is_empty(), "{format:?} {interp:?} {h:?}");
        }
    }
}

/// A box moved by part of a pixel keeps soft edges, also when its quad's scale is a rounding error off 1.
#[test]
fn a_fractional_move_with_a_rounding_error_in_its_scale_is_drawn_as_a_move() {
    let (src, area) = lined_layer();
    let alpha = |s: &Surface| [99, 100, 299, 300].map(|x| (s.sample_channel(x, 150, 3) * 255.0).round());
    let plain = alpha(&warp_surface(&src, area, &scale_about_centre(1.0, 1.0, 0.25, 0.0), Interp::Bilinear).unwrap());
    assert!([plain[1], plain[3]].iter().all(|a| *a > 0.0 && *a < 255.0), "the move itself has soft edges: {plain:?}");
    for error in [-1e-12, 1e-12] {
        let moved = warp_surface(&src, area, &scale_about_centre(1.0 + error, 1.0 + error, 0.25, 0.0), Interp::Bilinear).unwrap();
        assert_eq!(alpha(&moved), plain, "scale off by {error}");
    }
}

/// #34372: a 1 px wide line scaled under half a pixel wide keeps a faint line instead of
/// vanishing, also when no pixel centre falls in it. Upright or turned a quarter, anchored at
/// either edge, on every sampling path.
#[test]
fn a_line_scaled_to_under_half_a_pixel_keeps_a_faint_column() {
    let line = Rect::new(101, 75, 102, 225);
    let mut src = Surface::new(PixelFormat::RGBA8);
    src.fill_rect(line, &[0.5, 0.5, 0.5, 1.0]);
    let quarter = Homography([0.0, -1.0, 300.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0]);
    for (k, anchor) in [(0.4, 101.0), (0.3, 101.0), (0.3, 102.0), (0.1, 101.0), (0.02, 101.0)] {
        let scaled = Homography([k, 0.0, anchor * (1.0 - k), 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]);
        for (turned, h) in [(false, scaled), (true, quarter.mul(&scaled))] {
            for interp in [Interp::Bilinear, Interp::Bicubic, Interp::BicubicSmoother, Interp::BicubicSharper, Interp::BicubicAutomatic] {
                let warps =
                    [warp_surface(&src, line, &h, interp), warp_surface_in_canvas(&src, line, &h, interp, line), warp_smart_cache(&src, line, &h, interp)];
                for (path, warped) in warps.into_iter().enumerate() {
                    let what = format!("{interp:?} {k} about {anchor}, turned {turned}, path {path}");
                    let warped = warped.unwrap();
                    let b = warped.content_bounds();
                    assert!(!b.is_empty(), "{what}: the scaled line keeps its pixels");
                    // The line stays on the pixels it touches, and faint: it is not stretched.
                    let (x, y) = h.apply(anchor, 150.0);
                    let across = if turned { (b.y0, b.y1, y) } else { (b.x0, b.x1, x) };
                    assert!(f64::from(across.0) >= across.2 - 2.0 && f64::from(across.1) <= across.2 + 2.0, "{what}: {b:?}");
                    let alpha =
                        (b.y0..b.y1).flat_map(|y| (b.x0..b.x1).map(move |x| (x, y))).map(|(x, y)| warped.sample_channel(x, y, 3)).fold(0.0f32, f32::max);
                    assert!(alpha > 0.0 && alpha < 1.0, "{what}: a faint line remains: {b:?} alpha {alpha}");
                }
            }
        }
    }
}

/// #34372: the faint column's alpha is the line's width in pixels, wherever inside the pixel the
/// line falls, and a scale far below any real one does not overflow the sampler's tap arithmetic.
#[test]
fn a_thin_line_keeps_its_width_as_alpha_wherever_it_falls_and_a_tiny_scale_does_not_panic() {
    let line = Rect::new(101, 75, 102, 225);
    let mut src = Surface::new(PixelFormat::RGBA8);
    src.fill_rect(line, &[0.5, 0.5, 0.5, 1.0]);
    for shift in [0.0, 0.2] {
        let h = Homography([0.02, 0.0, 98.98 + shift, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]);
        let warped = warp_surface(&src, line, &h, Interp::Bilinear).unwrap();
        let alpha = warped.sample_channel(101, 150, 3);
        assert!((alpha - 0.02).abs() < 0.002, "shifted by {shift}: alpha {alpha}");
    }
    let tiny = Homography([1e-10, 0.0, 101.0 * (1.0 - 1e-10), 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]);
    for interp in [Interp::Bilinear, Interp::Bicubic, Interp::BicubicSmoother, Interp::BicubicSharper, Interp::BicubicAutomatic] {
        assert!(warp_surface(&src, line, &tiny, interp).is_ok(), "{interp:?}");
    }
}

/// #34372: a sheared thin box maps its destination pixels to slanted source footprints, so the
/// axis-preserving coverage share must not erase the line.
#[test]
fn a_sheared_thin_line_keeps_nonzero_alpha() {
    let line = Rect::new(101, 75, 102, 225);
    let mut src = Surface::new(PixelFormat::RGBA8);
    src.fill_rect(line, &[0.5, 0.5, 0.5, 1.0]);
    let h = Homography([0.02, 0.0, 99.459, 100.0, 1.0, -10100.0, 0.0, 0.0, 1.0]);
    let warped = warp_surface(&src, line, &h, Interp::Bilinear).unwrap();
    let alpha = warped.sample_channel(101, 200, 3);
    assert!(alpha > 0.0, "the sheared thin line vanished: {alpha}");
}
