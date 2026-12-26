//! Darker Color and Lighter Color compare whole-level luminosities in RGB/8 (#17533) and ink luminosities in CMYK.

use super::{BlendMode, blend_inks, blend_rgb, blend_rgb_8bit};

fn rgb8(c: [u8; 3]) -> [f32; 3] {
    c.map(|v| f32::from(v) / 255.0)
}

/// Whether Darker Color and Lighter Color take the source on 8-bit pixels.
fn takes_source(base: [u8; 3], source: [u8; 3]) -> (bool, bool) {
    let (cb, cs) = (rgb8(base), rgb8(source));
    let took = |mode| {
        let out = blend_rgb_8bit(mode, cb, cs);
        assert!(out == cb || out == cs, "the whole pixel is picked");
        out == cs
    };
    (took(BlendMode::DarkerColor), took(BlendMode::LighterColor))
}

#[test]
fn bands_switch_where_the_whole_levels_differ() {
    // Source pixels either side of each mode's switch, over the three bases of #17533.
    let bands = [
        ([128, 128, 128], [77, 139, 202], [78, 139, 202], [79, 140, 201], [80, 140, 201]),
        ([200, 100, 50], [69, 135, 206], [69, 136, 206], [71, 136, 205], [71, 137, 205]),
        ([40, 160, 90], [53, 129, 212], [54, 129, 212], [55, 129, 212], [55, 130, 212]),
    ];
    for (base, last_darker, first_tie, last_tie, first_lighter) in bands {
        assert_eq!(takes_source(base, last_darker), (true, false), "{base:?} {last_darker:?}");
        assert_eq!(takes_source(base, first_tie), (false, false), "{base:?} {first_tie:?}");
        assert_eq!(takes_source(base, last_tie), (false, false), "{base:?} {last_tie:?}");
        assert_eq!(takes_source(base, first_lighter), (false, true), "{base:?} {first_lighter:?}");
    }
}

#[test]
fn a_fractional_backdrop_rounds_its_luminosity_not_its_channels() {
    // The backdrop of psd-tools lighter-color.psd at (27, 44), between its half-transparent
    // layers: luminosity 75.3 levels, below red's 76.5. Rounding each channel first (G 98.5 to 99)
    // made it a tie at 76, and the base was kept where Photoshop takes the red (#24420).
    let (base, red) = ([0.0, 0.386_368_42, 0.613_631_55], [1.0, 0.0, 0.0]);
    assert_eq!(blend_rgb_8bit(BlendMode::LighterColor, base, red), red);
    assert_eq!(blend_rgb_8bit(BlendMode::DarkerColor, base, red), base);
}

#[test]
fn a_half_level_luminosity_rounds_down() {
    // (153, 105, 15) is exactly 109.5 levels, so it rounds down to 109 and grey 110 is lighter.
    let grey = rgb8([110, 110, 110]);
    let base = rgb8([153, 105, 15]);
    assert_eq!(blend_rgb_8bit(BlendMode::LighterColor, base, grey), grey);
    assert_eq!(blend_rgb_8bit(BlendMode::DarkerColor, base, grey), base);
    // (154, 104, 18) is 109.54 levels and rounds up to 110: a tie with grey 110 keeps the base.
    let base = rgb8([154, 104, 18]);
    assert_eq!(blend_rgb_8bit(BlendMode::LighterColor, base, grey), base);
    assert_eq!(blend_rgb_8bit(BlendMode::DarkerColor, base, grey), base);
}

#[test]
fn deeper_pixels_keep_the_unrounded_compare() {
    // Within one whole level of the base, but not equal to it.
    let (base, source) = (rgb8([128, 128, 128]), rgb8([79, 140, 201]));
    assert_eq!(blend_rgb_8bit(BlendMode::LighterColor, base, source), base);
    assert_eq!(blend_rgb(BlendMode::LighterColor, base, source), source);
}

#[test]
fn equal_ink_luminosities_keep_the_backdrop() {
    let tied = |a, b| {
        for (base, source) in [(a, b), (b, a)] {
            assert_eq!(blend_inks(BlendMode::DarkerColor, base, source), base);
            assert_eq!(blend_inks(BlendMode::LighterColor, base, source), base);
        }
    };
    // Both complemented 8-bit colours have 30 C + 59 M + 11 Y = 17476, with the same K.
    let ink8 = |ink: [u8; 4]| ink.map(|v| 1.0 - f32::from(v) / 255.0);
    tied(ink8([0, 136, 0, 0]), ink8([255, 0, 34, 0]));
    // Different K values cancel the channel weights: 30 × 53100 = 59 × 27000.
    let (a, b) = ([65535u16, 0, 0, 53100], [0u16, 65535, 0, 27000]);
    let direct = |v| f32::from(v) / 65535.0;
    let complemented = |v| 1.0 - direct(u16::MAX - v);
    tied(a.map(direct), b.map(direct));
    tied(a.map(complemented), b.map(complemented));
}

#[test]
fn ink_comparison_keeps_small_differences() {
    // 30000² is one more than (30000 − 1) × (30000 + 1).
    let level = |v| f32::from(v) / 65535.0;
    let base = [1000u16, 0, 0, 30000].map(level);
    let darker = [998u16, 1, 0, 30001].map(level);
    assert_eq!(blend_inks(BlendMode::DarkerColor, base, darker), darker);
    assert_eq!(blend_inks(BlendMode::LighterColor, darker, base), base);
    // A fractional value close to paper stays distinct from the nearest stored level.
    let paper = [1.0; 4];
    let tint = [1.0, 1.0, 1.0, 1.0f32.next_down()];
    assert_eq!(blend_inks(BlendMode::DarkerColor, paper, tint), tint);
    assert_eq!(blend_inks(BlendMode::LighterColor, tint, paper), paper);
}
