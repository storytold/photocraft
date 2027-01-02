//! Stored Levels channel records on a partial edit that does not name their channel: one
//! outside the documented ranges is clamped, as the composite record already is, and a
//! legitimate imported record inside them is kept verbatim.

use super::*;

#[test]
fn an_unnamed_channel_record_is_clamped_like_the_composite() {
    // A hostile file's `levl` words are unbounded 16-bit values: this red record is what
    // 65535/10/65535/0/65535 reads as. Editing only the composite gamma must not keep it.
    let hostile = LevelsChannel { in_black: 65535.0 / 255.0, in_white: 10.0 / 255.0, gamma: 655.35, out_black: 0.0, out_white: 65535.0 / 255.0 };
    let valid = LevelsChannel { in_black: 0.25, in_white: 0.75, gamma: 1.25, out_black: 0.125, out_white: 0.875 };
    let base = Adjustment::Levels {
        master: LevelsChannel::default(),
        per_channel: [hostile, valid.clone(), LevelsChannel::default()],
        space: ToneSpace::Rgb,
        black: LevelsChannel::default(),
    };
    let edited = from_params("levels", &json!({"gamma": 1.2}), Some(&base), ColorMode::Rgb).unwrap();
    let Adjustment::Levels { master, per_channel, .. } = &edited else { panic!("not Levels: {edited:?}") };
    assert_eq!(master.gamma, 1.2, "the named composite edit still applies");
    assert_eq!(
        per_channel[0],
        LevelsChannel { in_black: 253.0 / 255.0, in_white: 1.0, gamma: 9.99, out_black: 0.0, out_white: 1.0 },
        "the unnamed red record is held to the documented ranges, input range included"
    );
    assert_eq!(per_channel[1], valid, "a stored record inside the ranges is kept as it was");
    assert_eq!(to_params(&edited)["red"]["inBlack"], json!(253.0), "the params read back inside their schema");
}

#[test]
fn an_unnamed_cmyk_black_record_is_clamped_too() {
    // Inverted input levels and a zero gamma in the black record, edited via the composite.
    let black = LevelsChannel { in_black: 200.0 / 255.0, in_white: 100.0 / 255.0, gamma: 0.0, out_black: 0.0, out_white: 1.0 };
    let base = Adjustment::Levels { master: LevelsChannel::default(), per_channel: Default::default(), space: ToneSpace::Cmyk, black };
    let edited = from_params("levels", &json!({"inBlack": 5}), Some(&base), ColorMode::Cmyk).unwrap();
    let Adjustment::Levels { black, .. } = &edited else { panic!("not Levels: {edited:?}") };
    assert!((black.in_black * 255.0 - 200.0).abs() < 1e-3, "the stored black point is kept: {black:?}");
    assert!((black.in_white * 255.0 - 202.0).abs() < 1e-3, "the white point moves to keep the two-level input range: {black:?}");
    assert_eq!(black.gamma, 0.01, "a stored zero gamma is held at the documented minimum");
}

#[test]
fn a_partial_edit_preserves_legitimate_imported_levels_records() {
    // Records as `levels_rec` reads a legitimate PSD `levl` block: input/output words over
    // 255, gamma hundredths over 100. A typical record, an input range at the documented
    // ceiling with the largest gamma, and the narrowest input range with the smallest gamma (and
    // inverted output levels, which are in range) must all survive an edit that names only
    // the composite gamma, exactly as stored.
    let rec = |in_black: f32, in_white: f32, out_black: f32, out_white: f32, gamma: f32| LevelsChannel {
        in_black: in_black / 255.0,
        in_white: in_white / 255.0,
        gamma: gamma / 100.0,
        out_black: out_black / 255.0,
        out_white: out_white / 255.0,
    };
    let master = rec(10.0, 240.0, 0.0, 255.0, 120.0);
    let channels = [rec(20.0, 235.0, 5.0, 250.0, 125.0), rec(253.0, 255.0, 0.0, 255.0, 999.0), rec(1.0, 3.0, 255.0, 0.0, 1.0)];
    let base = Adjustment::Levels { master: master.clone(), per_channel: channels.clone(), space: ToneSpace::Rgb, black: LevelsChannel::default() };
    let edited = from_params("levels", &json!({"gamma": 1.35}), Some(&base), ColorMode::Rgb).unwrap();
    let Adjustment::Levels { master: edited_master, per_channel, .. } = &edited else { panic!("not Levels: {edited:?}") };
    assert_eq!(*edited_master, LevelsChannel { gamma: 1.35, ..master }, "only the named composite gamma changes");
    assert_eq!(per_channel, &channels, "legitimate imported channel records are kept verbatim");
}
