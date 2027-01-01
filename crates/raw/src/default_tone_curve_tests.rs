//! The default tone curve of a DNG that states none (#28599): mid greys are lifted, highlights above diffuse white stay
//! apart, and a file with a curve of its own, or of another format, keeps its picture.

use crate::testgen::DngSpec;
use crate::{DevelopOptions, Developed, Limits, Tone, decode, develop_sensor, retone};

/// Room above diffuse white, in stops, in the files made here.
const HEADROOM: f64 = 2.0;
/// Side of each flat patch.
const PATCH: usize = 8;

fn srgb_to_linear(v: f64) -> f64 {
    if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
}

/// A 16-bit linear DNG with one patch per value of `light` (1: diffuse white), under-exposed by `under` stops.
fn dng(light: &[f64], under: f64) -> DngSpec {
    let sample = |v: f64| (v * 2f64.powf(-HEADROOM - under) * 65535.0).round().min(65535.0) as u16;
    let row: Vec<u16> = light.iter().flat_map(|v| [sample(*v); PATCH * 3]).collect();
    let mut spec = DngSpec::cfa(light.len() * PATCH, PATCH, row.repeat(PATCH));
    spec.samples = 3;
    // XYZ D65 to linear sRGB, so camera colours are sRGB primaries and equal samples are grey.
    spec.color_matrix1 = Some((21, [3.2406, -1.5372, -0.4986, -0.9689, 1.8758, 0.0415, 0.0557, -0.2040, 1.0570]));
    spec.as_shot_neutral = Some([1.0; 3]);
    spec.baseline_exposure = Some(HEADROOM);
    spec.tone_curve = None;
    spec
}

fn develop(spec: &DngSpec, opts: &DevelopOptions) -> Developed {
    develop_sensor(&decode(&spec.build(), &Limits::default()).unwrap(), opts).unwrap()
}

/// The 8-bit sRGB value of each patch's middle, which must be a neutral grey.
fn shown(d: &Developed) -> Vec<f64> {
    let w = d.width as usize;
    (0..w / PATCH)
        .map(|i| {
            let at = (PATCH / 2 * w + i * PATCH + PATCH / 2) * 3;
            let px = &d.rgb[at..at + 3];
            assert!(px.iter().max().unwrap() - px.iter().min().unwrap() <= 8, "patch {i} is not neutral: {px:?}");
            let v = (f64::from(px[1]) / 65535.0).powf(1.8);
            255.0 * if v <= 0.0031308 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 }
        })
        .collect()
}

fn assert_close(got: &[f64], expected: &[f64], within: f64) {
    assert_eq!(got.len(), expected.len());
    assert!(got.iter().zip(expected).all(|(a, b)| (a - b).abs() <= within), "{got:.1?}, not {expected:?}");
}

#[test]
fn a_dng_without_a_curve_opens_with_the_measured_tones() {
    let steps = [23.0, 46.0, 70.0, 93.0, 116.0, 139.0, 162.0, 185.0, 209.0, 232.0];
    let light: Vec<f64> = steps.iter().map(|v| srgb_to_linear(v / 255.0)).collect();
    let got = shown(&develop(&dng(&light, 0.0), &DevelopOptions::default()));
    assert_close(&got, &[14.0, 46.0, 86.0, 126.0, 163.0, 192.0, 212.0, 226.0, 236.0, 242.0], 1.0);
    let got = shown(&develop(&dng(&[0.0, 0.18, 1.0], 0.0), &DevelopOptions::default()));
    assert_close(&got, &[0.0, 166.0, 246.0], 1.5);
}

#[test]
fn highlights_above_diffuse_white_stay_apart() {
    let got = shown(&develop(&dng(&[1.0, 2.0, 4.0], 0.0), &DevelopOptions::default()));
    assert_close(&got, &[246.0, 252.8, 254.6], 0.5);
}

/// Whatever the sensor's layout and the way it is interpolated.
#[test]
fn colour_filter_and_monochrome_files_get_the_curve_too() {
    let sample = |v: f64| (v * 2f64.powf(-HEADROOM) * 65535.0).round() as u16;
    for (light, expected) in [(0.18, 166.0), (1.0, 246.0), (4.0, 254.6)] {
        let grey = dng(&[light], 0.0);
        let data = vec![sample(light); 64 * 48];
        let mosaic = DngSpec { width: 64, height: 48, samples: 1, data: data.clone(), ..grey.clone() };
        let mono = DngSpec { baseline_exposure: Some(HEADROOM), tone_curve: None, ..DngSpec::monochrome(64, 48, data) };
        for (name, spec) in [("mosaic", mosaic), ("monochrome", mono)] {
            for demosaic in [crate::Demosaic::Bilinear, crate::Demosaic::default()] {
                let got = shown(&develop(&spec, &DevelopOptions { demosaic, ..Default::default() }));
                assert!(got.iter().all(|v| (v - expected).abs() <= 1.5), "{name}, {demosaic:?}: {got:.1?}, not {expected}");
            }
        }
    }
}

