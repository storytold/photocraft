use super::*;
use crate::Adjustment;

fn black_ink(pts: &[(f32, f32)]) -> DuotoneInk {
    DuotoneInk { name: "Black".into(), color: [0.0; 3], curve: pts.iter().map(|&(input, output)| CurvePoint { input, output }).collect() }
}

fn eval_stops(stops: &[(f32, [f32; 3])], t: f32) -> [f32; 3] {
    match stops {
        [] => [t; 3],
        [s] => s.1,
        _ => {
            if t <= stops[0].0 {
                return stops[0].1;
            }
            for w in stops.windows(2) {
                if t <= w[1].0 {
                    let k = if w[1].0 > w[0].0 { (t - w[0].0) / (w[1].0 - w[0].0) } else { 0.0 };
                    return std::array::from_fn(|i| w[0].1[i] + (w[1].1[i] - w[0].1[i]) * k);
                }
            }
            stops[stops.len() - 1].1
        }
    }
}

#[test]
fn black_50_to_30_matches_reference_multichannel_plates() {
    let ink = black_ink(&[(0.0, 0.0), (0.5, 0.3), (1.0, 1.0)]);
    for (gray, expected) in [(64u8, 99i32), (128, 179), (192, 227)] {
        let density = ink.density(1.0 - f32::from(gray) / 255.0);
        let plate = ((1.0 - density) * 255.0).round() as i32;
        assert!((plate - expected).abs() <= 2, "gray {gray}: got plate {plate}, expected {expected} (density {density})");
    }
}

#[test]
fn straight_curve_leaves_values_unchanged() {
    let ink = black_ink(&[(0.0, 0.0), (1.0, 1.0)]);
    for gray in [64u8, 128, 192] {
        let density = ink.density(1.0 - f32::from(gray) / 255.0);
        let plate = ((1.0 - density) * 255.0).round() as u8;
        assert_eq!(plate, gray, "gray {gray}: density {density}");
    }
}

#[test]
fn overshooting_curve_clamps_to_unit_range_and_prints_solid_at_192_and_224() {
    let ink = black_ink(&[(0.0, 0.0), (0.1, 1.0), (0.5, 0.3), (1.0, 1.0)]);
    let duotone = Duotone { inks: vec![ink], psd_raw: None };

    for gray in 0..=255u8 {
        let g = f32::from(gray) / 255.0;
        let d = duotone.inks[0].density(1.0 - g);
        assert!(d.is_finite() && (0.0..=1.0).contains(&d), "gray {gray}: density {d}");
        let rgb = duotone.render(g);
        assert!(rgb.iter().all(|c| c.is_finite() && (0.0..=1.0).contains(c)), "gray {gray}: rgb {rgb:?}");
    }

    for solid_gray in [192u8, 224] {
        let rgb = duotone.render(f32::from(solid_gray) / 255.0);
        let levels = rgb.map(|c| (c * 255.0).round() as u8);
        assert_eq!(levels, [0, 0, 0], "gray {solid_gray} should print solid black, got {levels:?}");
    }
    let white = duotone.render(1.0).map(|c| (c * 255.0).round() as u8);
    assert_eq!(white, [255, 255, 255], "gray 255 should stay white");
}

#[test]
fn curve_passes_through_every_control_point_and_holds_outside_ends() {
    let pts = [(0.0, 0.0), (0.1, 0.25), (0.4, 0.15), (0.7, 0.85), (1.0, 1.0)];
    let ink = black_ink(&pts);
    for (x, y) in pts {
        let got = ink.density(x);
        assert!((got - y).abs() < 1e-6, "at {x}: got {got}, expected {y}");
    }

    let trimmed = black_ink(&[(0.2, 0.15), (0.5, 0.6), (0.8, 0.85)]);
    assert!((trimmed.density(0.0) - 0.15).abs() < 1e-6);
    assert!((trimmed.density(0.1) - 0.15).abs() < 1e-6);
    assert!((trimmed.density(0.9) - 0.85).abs() < 1e-6);
    assert!((trimmed.density(1.0) - 0.85).abs() < 1e-6);
}

#[test]
fn duplicate_unsorted_and_non_finite_points_produce_finite_values() {
    let sorted = black_ink(&[(0.0, 0.0), (0.5, 0.3), (1.0, 1.0)]);
    let unsorted = black_ink(&[(1.0, 1.0), (0.0, 0.0), (0.5, 0.3)]);
    for k in 0..=20 {
        let x = k as f32 / 20.0;
        assert!((sorted.density(x) - unsorted.density(x)).abs() < 1e-6, "x={x}");
    }

    let cases = [
        black_ink(&[(0.0, 0.0), (0.5, 0.2), (0.5, 0.8), (1.0, 1.0)]),
        black_ink(&[(0.5, 0.2), (0.5, 0.8)]),
        black_ink(&[(0.0, 0.0), (f32::NAN, 0.5), (0.5, f32::INFINITY), (1.0, 1.0)]),
        black_ink(&[(f32::NAN, f32::NAN)]),
        black_ink(&[]),
        black_ink(&[(0.4, 0.7)]),
    ];
    for ink in &cases {
        for x in [0.0, 0.25, 0.5, 0.75, 1.0, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let v = ink.density(x);
            assert!(v.is_finite() && (0.0..=1.0).contains(&v), "curve {:?} at {x}: {v}", ink.curve);
        }
    }
}

