//! #28459: a stroke also starts where the current pixels are closer to white than Tolerance.

use super::*;

/// How many pixels one dab writes over `current` from `source` (both 0-255 RGB, then alpha 0-1).
fn written(source: [f32; 4], current: [f32; 4], tolerance: f32, white: Option<&[f32]>) -> [u32; 2] {
    let level = |[r, g, b, a]: [f32; 4]| [r / 255.0, g / 255.0, b / 255.0, a].repeat(16 * 16);
    let src = level(source);
    let dab = Dab { x: 8.5, y: 8.5, theta: 0.0, radius: 1.0, pressure: 1.0 };
    let strokes = [Stroke { first: 0, len: 1, start: [8.5, 8.5], sigma: 1.0 }];
    [false, true].map(|generated| {
        let mut dest = level(current);
        let mut p = StampParams {
            dest: &mut dest,
            dest_w: 16,
            dest_h: 16,
            dest_origin: (0, 0),
            src: &src,
            src_w: 16,
            src_h: 16,
            src_origin: (0, 0),
            ch: 4,
            dabs: std::slice::from_ref(&dab),
            hardness: 1.0,
            opacity: 1.0,
            flow: 1.0,
            tolerance,
            tile: 0,
            selection: None,
            lock_transparent: false,
            alpha: Some(3),
            white,
        };
        if generated { stamp_strokes(&mut p, &strokes, &TipShape::computed(1.0, 0.0), None) } else { stamp(&mut p) }.unwrap()
    })
}

/// Whether a stroke starts, the same for a plain dab and a generated stroke.
fn starts(source: [f32; 3], current: [f32; 3], tolerance: f32) -> bool {
    let opaque = |[r, g, b]: [f32; 3]| [r, g, b, 1.0];
    let [dab, stroke] = written(opaque(source), opaque(current), tolerance, Some(&[1.0; 3]));
    assert_eq!(dab > 0, stroke > 0, "dab and stroke agree: {source:?}, {current:?}, {tolerance}");
    stroke > 0
}

const GREY: [f32; 3] = [128.0; 3];

#[test]
fn measured_colours_over_a_grey_source_start_by_their_distance_to_white() {
    for (current, tolerance, paints) in [
        ([153.0; 3], 0.70, true),
        ([177.0, 157.0, 128.0], 0.70, true),
        ([98.0, 196.0, 196.0], 0.70, true),
        ([148.0; 3], 0.70, false),
        ([196.0, 137.0, 128.0], 0.70, false),
        ([255.0, 128.0, 128.0], 0.70, false),
        ([169.0; 3], 0.60, true),
        ([164.0; 3], 0.60, false),
        ([140.0; 3], 0.80, true),
        ([136.0; 3], 0.80, false),
    ] {
        assert_eq!(starts(GREY, current, tolerance), paints, "{current:?} at {tolerance}");
    }
}

#[test]
fn a_white_source_starts_strokes_everywhere() {
    for tolerance in [0.0, 0.30, 0.90] {
        for current in [[254.0; 3], [220.0; 3], [128.0; 3], [0.0; 3], [255.0, 0.0, 0.0], [40.0, 90.0, 140.0]] {
            assert!(starts([255.0; 3], current, tolerance), "{current:?} at {tolerance}");
        }
    }
}

#[test]
fn light_pixels_still_start_at_the_highest_tolerance() {
    assert!(starts([40.0, 90.0, 140.0], [228.0, 195.0, 119.0], 1.0));
}

#[test]
fn partly_transparent_light_pixels_are_close_to_white_too() {
    let white = [1.0f32; 3];
    let light = |a: f32| [240.0, 240.0, 240.0, a];
    let grey = |a: f32| [200.0, 200.0, 200.0, a];
    assert!(written(grey(1.0), light(1.0), 0.70, Some(&white)).iter().all(|&n| n > 0));
    for (source, current) in [(grey(1.0), light(0.9)), (grey(0.9), light(1.0)), (grey(0.9), light(0.9)), (grey(1.0), light(0.9996))] {
        assert!(written(source, current, 0.70, Some(&white)).iter().all(|&n| n > 0), "{source:?}, {current:?}");
        assert_eq!(written(source, current, 0.70, None), [0, 0], "{source:?}, {current:?}");
    }
}

#[test]
fn a_white_with_too_few_channels_leaves_the_rule_out() {
    assert_eq!(written([200.0, 200.0, 200.0, 1.0], [240.0, 240.0, 240.0, 1.0], 0.70, Some(&[1.0])), [0, 0]);
}