/// With no Baseline Exposure the sensor's limit is diffuse white, which the measured curve shows as 246.
#[test]
fn a_file_without_room_above_diffuse_white_ends_at_its_measured_value() {
    let mut spec = dng(&[1.0], 0.0);
    spec.baseline_exposure = None;
    spec.data.fill(65535);
    assert_close(&shown(&develop(&spec, &DevelopOptions::default())), &[246.0], 0.5);
}

/// A curve that can't be read counts as none.
#[test]
fn a_damaged_curve_is_replaced_by_the_default() {
    let mut spec = dng(&[0.18], 0.0);
    spec.tone_curve = Some(vec![0.0, 0.0, 1.0]);
    assert_close(&shown(&develop(&spec, &DevelopOptions::default())), &[166.0], 1.5);
}

/// Exposure acts before the curve, so it makes up for an under-exposed file exactly.
#[test]
fn exposure_makes_up_for_an_under_exposed_file() {
    let light = [0.01, 0.05, 0.18, 0.5, 1.0, 2.0, 4.0];
    let normal = shown(&develop(&dng(&light, 0.0), &DevelopOptions::default()));
    let raised = shown(&develop(&dng(&light, 2.0), &DevelopOptions { exposure: 2.0, ..Default::default() }));
    assert_close(&raised, &normal, 0.5);
}

/// A straight line is a curve too: the file asks for no change of tone.
#[test]
fn a_curve_in_the_file_is_used_instead() {
    let light = [0.05, 0.18, 0.5];
    let mut spec = dng(&light, 0.0);
    spec.tone_curve = Some(vec![0.0, 0.0, 1.0, 1.0]);
    let got = shown(&develop(&spec, &DevelopOptions::default()));
    let plain: Vec<f64> = light.iter().map(|v: &f64| 255.0 * (1.055 * v.powf(1.0 / 2.4) - 0.055)).collect();
    assert_close(&got, &plain, 1.0);
}

/// The dialog's preview of Exposure on the developed picture is what Open develops: before the curve, whether it raises
/// or lowers, up to the highlights the curve keeps apart.
#[test]
fn the_previews_exposure_agrees_with_the_develop() {
    let sensor = decode(&dng(&[0.02, 0.05, 0.18, 0.5, 1.0], 0.0).build(), &Limits::default()).unwrap();
    let plain = develop_sensor(&sensor, &DevelopOptions::default()).unwrap();
    for exposure in [-2.0, -0.5, 1.0, 2.0] {
        let developed = develop_sensor(&sensor, &DevelopOptions { exposure, ..Default::default() }).unwrap();
        let mut px: Vec<[f32; 4]> =
            plain.rgb.as_chunks::<3>().0.iter().map(|p| [f32::from(p[0]) / 65535.0, f32::from(p[1]) / 65535.0, f32::from(p[2]) / 65535.0, 1.0]).collect();
        let gains = [exposure.exp2() as f32; 3];
        crate::retone_with_gains(&mut px, plain.width as usize, plain.height as usize, &sensor.tone_curve, gains, Tone::NEUTRAL);
        let preview = Developed { rgb: px.iter().flat_map(|p| [0, 1, 2].map(|k| (p[k] * 65535.0).round() as u16)).collect(), ..developed.clone() };
        assert_close(&shown(&preview), &shown(&developed), 1.0);
    }
}

/// The dialog's preview takes the curve off the developed picture and puts it back on, highlights included.
#[test]
fn the_previews_retone_agrees_with_the_develop() {
    let light = [0.02, 0.18, 0.5, 1.0, 2.0, 4.0];
    let spec = dng(&light, 0.0);
    let sensor = decode(&spec.build(), &Limits::default()).unwrap();
    let plain = develop_sensor(&sensor, &DevelopOptions::default()).unwrap();
    let tone = Tone { highlights: -100.0, ..Tone::NEUTRAL };
    let developed = develop_sensor(&sensor, &DevelopOptions { tone, ..Default::default() }).unwrap();
    let mut px: Vec<[f32; 4]> =
        plain.rgb.as_chunks::<3>().0.iter().map(|p| [f32::from(p[0]) / 65535.0, f32::from(p[1]) / 65535.0, f32::from(p[2]) / 65535.0, 1.0]).collect();
    retone(&mut px, plain.width as usize, plain.height as usize, &sensor.tone_curve, tone);
    let preview = Developed { rgb: px.iter().flat_map(|p| [0, 1, 2].map(|k| (p[k] * 65535.0).round() as u16)).collect(), ..developed.clone() };
    let (preview, developed) = (shown(&preview), shown(&developed));
    assert_close(&preview, &developed, 1.0);
    assert!(developed[5] < shown(&plain)[5] - 1.0, "Highlights brings the brightest patch down: {developed:.1?}");
}
