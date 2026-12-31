//! Tests for the base radial projection of Adaptive Wide Angle (Fisheye and Perspective)
//! without constraints and with constraints layered on top (#27484).

use super::*;
use photocraft_color::PixelFormat;

/// Builds the 800×600 reference test document: white background, black 2 px grid lines every
/// 50 px, and a red square at `x = 300..500`, `y = 200..400`.
fn reference_document() -> (Surface, Rect) {
    let frame = Rect::new(0, 0, 800, 600);
    let mut s = Surface::new(PixelFormat::RGBA8);
    s.fill_rect(frame, &[1.0, 1.0, 1.0, 1.0]);
    for x in (0..800).step_by(50) {
        s.fill_rect(Rect::new(x, 0, (x + 2).min(800), 600), &[0.0, 0.0, 0.0, 1.0]);
    }
    for y in (0..600).step_by(50) {
        s.fill_rect(Rect::new(0, y, 800, (y + 2).min(600)), &[0.0, 0.0, 0.0, 1.0]);
    }
    s.fill_rect(Rect::new(300, 200, 500, 400), &[1.0, 0.0, 0.0, 1.0]);
    (s, frame)
}

/// Finds the centroid y-coordinate of each dark (grid line) run along column `x` in `y_range`.
fn dark_line_ys(surf: &Surface, x: i32, y_range: std::ops::Range<i32>) -> Vec<f64> {
    let mut lines = Vec::new();
    let mut y = y_range.start;
    while y < y_range.end {
        let px = surf.rgba(x, y);
        let luma = 0.3 * px[0] + 0.6 * px[1] + 0.1 * px[2];
        if px[3] > 0.5 && luma < 0.5 {
            let mut sum_w = 0.0;
            let mut sum_wy = 0.0;
            while y < y_range.end {
                let p = surf.rgba(x, y);
                let l = 0.3 * p[0] + 0.6 * p[1] + 0.1 * p[2];
                if p[3] <= 0.5 || l >= 0.5 {
                    break;
                }
                let w = (1.0 - l) as f64;
                sum_w += w;
                sum_wy += w * y as f64;
                y += 1;
            }
            if sum_w > 0.0 {
                lines.push(sum_wy / sum_w);
            }
        } else {
            y += 1;
        }
    }
    lines
}

/// Finds the leftmost and rightmost red pixel x-coordinates along row `y`.
fn red_square_x_span(surf: &Surface, y: i32, w: i32) -> (i32, i32) {
    let mut first = None;
    let mut last = None;
    for x in 0..w {
        let px = surf.rgba(x, y);
        if px[3] > 0.5 && px[0] > 0.7 && px[1] < 0.3 && px[2] < 0.3 {
            if first.is_none() {
                first = Some(x);
            }
            last = Some(x);
        }
    }
    (first.expect("red square left edge"), last.expect("red square right edge"))
}

fn params(model: WideModel, focal_length: f64, crop_factor: f64, constraints: Vec<Constraint>) -> WideAngle {
    let mut p = WideAngle::default();
    p.model = model;
    p.focal_length = focal_length;
    p.crop_factor = crop_factor;
    p.scale = 100.0;
    p.constraints = constraints;
    p
}

#[test]
fn fisheye_15mm_matches_measured_positions_and_fills_frame() {
    let (src, frame) = reference_document();
    let p = params(WideModel::Fisheye, 15.0, 1.0, vec![]);
    let out = apply(&src, frame, &p, Interp::Bilinear);

    // Grid lines at x = 430 from source y = 50, 100, 150 (stop before the red square at y ~ 210).
    let ys = dark_line_ys(&out, 430, 10..200);
    assert!(ys.len() >= 3, "expected at least 3 grid lines in y=10..200, got {ys:?}");
    let expected = [55.5, 111.5, 162.5];
    for (got, exp) in ys.iter().take(3).zip(expected) {
        assert!((got - exp).abs() <= 2.0, "fisheye grid line: got {got:.2}, expected {exp:.1} ± 2.0 (all: {ys:?})");
    }

    // Red square left-to-right at middle row y = 300.
    let (x_left, x_right) = red_square_x_span(&out, 300, 800);
    assert!((x_left as f64 - 310.0).abs() <= 2.0, "fisheye red square left: got {x_left}, expected 310 ± 2");
    assert!((x_right as f64 - 489.0).abs() <= 2.0, "fisheye red square right: got {x_right}, expected 489 ± 2");

    // Fisheye leaves no transparent pixel at Scale 100.
    for y in 0..600 {
        for x in 0..800 {
            let a = out.rgba(x, y)[3];
            assert!(a > 0.99, "fisheye left transparent pixel at ({x}, {y}): alpha={a}");
        }
    }
}

