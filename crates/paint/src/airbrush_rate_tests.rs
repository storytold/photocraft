//! #11886: with Airbrush on, a brush held still builds up at about ten dabs a second and a plain
//! click lays two dabs, as in Photoshop. Measured there with the default 13 px soft brush at Flow
//! 10 %, black on white: the dab centre reads 205 after a click and 26 after a 2 s hold, and 229
//! with Airbrush off however long the button is held.

use photocraft_color::PixelFormat;
use photocraft_raster::Surface;

use crate::dynamics::DabGenerator;
use crate::{BrushPreset, BrushSettings, Control, Dynamic, StrokePoint, Transfer, render_stroke};

fn brush(build_up: bool) -> BrushSettings {
    BrushSettings { size: 13.0, hardness: 0.0, flow: 0.1, pressure_size: false, build_up, color: [0.0, 0.0, 0.0, 1.0], ..BrushSettings::default() }
}

/// The 0–255 value at the dab centre over white after holding the button still for `ms`.
fn centre_after_hold(b: &BrushSettings, ms: f64) -> f32 {
    let a = StrokePoint { time: 0.0, ..StrokePoint::new(30.0, 30.0, 1.0) };
    let z = StrokePoint { time: ms, ..a };
    let mut s = Surface::new(PixelFormat::RGBA32F);
    render_stroke(&mut s, b, &[a, z], None, false, 1.0);
    255.0 * (1.0 - s.rgba(30, 30)[3])
}

#[test]
fn the_default_rate_is_ten_dabs_a_second() {
    assert_eq!(BrushSettings::default().build_up_rate, 10.0);
}

#[test]
fn a_click_lays_two_dabs() {
    let v = centre_after_hold(&brush(true), 0.0);
    assert!((v - 205.0).abs() <= 5.0, "{v}");
}

#[test]
fn a_two_second_hold_builds_up_to_the_reference_value() {
    let v = centre_after_hold(&brush(true), 2000.0);
    assert!((v - 26.0).abs() <= 8.0, "{v}");
}

#[test]
fn airbrush_off_keeps_one_dab_however_long_it_is_held() {
    for ms in [0.0, 500.0, 2000.0] {
        let v = centre_after_hold(&brush(false), ms);
        assert!((v - 229.0).abs() <= 3.0, "{ms} ms: {v}");
    }
}

