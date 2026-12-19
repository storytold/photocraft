//! #25750: a Levels record whose input range is empty or reversed is a threshold. The engine
//! stores a script's crossing pair as an equal pair at the input white point; [`levels_q`] steps
//! there (0 at and below it, 1 above), and [`levels_float`] does the same at 32 bit instead of
//! stretching by an almost zero range (which the gamma blew past f32 into inf and NaN).

use super::*;
use photocraft_geom::Rect;

/// A threshold record at `level` (in 0..255 units, may be outside), as the engine stores it.
fn threshold(level: f32, gamma: f32) -> Adjustment {
    let w = level / 255.0;
    let master = LevelsChannel { in_black: w, in_white: w, gamma, ..LevelsChannel::default() };
    Adjustment::Levels { master, per_channel: Default::default(), space: ToneSpace::Rgb, black: LevelsChannel::default() }
}

/// A 0..255 ramp through the compositor's adjustment path at `depth`.
fn ramp(adj: &Adjustment, depth: SampleType) -> Vec<f32> {
    let mut b = Buffer::filled(Rect::new(0, 0, 256, 1), [0.0, 0.0, 0.0, 1.0]);
    for (x, p) in b.px.iter_mut().enumerate() {
        let v = x as f32 / 255.0;
        *p = [v, v, v, 1.0];
    }
    apply_depth(adj, &mut b, Transfer::Srgb, Some(depth));
    b.px.iter().map(|p| p[0]).collect()
}

fn levels8(adj: &Adjustment) -> Vec<u32> {
    ramp(adj, SampleType::U8).iter().map(|v| (v * 255.0).round() as u32).collect()
}

#[test]
fn an_equal_pair_is_a_threshold_at_that_level_in_8_bit() {
    let out = levels8(&threshold(128.0, 1.0));
    assert!(out[..=128].iter().all(|&v| v == 0), "{out:?}");
    assert!(out[129..].iter().all(|&v| v == 255), "{out:?}");
}

#[test]
fn a_threshold_at_50_covers_the_measured_48_to_64_gap() {
    let out = levels8(&threshold(50.0, 1.0));
    assert!(out[..=48].iter().all(|&v| v == 0), "{out:?}");
    assert!(out[64..].iter().all(|&v| v == 255), "{out:?}");
}

#[test]
fn a_fractional_threshold_turns_the_next_level_white() {
    // A script can pass 128.75: 128 is at or below it, 129 above.
    let out = levels8(&threshold(128.75, 1.0));
    assert!(out[..=128].iter().all(|&v| v == 0), "{out:?}");
    assert!(out[129..].iter().all(|&v| v == 255), "{out:?}");
}

#[test]
fn a_16_bit_threshold_steps_on_16_bit_samples() {
    // Samples a quarter level either side of 128.75 (16-bit steps are 1/128 level).
    let adj = threshold(128.75, 1.0);
    let at = |level: f32| {
        let mut b = Buffer::filled(Rect::new(0, 0, 1, 1), [level / 255.0, 0.0, 0.0, 1.0]);
        apply_depth(&adj, &mut b, Transfer::Srgb, Some(SampleType::U16));
        b.px[0][0]
    };
    assert_eq!((at(128.5), at(129.0)), (0.0, 1.0));
}

#[test]
fn a_threshold_below_black_turns_every_level_white() {
    let out = levels8(&threshold(-20.0, 1.0));
    assert!(out.iter().all(|&v| v == 255), "{out:?}");
}

#[test]
fn float_levels_steps_at_the_black_point_of_an_empty_or_reversed_range() {
    let equal = LevelsChannel { in_black: 0.5, in_white: 0.5, gamma: 0.01, ..LevelsChannel::default() };
    assert_eq!((levels_float(&equal, 0.5), levels_float(&equal, 0.51), levels_float(&equal, 0.2)), (0.0, 1.0, 0.0));
    let reversed = LevelsChannel { in_black: 0.8, in_white: 0.2, gamma: 9.99, out_black: 0.1, out_white: 0.9 };
    let (at, above) = (levels_float(&reversed, 0.8), levels_float(&reversed, 0.81));
    assert!((at - 0.1).abs() < 1e-6 && (above - 0.9).abs() < 1e-6, "as levels_q, which steps at the black point: {at}, {above}");
}

#[test]
fn no_threshold_gives_nan_at_8_16_or_32_bit() {
    for depth in [SampleType::U8, SampleType::U16, SampleType::F32] {
        for level in [-1e6, -20.0, 0.0, 50.0, 128.0, 255.0, 300.0, 1e6] {
            for gamma in [0.01, 1.0, 9.99] {
                let out = ramp(&threshold(level, gamma), depth);
                assert!(out.iter().all(|v| v.is_finite()), "{depth:?} at {level}, gamma {gamma}: {out:?}");
            }
        }
    }
}
