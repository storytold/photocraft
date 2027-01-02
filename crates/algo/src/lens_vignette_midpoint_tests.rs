//! #30702: the Vignette sliders against values measured on an 800 x 600 px picture filled with level 128. A higher Midpoint
//! keeps the effect closer to the corners.

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use super::{LensCorrection, LensMap, LensProfile, correct, generic_profile};

const FRAME: Rect = Rect { x0: 0, y0: 0, x1: 800, y1: 600 };

fn sliders(amount: f64, midpoint: f64) -> LensCorrection {
    LensCorrection { vignette_amount: amount, vignette_midpoint: midpoint, ..Default::default() }
}

/// What level 128 becomes `distance` px from the centre, towards the corner that is 500 px away.
fn level(lc: &LensCorrection, distance: f64) -> f64 {
    let sample = LensMap::new(lc, FRAME).sample(400.0 + distance * 0.8, 300.0 + distance * 0.6).unwrap();
    (f64::from(sample.gain) * 128.0).min(255.0)
}

#[test]
fn the_sliders_match_the_measured_values() {
    for (amount, midpoint, row) in [
        (-100.0, 50.0, [128.0, 126.0, 112.0, 83.0, 72.0, 32.0]),
        (100.0, 50.0, [128.0, 130.0, 146.0, 196.0, 227.0, 255.0]),
        (-100.0, 0.0, [128.0, 87.0, 62.0, 48.0, 44.0, 32.0]),
        (-100.0, 100.0, [128.0, 128.0, 125.0, 110.0, 98.0, 32.0]),
        (-50.0, 50.0, [128.0, 128.0, 122.0, 108.0, 102.0, 64.0]),
    ] {
        for (distance, want) in [0.0, 200.0, 300.0, 375.0, 399.0, 500.0].into_iter().zip(row) {
            let got = level(&sliders(amount, midpoint), distance);
            assert!((got - want).abs() <= 2.0, "Amount {amount}, Midpoint {midpoint}, {distance} px: {got}, not {want}");
        }
    }
    let mut grey = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::U8, false));
    grey.fill_rect(FRAME, &[128.0 / 255.0; 3]);
    let out = correct(&grey, FRAME, &sliders(-100.0, 50.0));
    assert!((out.pixel(0, 0)[0] * 255.0 - 32.0).abs() <= 2.0, "{:?}", out.pixel(0, 0));
}

/// The falloff of a lens profile is divided out as before, whatever the Midpoint is.
#[test]
fn a_profile_keeps_its_own_correction() {
    let profile = generic_profile(16.0);
    let [v1, v2, v3] = profile.vignette;
    for midpoint in [0.0, 100.0] {
        let lc = LensCorrection { profile: Some(profile.clone()), correct_distortion: false, ..sliders(0.0, midpoint) };
        for r2 in [0.16, 0.64, 1.0f64] {
            let want = 128.0 / (1.0 + v1 * r2 + v2 * r2 * r2 + v3 * r2 * r2 * r2);
            assert!((level(&lc, r2.sqrt() * 500.0) - want.min(255.0)).abs() < 0.01, "{r2}");
        }
    }
}

/// The sliders keep the measured curve over the source radius together with distortion, rotation or a lens profile, on
/// top of the profile's own correction, and a higher Midpoint keeps the effect closer to the corners there too.
#[test]
fn the_curve_stays_with_distortion_rotation_or_a_profile() {
    let lcp = crate::lcp::parse(
        br#"<CameraProfiles><PerspectiveModel FocalLengthX="1" FocalLengthY="1" RadialDistortParam1="-0.1"/><VignetteModel FocalLengthX="1" FocalLengthY="1" VignetteModelParam1="-0.4"/></CameraProfiles>"#,
    )
    .unwrap();
    let generic = Some(generic_profile(16.0));
    let combinations = [
        ("distortion", LensCorrection { distortion: 50.0, ..Default::default() }),
        ("negative distortion", LensCorrection { distortion: -50.0, ..Default::default() }),
        ("rotation", LensCorrection { angle: 30.0, ..Default::default() }),
        ("generic profile", LensCorrection { profile: generic.clone(), ..Default::default() }),
        ("LCP profile", LensCorrection { profile: Some(LensProfile { lcp: Some(lcp), ..Default::default() }), ..Default::default() }),
        ("all", LensCorrection { distortion: 50.0, angle: 30.0, profile: generic, ..Default::default() }),
    ];
    let at = |lc: &LensCorrection, distance: f64| LensMap::new(lc, FRAME).sample(400.0 + distance * 0.8, 300.0 + distance * 0.6).unwrap();
    for (name, other) in &combinations {
        // The sliders use the source radius before an LCP profile maps the point.
        let mut before_lcp = other.clone();
        if let Some(profile) = &mut before_lcp.profile {
            profile.lcp = None;
        }
        for distance in [200.0, 375.0, 500.0] {
            let [x, y] = at(&before_lcp, distance).p;
            let source = (x - 400.0).hypot(y - 300.0);
            let own = f64::from(at(other, distance).gain);
            for amount in [-100.0, -50.0, 100.0] {
                // How far the sliders alone move the light here, at each Midpoint.
                let effects = [0.0, 50.0, 100.0].map(|midpoint| {
                    let lc = LensCorrection { vignette_amount: amount, vignette_midpoint: midpoint, ..other.clone() };
                    let got = f64::from(at(&lc, distance).gain) / own;
                    let want = f64::from(at(&sliders(amount, midpoint), source).gain);
                    assert!((got / want - 1.0).abs() < 1e-4, "{name}, Amount {amount}, Midpoint {midpoint}, {distance} px: {got}, not {want}");
                    got.ln().abs()
                });
                if source < 499.0 {
                    assert!(effects.is_sorted_by(|a, b| a > b), "{name}, Amount {amount}, {distance} px: {effects:?}");
                }
            }
        }
    }
}

/// A little of Remove Distortion, either way, changes the vignette a little: it does not jump to another curve.
#[test]
fn a_little_distortion_does_not_make_the_vignette_jump() {
    for (amount, midpoint) in [(-100.0, 0.0), (-100.0, 50.0), (-100.0, 100.0), (-50.0, 50.0), (100.0, 50.0)] {
        let plain = sliders(amount, midpoint);
        for distortion in [-0.1, 0.1] {
            let step = LensCorrection { distortion, ..plain.clone() };
            for distance in [200.0, 300.0, 375.0, 399.0, 500.0] {
                let (before, after) = (level(&plain, distance), level(&step, distance));
                assert!((after - before).abs() <= 0.5, "Amount {amount}, Midpoint {midpoint}, Distortion {distortion}, {distance} px: {before} to {after}");
            }
        }
    }
}
