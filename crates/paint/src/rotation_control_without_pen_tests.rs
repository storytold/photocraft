//! #17755: absent rotation is full Mixer Wetness/Mix input, while a measured 0° is zero input.

use photocraft_color::PixelFormat;
use photocraft_geom::Rect;
use photocraft_raster::Surface;
use serde_json::json;

use crate::dynamics::{StepInput, control_angle, control_value};
use crate::mixer::{MixerState, apply_mixer_stroke};
use crate::{BrushSettings, Control, Dynamic, ResponseCurve, Smoothing, Stroke, StrokePoint, Transfer, dabs};

fn brush(control: Control) -> BrushSettings {
    let dynamic = Dynamic::controlled(control);
    BrushSettings {
        size: 20.0,
        hardness: 1.0,
        pressure_size: false,
        pressure_opacity: false,
        smoothing: Smoothing { enabled: false, ..Default::default() },
        transfer: Transfer { enabled: true, wetness: dynamic, mix: dynamic, ..Default::default() },
        ..Default::default()
    }
}

fn stroke(brush: BrushSettings, point: StrokePoint) -> Stroke {
    Stroke { brush, points: vec![point, StrokePoint { x: 100.0, time: 32.0, ..point }] }
}

#[test]
fn serialization_distinguishes_missing_rotation_from_explicit_zero() {
    let absent: StrokePoint = serde_json::from_value(json!({"x": 20, "y": 32})).unwrap();
    let zero: StrokePoint = serde_json::from_value(json!({"x": 20, "y": 32, "rotation": 0})).unwrap();
    assert_eq!(absent.rotation, zero.rotation);
    assert_eq!(absent.rotation_present, Some(false));
    assert_eq!(zero.rotation_present, Some(true));
    for point in [absent, zero, StrokePoint { rotation: 90.0, rotation_present: Some(true), ..zero }] {
        let wire = serde_json::to_value(point).unwrap();
        assert_eq!(serde_json::from_value::<StrokePoint>(wire).unwrap(), point);
    }
    let legacy_mouse: StrokePoint = serde_json::from_value(json!({"pressure": 1, "pressurePresent": false, "rotation": 0})).unwrap();
    assert!(legacy_mouse.rotation_present == Some(false), "older mouse records padded the absent axis with zero");
    let explicit_zero: StrokePoint = serde_json::from_value(json!({"pressurePresent": false, "rotation": 0, "rotationPresent": true})).unwrap();
    assert!(explicit_zero.rotation_present == Some(true), "explicit rotation provenance takes precedence");
    assert!(serde_json::from_value::<StrokePoint>(json!({"rotation": null})).is_err());
    assert!(serde_json::from_value::<StrokePoint>(json!({"rotationPresent": "false"})).is_err());
}

#[test]
fn absent_rotation_keeps_wetness_and_mix_and_measured_angles_scale_them() {
    let mouse = StrokePoint::without_pressure(20.0, 32.0);
    let missing = dabs(&stroke(brush(Control::Rotation), mouse));
    let off = dabs(&stroke(brush(Control::Off), mouse));
    assert!(!missing.is_empty());
    assert_eq!(missing, off);
    for rotation in [0.0, 45.0, 90.0, 180.0, 270.0] {
        let point = StrokePoint { rotation, rotation_present: Some(true), ..mouse };
        let actual = dabs(&stroke(brush(Control::Rotation), point));
        for dab in actual {
            for value in [dab.wet, dab.mix] {
                assert!((value - rotation / 360.0).abs() < 1e-6, "{rotation}°: {value}");
            }
        }
    }
    let legacy = StrokePoint { rotation: 90.0, ..mouse };
    assert!(dabs(&stroke(brush(Control::Rotation), legacy)).iter().all(|d| d.mix == 0.25), "existing Rust callers with a nonzero reading keep it");
}

#[test]
fn absent_rotation_matches_off_with_transfer_curves_minimums_and_jitter() {
    let point = StrokePoint::without_pressure(20.0, 32.0);
    let dynamic = Dynamic { control: Control::Rotation, jitter: 0.4, minimum: 0.2, curve: ResponseCurve::new(&[[0.0, 0.0], [1.0, 0.4]]), ..Default::default() };
    let mut b = brush(Control::Rotation);
    b.transfer = Transfer { enabled: true, wetness: dynamic, mix: dynamic, ..Default::default() };
    let missing = dabs(&stroke(b.clone(), point));
    let off = Dynamic { control: Control::Off, ..dynamic };
    b.transfer = Transfer { enabled: true, wetness: off, mix: off, ..Default::default() };
    assert_eq!(missing, dabs(&stroke(b, point)), "missing hardware input still retains the configured jitter and minimum");
}