#[test]
fn saved_airbrush_presets_default_to_the_legacy_rate() {
    for (source, build_up, rate) in [
        (r#"{"name":"Legacy Airbrush","brush":{"size":42,"buildUp":true}}"#, true, 20.0),
        (r#"{"name":"Custom Airbrush","brush":{"size":42,"buildUp":true,"buildUpRate":35}}"#, true, 35.0),
        (r#"{"name":"Regular Brush","brush":{"size":42}}"#, false, 10.0),
    ] {
        let preset: BrushPreset = serde_json::from_str(source).unwrap();
        assert_eq!(preset.brush.build_up, build_up);
        assert_eq!(preset.brush.size, 42.0);
        assert_eq!(preset.brush.build_up_rate, rate);
        assert_eq!(serde_json::to_value(&preset).unwrap()["brush"]["buildUpRate"], rate);
    }
    assert!(serde_json::from_str::<BrushPreset>(r#"{"name":"Invalid","brush":{"buildUp":true,"buildUpRate":null}}"#).is_err());
    let live: BrushSettings = serde_json::from_str(r#"{"buildUp":true}"#).unwrap();
    assert_eq!(live.build_up_rate, 10.0);
}

fn fade_dabs(build_up: bool, end: StrokePoint) -> Vec<(f64, f32)> {
    let brush = BrushSettings {
        size: 10.0,
        spacing: 1.0,
        flow: 1.0,
        build_up,
        transfer: Transfer { enabled: true, flow: Dynamic { control: Control::Fade, fade_steps: 2, ..Dynamic::default() }, ..Transfer::default() },
        ..BrushSettings::default()
    };
    let mut generator = DabGenerator::new(&brush, 1.0);
    let (mut dabs, mut dual) = (Vec::new(), Vec::new());
    generator.push(&[StrokePoint::new(10.0, 10.0, 1.0), end], &mut dabs, &mut dual);
    generator.finish(&mut dabs, &mut dual);
    dabs.into_iter().map(|dab| (dab.center.x, dab.alpha)).collect()
}

#[test]
fn the_extra_first_airbrush_dab_does_not_advance_movement_fade() {
    let end = StrokePoint::new(30.0, 10.0, 1.0);
    assert_eq!(fade_dabs(false, end), [(10.0, 1.0), (20.0, 0.5), (30.0, 0.0)]);
    assert_eq!(fade_dabs(true, end), [(10.0, 1.0), (10.0, 1.0), (20.0, 0.5), (30.0, 0.0)]);
}

#[test]
fn timed_airbrush_dabs_advance_fade_after_the_two_initial_dabs() {
    let end = StrokePoint { time: 200.0, ..StrokePoint::new(10.0, 10.0, 1.0) };
    assert_eq!(fade_dabs(true, end), [(10.0, 1.0), (10.0, 1.0), (10.0, 0.5), (10.0, 0.0)]);
}

/// Smoothing that holds the brush still while the pointer pauses (no Stroke Catch-Up) must not stop
/// Build-up: the brush stays put and the held time still builds paint there.
#[test]
fn a_held_press_builds_up_through_smoothing_without_catch_up() {
    let smoothed = BrushSettings { smoothing: crate::Smoothing { enabled: true, amount: 0.9, catch_up: false, ..Default::default() }, ..brush(true) };
    let click = centre_after_hold(&smoothed, 0.0);
    let held = centre_after_hold(&smoothed, 2000.0);
    assert!(held < click - 50.0, "a 2 s hold is darker than the click: {held} against {click}");
}

/// A sample the smoother rejects (non-finite position) is dropped, not turned into held time at the
/// brush position.
#[test]
fn a_rejected_sample_does_not_build_up_through_smoothing() {
    let smoothed = BrushSettings { smoothing: crate::Smoothing { enabled: true, amount: 0.9, catch_up: false, ..Default::default() }, ..brush(true) };
    let click = centre_after_hold(&smoothed, 0.0);
    let a = StrokePoint { time: 0.0, ..StrokePoint::new(30.0, 30.0, 1.0) };
    let bad = StrokePoint { time: 2000.0, ..StrokePoint::new(f64::NAN, 30.0, 1.0) };
    let mut s = Surface::new(PixelFormat::RGBA32F);
    render_stroke(&mut s, &smoothed, &[a, bad], None, false, 1.0);
    let after = 255.0 * (1.0 - s.rgba(30, 30)[3]);
    assert!(after > click - 5.0, "the rejected sample adds no build-up: {after} against {click}");
}

/// Smoothing's corner curve holds the arc to the newest brush position back until the next point.
/// A held brush must not hand the walker that position early: the arc would then be walked back
/// over and distance-spaced dabs laid twice along it.
#[test]
fn a_held_brush_with_the_corner_curve_does_not_walk_back_over_its_arc() {
    let smoothed = BrushSettings {
        size: 2.0,
        spacing: 1.0,
        // No timed dab falls within this drag: a segment's are laid after its distance-spaced
        // ones, which is not the walk back looked for here.
        build_up_rate: 0.1,
        smoothing: crate::Smoothing { enabled: true, amount: 0.5, catch_up: false, ..Default::default() },
        ..brush(true)
    };
    let mut generator = DabGenerator::new(&smoothed, 1.0);
    let (mut dabs, mut dual) = (Vec::new(), Vec::new());
    let points: Vec<StrokePoint> =
        (0..12).map(|i| StrokePoint { time: f64::from(i) * 16.0, ..StrokePoint::new(10.0 + f64::from(i) * 12.0, 30.0, 1.0) }).collect();
    for point in &points {
        generator.push(&[*point], &mut dabs, &mut dual);
    }
    generator.finish(&mut dabs, &mut dual);
    assert!(dabs.len() > 4, "{} dabs", dabs.len());
    // Dabs after the two initial ones are laid along a path that only moves forward (the brush is
    // dragged to the right).
    let back = dabs.windows(2).map(|w| w[0].center.x - w[1].center.x).fold(0.0, f64::max);
    assert!(back < 1e-6, "the dabs step back by {back}");
}

/// Build-up lays its timed dabs on top of the stroke's path: it must not turn the rounded corners
/// of a smoothed drag into straight chords.
#[test]
fn build_up_keeps_the_rounded_path_of_a_smoothed_drag() {
    // Coarse samples round a circle, far enough apart that a chord and its arc differ.
    let points: Vec<StrokePoint> = (0..10)
        .map(|i| {
            let (sin, cos) = (f64::from(i) * 0.6).sin_cos();
            StrokePoint { time: f64::from(i) * 16.0, ..StrokePoint::new(200.0 + 150.0 * cos, 200.0 + 150.0 * sin, 1.0) }
        })
        .collect();
    for amount in [0.0, 0.1] {
        let centres = |build_up: bool| {
            let brush = BrushSettings {
                size: 10.0,
                spacing: 0.5,
                build_up,
                // No timed dab falls within this drag, so only the path's dabs are laid.
                build_up_rate: 0.1,
                smoothing: crate::Smoothing { enabled: true, amount, ..Default::default() },
                ..BrushSettings::default()
            };
            let mut generator = DabGenerator::new(&brush, 1.0);
            let (mut dabs, mut dual) = (Vec::new(), Vec::new());
            for point in &points {
                generator.push(&[*point], &mut dabs, &mut dual);
            }
            generator.finish(&mut dabs, &mut dual);
            dabs.into_iter().map(|dab| (dab.center.x, dab.center.y)).collect::<Vec<_>>()
        };
        let (plain, airbrushed) = (centres(false), centres(true));
        // The airbrush's second first dab is the only difference.
        assert_eq!(airbrushed.len(), plain.len() + 1, "smoothing {amount}");
        for (a, b) in plain.iter().zip(&airbrushed[1..]) {
            assert!((a.0 - b.0).hypot(a.1 - b.1) < 1e-6, "smoothing {amount}: {b:?} is off the path at {a:?}");
        }
    }
}

/// A single late sample at the same place after a drag is a hold: its time must reach the walker
/// although it also draws the arc that was waiting.
#[test]
fn a_hold_after_a_smoothed_drag_builds_up_at_once() {
    let brush = BrushSettings { smoothing: crate::Smoothing { enabled: true, amount: 0.5, catch_up: false, ..Default::default() }, ..brush(true) };
    let dabs_after = |held_ms: f64| {
        // Three places, so an arc is still waiting when the pointer rests.
        let a = StrokePoint { time: 0.0, ..StrokePoint::new(10.0, 30.0, 1.0) };
        let b = StrokePoint { time: 16.0, ..StrokePoint::new(60.0, 30.0, 1.0) };
        let c = StrokePoint { time: 32.0, ..StrokePoint::new(110.0, 30.0, 1.0) };
        let mut generator = DabGenerator::new(&brush, 1.0);
        let (mut dabs, mut dual) = (Vec::new(), Vec::new());
        generator.push(&[a, b, c, StrokePoint { time: 32.0 + held_ms, ..c }], &mut dabs, &mut dual);
        dabs.len()
    };
    assert!(dabs_after(2000.0) > dabs_after(1.0) + 5);
}
