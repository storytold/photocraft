//! Photo Filter presets: the Deep Emerald entry and the colour the `filter` parameter applies (#25858).

use super::*;

fn deep_emerald() -> [u8; 3] {
    PHOTO_FILTERS.iter().find(|f| f.0 == "deepEmerald").map(|f| f.2).unwrap()
}

#[test]
fn deep_emerald_is_pure_green_above_the_old_value() {
    let [r, g, b] = deep_emerald();
    assert_eq!((r, b), (0, 0));
    assert!(g > 140, "green was {g}");
}

#[test]
fn filter_parameter_applies_the_table_colour() {
    let a = from_params("photoFilter", &json!({"filter": "deepEmerald"}), None, ColorMode::Rgb).unwrap();
    match a {
        Adjustment::PhotoFilter { color, .. } => assert_eq!(color, deep_emerald().map(|v| f32::from(v) / 255.0)),
        other => panic!("{other:?}"),
    }
}
