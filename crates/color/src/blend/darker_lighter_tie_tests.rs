//! Darker Color and Lighter Color compare whole-level luminosities of 8-bit pixels (#17533).

use super::{BlendMode, blend_rgb, blend_rgb_8bit};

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
fn deeper_pixels_keep_the_unrounded_compare() {
    // Within one whole level of the base, but not equal to it.
    let (base, source) = (rgb8([128, 128, 128]), rgb8([79, 140, 201]));
    assert_eq!(blend_rgb_8bit(BlendMode::LighterColor, base, source), base);
    assert_eq!(blend_rgb(BlendMode::LighterColor, base, source), source);
}
