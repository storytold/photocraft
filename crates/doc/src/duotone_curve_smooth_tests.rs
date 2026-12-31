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

#[test]
fn prepared_evaluators_match_single_shot_methods_bit_for_bit() {
    let curves: &[&[(f32, f32)]] = &[
        &[],
        &[(0.4, 0.7)],
        &[(0.0, 0.0), (1.0, 1.0)],
        &[(0.0, 0.0), (0.5, 0.3), (1.0, 1.0)],
        &[(1.0, 1.0), (0.1, 1.0), (0.5, 0.3), (0.0, 0.0)],
        &[(0.0, 0.0), (0.5, 0.2), (0.5, 0.8), (1.0, 1.0)],
        &[(0.0, 0.0), (f32::NAN, 0.5), (0.5, f32::INFINITY), (1.0, 1.0)],
    ];
    let inputs = [-0.25, 0.0, 0.05, 0.1, 0.25, 0.5, 0.75, 0.9, 1.0, 1.25, f32::NAN, f32::INFINITY, f32::NEG_INFINITY];
    for pts in curves {
        let ink = black_ink(pts);
        let prepared_ink = ink.prepare();
        let duotone =
            Duotone { inks: vec![ink.clone(), DuotoneInk { name: "Orange".into(), color: [1.0, 0.5, 0.0], curve: ink.curve.clone() }], psd_raw: None };
        let prepared_duotone = duotone.prepare();
        for &x in &inputs {
            assert_eq!(prepared_ink.density(x).to_bits(), ink.density(x).to_bits(), "ink density mismatch for {pts:?} at {x}");
            let got = prepared_duotone.render(x);
            let want = duotone.render(x);
            for ch in 0..3 {
                assert_eq!(got[ch].to_bits(), want[ch].to_bits(), "render mismatch for {pts:?} at {x} ch {ch}");
            }
        }
    }
}
