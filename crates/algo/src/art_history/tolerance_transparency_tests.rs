//! #28460: Tolerance compares see-through pixels as they look over white.

use super::*;

const WHITE: [f32; 3] = [1.0; 3];

/// Pixels one generated stroke and one plain dab write over `current` from `source`.
fn written(source: [f32; 4], current: [f32; 4], tolerance: f32, white: Option<&[f32]>, lock_transparent: bool) -> [u32; 2] {
    written_from(&source.repeat(16 * 16), current, tolerance, white, lock_transparent)
}

fn written_from(src: &[f32], current: [f32; 4], tolerance: f32, white: Option<&[f32]>, lock_transparent: bool) -> [u32; 2] {
    let dab = Dab { x: 8.5, y: 8.5, theta: 0.0, radius: 1.0, pressure: 1.0 };
    let strokes = [Stroke { first: 0, len: 1, start: [8.5, 8.5], sigma: 1.0 }];
    [true, false].map(|generated| {
        let mut dest = current.repeat(16 * 16);
        let mut p = StampParams {
            dest: &mut dest,
            dest_w: 16,
            dest_h: 16,
            dest_origin: (0, 0),
            src,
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
            lock_transparent,
            alpha: Some(3),
            white,
        };
        if generated { stamp_strokes(&mut p, &strokes, &TipShape::computed(1.0, 0.0), None) } else { stamp(&mut p) }.unwrap()
    })
}

fn grey(level: f32, percent: f32) -> [f32; 4] {
    let v = level / 255.0;
    [v, v, v, percent / 100.0]
}

fn starts(source: [f32; 4], current: [f32; 4], tolerance: f32) -> bool {
    let [stroke, dab] = written(source, current, tolerance, Some(&WHITE), false);
    assert_eq!(stroke > 0, dab > 0, "stroke and dab agree: {source:?}, {current:?}, {tolerance}");
    stroke > 0
}

#[test]
fn black_pixels_over_an_opaque_source_start_by_what_shows_over_white() {
    for (tolerance, cases) in [
        (0.60, &[(0.0, true), (20.0, true), (40.0, true), (45.0, false)][..]),
        (0.40, &[(0.0, true), (50.0, true), (55.0, false), (90.0, false), (100.0, true)][..]),
    ] {
        for &(percent, paints) in cases {
            assert_eq!(starts(grey(64.0, 100.0), grey(0.0, percent), tolerance), paints, "{percent} % at {tolerance}");
        }
    }
}

#[test]
fn a_see_through_source_is_composited_too() {
    for (percent, paints) in [(0.0, true), (20.0, true), (25.0, false), (60.0, false), (65.0, true)] {
        assert_eq!(starts(grey(64.0, 50.0), grey(0.0, percent), 0.40), paints, "{percent} %");
    }
}

/// Fully transparent source pixels were not measured: a start that reaches some of them keeps the
/// distance to the source alone.
#[test]
fn a_start_beside_fully_transparent_source_pixels_leaves_the_near_white_rule_out() {
    let (source, light) = (grey(200.0, 100.0), grey(240.0, 100.0));
    assert!(starts(source, light, 0.70));
    let mut src = source.repeat(16 * 16);
    for (i, px) in src.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        if i % 16 < 7 {
            px.fill(0.0);
        }
    }
    assert_eq!(written_from(&src, light, 0.70, Some(&WHITE), false), [0, 0]);
    assert!(written_from(&src, light, 0.10, Some(&WHITE), false).iter().all(|&n| n > 0));
}

#[test]
fn locked_transparency_keeps_its_alpha_threshold() {
    let (source, current) = (grey(64.0, 100.0), grey(0.0, 45.0));
    assert!(!starts(source, current, 0.60));
    let locked = written(source, current, 0.60, Some(&WHITE), true);
    assert!(locked.iter().all(|&n| n > 0));
    assert_eq!(locked, written(source, current, 0.60, None, true));
}