#[test]
fn mixer_pixels_without_rotation_match_off_at_all_rgba_depths() {
    let mouse = StrokePoint::without_pressure(20.0, 32.0);
    for format in [PixelFormat::RGBA8, PixelFormat::RGBA16, PixelFormat::RGBA32F] {
        let render = |control, point| {
            let mut surface = Surface::new(format);
            surface.fill_rect(Rect::new(0, 0, 120, 64), &[220.0 / 255.0, 30.0 / 255.0, 30.0 / 255.0, 1.0]);
            let mut b = brush(control);
            // Keep opacity and flow fixed while Mix and Wetness read rotation.
            b.transfer.opacity = Dynamic::default();
            b.transfer.flow = Dynamic::default();
            b.mixer.wet = 0.8;
            b.mixer.mix = 0.9;
            b.mixer.load = 1.0;
            let settings = b.mixer.clone();
            let mut state = MixerState::default();
            state.load([0.0, 0.0, 0.0, 1.0]);
            apply_mixer_stroke(&mut surface, None, &stroke(b, point), &settings, &mut state, None, false).unwrap();
            surface
        };
        let (missing, off) = (render(Control::Rotation, mouse), render(Control::Off, mouse));
        let region = Rect::new(0, 0, 120, 64);
        assert_eq!(missing.read_region(region), off.read_region(region), "{format:?}: same rendered stroke as Control Off");
        let zero = render(Control::Rotation, StrokePoint { rotation_present: Some(true), ..mouse });
        assert!(missing.rgba(60, 32)[0] > zero.rgba(60, 32)[0], "{format:?}: measured zero keeps the black load while absent rotation mixes the red canvas");
    }
}

#[test]
fn smoothing_and_spacing_keep_the_rotation_presence() {
    for present in [false, true] {
        let mut b = brush(Control::Rotation);
        b.smoothing = Smoothing { enabled: true, amount: 0.5, catch_up_on_end: true, ..Default::default() };
        let point = StrokePoint { rotation_present: Some(present), ..StrokePoint::without_pressure(20.0, 32.0) };
        let actual = dabs(&stroke(b, point));
        assert!(!actual.is_empty());
        assert!(actual.iter().all(|d| d.mix == if present { 0.0 } else { 1.0 }));
    }
}

#[test]
fn dab_angle_and_non_transfer_rotation_scalars_keep_their_rules() {
    let point = StrokePoint::without_pressure(20.0, 32.0);
    let step = StepInput { point, direction: 0.0, initial_direction: 0.0, step: 0, path: 0.0, timed: false };
    assert_eq!(control_angle(Control::Rotation, 25, &step), 0.0);
    assert_eq!(control_value(Control::Rotation, 25, &step), 0.0, "the shared shape/scatter/colour/texture scalar keeps its original rule");
    let step = StepInput { point: StrokePoint { rotation: 90.0, rotation_present: Some(true), ..point }, ..step };
    assert_eq!(control_angle(Control::Rotation, 25, &step), 90.0);
    assert_eq!(control_value(Control::Rotation, 25, &step), 0.25);
    let mut b = brush(Control::Off);
    b.transfer.opacity = Dynamic::controlled(Control::Rotation);
    let opacity = dabs(&stroke(b.clone(), point));
    assert!(!opacity.is_empty());
    assert!(opacity.iter().all(|d| d.opacity == 0.0 && d.alpha == 1.0), "Opacity retains its own Rotation behavior (#17757)");
    b.transfer.opacity = Dynamic::default();
    b.transfer.flow = Dynamic::controlled(Control::Rotation);
    let flow = dabs(&stroke(b, point));
    assert!(!flow.is_empty());
    assert!(flow.iter().all(|d| d.opacity == 1.0 && d.alpha == 0.0), "Flow is carried by Dab::alpha and retains its Rotation behavior (#17757)");
}