#[test]
fn perspective_15mm_matches_measured_positions_and_leaves_corners_transparent() {
    let (src, frame) = reference_document();
    let p = params(WideModel::Perspective, 15.0, 1.0, vec![]);
    let out = apply(&src, frame, &p, Interp::Bilinear);

    // Grid lines at x = 430 from source y = 50, 100, 150 (stop before the red square at y ~ 170).
    let ys = dark_line_ys(&out, 430, 0..160);
    assert!(ys.len() >= 3, "expected at least 3 grid lines in y=0..160, got {ys:?}");
    let expected = [4.0, 55.5, 111.0];
    for (got, exp) in ys.iter().take(3).zip(expected) {
        assert!((got - exp).abs() <= 2.0, "perspective grid line: got {got:.2}, expected {exp:.1} ± 2.0 (all: {ys:?})");
    }

    // Red square left-to-right at middle row y = 300.
    let (x_left, x_right) = red_square_x_span(&out, 300, 800);
    assert!((x_left as f64 - 272.0).abs() <= 2.0, "perspective red square left: got {x_left}, expected 272 ± 2");
    assert!((x_right as f64 - 527.0).abs() <= 2.0, "perspective red square right: got {x_right}, expected 527 ± 2");

    // Perspective leaves the four corners transparent.
    for (x, y) in [(0, 0), (799, 0), (0, 599), (799, 599)] {
        let a = out.rgba(x, y)[3];
        assert!(a < 0.01, "perspective corner ({x}, {y}) should be transparent, got alpha={a}");
    }
}

#[test]
fn focal_length_and_crop_factor_change_unconstrained_projection() {
    let frame = Rect::new(0, 0, 800, 600);
    let probe = [300.0, 200.0];
    for model in [WideModel::Fisheye, WideModel::Perspective] {
        let base = solve(&params(model, 15.0, 1.0, vec![]), frame).map(frame, probe);
        let longer = solve(&params(model, 28.0, 1.0, vec![]), frame).map(frame, probe);
        let cropped = solve(&params(model, 15.0, 1.6, vec![]), frame).map(frame, probe);

        let d_focal = (base[0] - longer[0]).hypot(base[1] - longer[1]);
        let d_crop = (base[0] - cropped[0]).hypot(base[1] - cropped[1]);
        assert!(d_focal > 2.0, "{model:?}: changing focal length should change projection, delta={d_focal:.3}");
        assert!(d_crop > 2.0, "{model:?}: changing crop factor should change projection, delta={d_crop:.3}");
    }
}

#[test]
fn proxy_preview_matches_full_document_correction() {
    let full = Rect::new(0, 0, 800, 600);
    let proxy = Rect::new(0, 0, 400, 300);
    let scale = 0.5;
    for model in [WideModel::Fisheye, WideModel::Perspective] {
        let p = params(model, 15.0, 1.0, vec![]);
        let full_mesh = solve(&p, full);
        let proxy_mesh = solve(&p, proxy);
        for pt in [[100.0, 100.0], [300.0, 200.0], [430.0, 100.0], [650.0, 450.0]] {
            let a = full_mesh.map(full, pt);
            let b = proxy_mesh.map(proxy, [pt[0] * scale, pt[1] * scale]);
            let b_full = [b[0] / scale, b[1] / scale];
            let err = (a[0] - b_full[0]).hypot(a[1] - b_full[1]);
            assert!(err < 1.0, "{model:?} at {pt:?}: proxy {b_full:?} vs full {a:?} (err {err:.3} px)");
        }
    }
}

#[test]
fn constraints_straighten_level_and_upright_on_top_of_base_projection() {
    let frame = Rect::new(0, 0, 800, 600);
    for model in [WideModel::Fisheye, WideModel::Perspective] {
        let constraints = vec![
            Constraint::new([120.0, 100.0], [680.0, 100.0], Orientation::Horizontal),
            Constraint::new([120.0, 120.0], [120.0, 480.0], Orientation::Vertical),
            Constraint::new([650.0, 140.0], [670.0, 460.0], Orientation::Free),
        ];
        let p = params(model, 15.0, 1.0, constraints);
        let mesh = solve(&p, frame);
        assert!(mesh.residual < 2.0, "{model:?}: straightness residual {}", mesh.residual);

        // Horizontal constraint is level.
        let h_ys: Vec<f64> = mesh.curves[0].iter().map(|q| mesh.map(frame, *q)[1]).collect();
        let h_spread = h_ys.iter().copied().fold(f64::MIN, f64::max) - h_ys.iter().copied().fold(f64::MAX, f64::min);
        assert!(h_spread < 2.0, "{model:?}: horizontal spread {h_spread:.3}");

        // Vertical constraint is upright.
        let v_xs: Vec<f64> = mesh.curves[1].iter().map(|q| mesh.map(frame, *q)[0]).collect();
        let v_spread = v_xs.iter().copied().fold(f64::MIN, f64::max) - v_xs.iter().copied().fold(f64::MAX, f64::min);
        assert!(v_spread < 2.0, "{model:?}: vertical spread {v_spread:.3}");

        // Base projection is still active away from the constraints (not reverted to identity).
        let base_only = solve(&params(model, 15.0, 1.0, vec![]), frame);
        let probe = [400.0, 450.0];
        let base_shift = base_only.map(frame, probe)[1] - probe[1];
        let solved_shift = mesh.map(frame, probe)[1] - probe[1];
        assert!(
            base_shift.abs() > 5.0 && solved_shift.signum() == base_shift.signum() && solved_shift.abs() > 2.0,
            "{model:?}: expected base projection shift near {base_shift:.2}, got {solved_shift:.2}"
        );
    }
}

#[test]
fn full_spherical_and_auto_without_constraints_remain_identity() {
    let frame = Rect::new(0, 0, 800, 600);
    for model in [WideModel::Auto, WideModel::FullSpherical] {
        let p = params(model, 15.0, 1.0, vec![]);
        let mesh = solve(&p, frame);
        assert!(
            mesh.verts.iter().all(|(o, s)| (o[0] - s[0]).abs() < 1e-9 && (o[1] - s[1]).abs() < 1e-9),
            "{model:?} without constraints should remain identity"
        );
    }
}