#[test]
fn display_adjustment_matches_render_for_steep_overshooting_curve() {
    let duotone = Duotone { inks: vec![black_ink(&[(0.0, 0.0), (0.1, 1.0), (0.5, 0.3), (1.0, 1.0)])], psd_raw: None };
    let adj = duotone.display_adjustment();
    assert!(matches!(adj, Adjustment::GradientMap { .. }), "display_adjustment must return a GradientMap");
    if let Adjustment::GradientMap { stops, .. } = adj {
        for gray in 0..=255u8 {
            let g = f32::from(gray) / 255.0;
            let rendered = duotone.render(g).map(|c| (c * 255.0).round() as i32);
            let mapped = eval_stops(&stops, g).map(|c| (c * 255.0).round() as i32);
            for ch in 0..3 {
                assert!((rendered[ch] - mapped[ch]).abs() <= 2, "gray {gray} ch {ch}: render={rendered:?}, display_adjustment={mapped:?}");
            }
        }
    }
}

/// Natural cubic spline through (0, 0), (0.5, 0.3), (1, 1): the second derivative at the middle
/// knot solves (1/3)·m = (1 - 0.3)/0.5 - 0.3/0.5 = 0.8, so m = 2.4 (0 at both ends). At a
/// segment's midpoint, y = (y0 + y1)/2 - h²/16·(m0 + m1) with h = 0.5, which gives 0.1125 at 0.25
/// and 0.6125 at 0.75.
#[test]
fn prepared_curve_matches_hand_computed_spline_values() {
    let prepared = black_ink(&[(0.0, 0.0), (0.5, 0.3), (1.0, 1.0)]).prepare();
    for (x, want) in [(0.0, 0.0), (0.25, 0.1125), (0.5, 0.3), (0.75, 0.6125), (1.0, 1.0)] {
        let got = prepared.density(x);
        assert!((got - want).abs() < 1e-6, "at {x}: got {got}, expected {want}");
    }

    let linear = black_ink(&[(0.2, 0.1), (0.6, 0.5)]).prepare();
    for (x, want) in [(0.0, 0.1), (0.2, 0.1), (0.4, 0.3), (0.6, 0.5), (1.0, 0.5)] {
        let got = linear.density(x);
        assert!((got - want).abs() < 1e-6, "two points at {x}: got {got}, expected {want}");
    }

    let identity = black_ink(&[]).prepare();
    let constant = black_ink(&[(0.4, 0.7)]).prepare();
    for x in [0.0, 0.3, 1.0] {
        assert!((identity.density(x) - x).abs() < 1e-6, "no points at {x}");
        assert!((constant.density(x) - 0.7).abs() < 1e-6, "one point at {x}");
    }
}

#[test]
fn prepared_duotone_render_is_the_product_of_each_inks_filter() {
    let curve = [(0.0, 0.0), (0.5, 0.3), (1.0, 1.0)];
    let black = black_ink(&curve);
    let orange = DuotoneInk {
        name: "Orange".into(),
        color: [1.0, 0.5, 0.0],
        curve: vec![CurvePoint { input: 0.0, output: 0.0 }, CurvePoint { input: 1.0, output: 0.6 }],
    };
    let inks = [black, orange];
    let prepared = Duotone { inks: inks.to_vec(), psd_raw: None }.prepare();
    let curves = inks.each_ref().map(DuotoneInk::prepare);
    for k in 0..=20 {
        let gray = k as f32 / 20.0;
        let got = prepared.render(gray);
        let mut want = [1.0f32; 3];
        for (ink, curve) in inks.iter().zip(&curves) {
            let d = curve.density(1.0 - gray);
            for (w, c) in want.iter_mut().zip(ink.color) {
                *w *= 1.0 - d * (1.0 - c);
            }
        }
        for ch in 0..3 {
            assert!((got[ch] - want[ch]).abs() < 1e-6, "gray {gray} ch {ch}: got {got:?}, expected {want:?}");
        }
    }
}