#[test]
fn smoothing_restores_mixer_fallback_when_a_measured_zero_reading_goes_absent() {
    use crate::dynamics::{DabBuilder, Smoother};
    for pulled_string in [false, true] {
        let b = brush(Control::Rotation);
        let cfg = Smoothing { enabled: true, amount: 0.5, pulled_string, ..Default::default() };
        let mut smoother = Smoother::new(&cfg, 1.0);
        let zero = StrokePoint { rotation_present: Some(true), ..StrokePoint::new(20.0, 32.0, 0.6) };
        let absent = StrokePoint { x: 400.0, time: 32.0, rotation_present: Some(false), ..zero };
        // Timed smoothing lags by one sample: a step heads to the sample before the newest one.
        // Feed each reading twice and check the steps that head to it.
        let mut settle = |p: StrokePoint| {
            let mut points = Vec::new();
            smoother.push(p, &mut points);
            points.clear();
            smoother.push(StrokePoint { x: p.x + 200.0, time: p.time + 16.0, ..p }, &mut points);
            points
        };
        let points = settle(zero);
        assert!(!points.is_empty());
        assert!(points.iter().all(|p| p.rotation_present == Some(true)));
        let points = settle(absent);
        assert!(!points.is_empty());
        assert!(points.iter().all(|p| p.rotation_present == Some(false) && p.rotation == 0.0 && p.pressure_present));
        let mut builder = DabBuilder::new(&b);
        let mut dabs = Vec::new();
        for point in points {
            builder.build(&StepInput { point, direction: 0.0, initial_direction: 0.0, step: 0, path: 0.0, timed: false }, &mut dabs);
        }
        assert!(!dabs.is_empty());
        assert!(dabs.iter().all(|dab| dab.wet == 1.0 && dab.mix == 1.0), "absent input restores configured Wetness/Mix");
        let points = settle(StrokePoint { x: 800.0, time: 64.0, ..zero });
        assert!(!points.is_empty());
        assert!(points.iter().all(|p| p.rotation_present == Some(true) && p.rotation == 0.0));
        dabs.clear();
        for point in points {
            builder.build(&StepInput { point, direction: 0.0, initial_direction: 0.0, step: 0, path: 0.0, timed: false }, &mut dabs);
        }
        assert!(dabs.iter().all(|dab| dab.wet == 0.0 && dab.mix == 0.0), "a new measured zero stays present");
    }
}

#[test]
fn explicit_absence_overrides_a_nonzero_residue_but_unknown_legacy_values_keep_their_rule() {
    let unknown = StrokePoint { rotation: 90.0, ..StrokePoint::without_pressure(20.0, 32.0) };
    let absent = StrokePoint { rotation_present: Some(false), ..unknown };
    assert!(dabs(&stroke(brush(Control::Rotation), unknown)).iter().all(|dab| dab.wet == 0.25 && dab.mix == 0.25));
    assert!(dabs(&stroke(brush(Control::Rotation), absent)).iter().all(|dab| dab.wet == 1.0 && dab.mix == 1.0));
    for point in [unknown, absent] {
        let wire = serde_json::to_value(point).unwrap();
        assert_eq!(serde_json::from_value::<StrokePoint>(wire).unwrap(), point);
        let step = StepInput { point, direction: 0.0, initial_direction: 0.0, step: 0, path: 0.0, timed: false };
        assert_eq!(control_value(Control::Rotation, 25, &step), 0.25, "other scalar dynamics retain numeric rotation");
    }
}

#[test]
fn brush_pose_rotation_still_drives_wetness_and_mix_for_a_mouse() {
    // Brush Pose stands in for the pen: its rotation is a reading, as before #17755.
    let mut b = brush(Control::Rotation);
    b.pose.enabled = true;
    b.pose.rotation = 90.0;
    // The canvas and the stroke commands mark a mouse point as having no rotation reading.
    let mouse = StrokePoint { rotation_present: Some(false), ..StrokePoint::without_pressure(20.0, 32.0) };
    let posed = dabs(&stroke(b.clone(), mouse));
    assert!(!posed.is_empty());
    assert!(posed.iter().all(|d| d.wet == 0.25 && d.mix == 0.25), "the pose's 90° gives a quarter of Wetness and Mix");
    b.pose.enabled = false;
    let unposed = dabs(&stroke(b, mouse));
    assert!(!unposed.is_empty());
    assert!(unposed.iter().all(|d| d.wet == 1.0 && d.mix == 1.0), "without the pose the mouse keeps the full values");
}
