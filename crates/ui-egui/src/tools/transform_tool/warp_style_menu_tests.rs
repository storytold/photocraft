//! #12500: the Warp style menu starts at Custom (no None), in the reference's order: Custom, the
//! fifteen presets, Cylinder. A warp opened as None shows as Custom; over type a None warp keeps
//! its own reading.

use super::*;

const ORDER: [WarpStyle; 17] = [
    WarpStyle::Custom,
    WarpStyle::Arc,
    WarpStyle::ArcLower,
    WarpStyle::ArcUpper,
    WarpStyle::Arch,
    WarpStyle::Bulge,
    WarpStyle::ShellLower,
    WarpStyle::ShellUpper,
    WarpStyle::Flag,
    WarpStyle::Wave,
    WarpStyle::Fish,
    WarpStyle::Rise,
    WarpStyle::Fisheye,
    WarpStyle::Inflate,
    WarpStyle::Squeeze,
    WarpStyle::Twist,
    WarpStyle::Cylinder,
];

#[test]
fn the_list_starts_at_custom_and_has_no_none() {
    let keys: Vec<String> = style_entries(false).into_iter().map(|e| e.key).collect();
    assert_eq!(keys, ORDER.map(|s| s.id().to_string()));
}

#[test]
fn a_warp_opened_as_none_shows_as_custom() {
    let b = [0.0, 0.0, 40.0, 20.0];
    assert_eq!(warp_values(&SessionWarp::new(Warp::none(b), false)).style, WarpStyle::Custom.id());
    // Over type None is Warp Text's own style, not an untouched grid.
    assert_eq!(warp_values(&SessionWarp::new(Warp::none(b), true)).style, WarpStyle::None.id());
}