/// Ink density of the natural cubic spline through `knots` (sorted, distinct, finite), worked out
/// apart from the code under test: all second derivatives solved at once by Gaussian elimination.
fn reference_density(knots: &[(f32, f32)], x: f32) -> f32 {
    if x.is_nan() {
        return 0.0;
    }
    let x = f64::from(x.clamp(0.0, 1.0));
    let p: Vec<(f64, f64)> = knots.iter().map(|&(a, b)| (f64::from(a), f64::from(b))).collect();
    let (Some(&(x0, y0)), Some(&(xn, yn))) = (p.first(), p.last()) else {
        return x as f32;
    };
    if x <= x0 {
        return y0 as f32;
    }
    if x >= xn {
        return yn as f32;
    }
    let n = p.len();
    // One row per knot, the right-hand side last; the end rows set the second derivative to 0.
    let mut rows = vec![vec![0.0f64; n + 1]; n];
    rows[0][0] = 1.0;
    rows[n - 1][n - 1] = 1.0;
    for i in 1..n - 1 {
        let (h0, h1) = (p[i].0 - p[i - 1].0, p[i + 1].0 - p[i].0);
        rows[i][i - 1] = h0;
        rows[i][i] = 2.0 * (h0 + h1);
        rows[i][i + 1] = h1;
        rows[i][n] = 6.0 * ((p[i + 1].1 - p[i].1) / h1 - (p[i].1 - p[i - 1].1) / h0);
    }
    for col in 0..n {
        let pivot = rows[col].clone();
        for (r, row) in rows.iter_mut().enumerate() {
            if r != col {
                let f = row[col] / pivot[col];
                row.iter_mut().zip(&pivot).for_each(|(v, q)| *v -= f * q);
            }
        }
    }
    let m = |i: usize| rows[i][n] / rows[i][i];
    let i = (0..n - 1).find(|&i| x <= p[i + 1].0).unwrap_or(n - 2);
    let (h, dx) = (p[i + 1].0 - p[i].0, x - p[i].0);
    let slope = (p[i + 1].1 - p[i].1) / h - h * (2.0 * m(i) + m(i + 1)) / 6.0;
    let y = p[i].1 + dx * (slope + dx * (m(i) / 2.0 + dx * (m(i + 1) - m(i)) / (6.0 * h)));
    y.clamp(0.0, 1.0) as f32
}

/// The prepared and single-shot methods agree bit for bit, and both match [`reference_density`].
#[test]
fn prepared_evaluators_match_single_shot_methods_bit_for_bit() {
    // A curve, and the knots its spline goes through: sorted, the first of equal inputs, finite only.
    type Points = &'static [(f32, f32)];
    let curves: &[(Points, Points)] = &[
        (&[], &[]),
        (&[(0.4, 0.7)], &[(0.4, 0.7)]),
        (&[(0.0, 0.0), (1.0, 1.0)], &[(0.0, 0.0), (1.0, 1.0)]),
        (&[(0.0, 0.0), (0.5, 0.3), (1.0, 1.0)], &[(0.0, 0.0), (0.5, 0.3), (1.0, 1.0)]),
        (&[(1.0, 1.0), (0.1, 1.0), (0.5, 0.3), (0.0, 0.0)], &[(0.0, 0.0), (0.1, 1.0), (0.5, 0.3), (1.0, 1.0)]),
        (&[(0.0, 0.0), (0.5, 0.2), (0.5, 0.8), (1.0, 1.0)], &[(0.0, 0.0), (0.5, 0.2), (1.0, 1.0)]),
        (&[(0.0, 0.0), (f32::NAN, 0.5), (0.5, f32::INFINITY), (1.0, 1.0)], &[(0.0, 0.0), (1.0, 1.0)]),
    ];
    let inputs = [-0.25, 0.0, 0.05, 0.1, 0.25, 0.5, 0.75, 0.9, 1.0, 1.25, f32::NAN, f32::INFINITY, f32::NEG_INFINITY];
    for &(pts, knots) in curves {
        let ink = black_ink(pts);
        let prepared_ink = ink.prepare();
        let duotone =
            Duotone { inks: vec![ink.clone(), DuotoneInk { name: "Orange".into(), color: [1.0, 0.5, 0.0], curve: ink.curve.clone() }], psd_raw: None };
        let prepared_duotone = duotone.prepare();
        for &x in &inputs {
            let (got, want) = (prepared_ink.density(x), reference_density(knots, x));
            assert!((got - want).abs() < 1e-6, "{pts:?} at {x}: got {got}, expected {want}");
            // The paper's density is 1 - gray; black and orange filter it one after the other.
            let d = reference_density(knots, 1.0 - x.clamp(0.0, 1.0));
            let want = [1.0 - d, (1.0 - d) * (1.0 - d * 0.5), (1.0 - d) * (1.0 - d)];
            let got = prepared_duotone.render(x);
            assert!(got.iter().zip(want).all(|(g, w)| (g - w).abs() < 1e-6), "{pts:?} at {x}: rendered {got:?}, expected {want:?}");
            assert_eq!(prepared_ink.density(x).to_bits(), ink.density(x).to_bits(), "ink density mismatch for {pts:?} at {x}");
            let got = prepared_duotone.render(x);
            let want = duotone.render(x);
            for ch in 0..3 {
                assert_eq!(got[ch].to_bits(), want[ch].to_bits(), "render mismatch for {pts:?} at {x} ch {ch}");
            }
        }
    }
}
