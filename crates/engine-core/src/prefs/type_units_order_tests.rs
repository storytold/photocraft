use super::{TypeUnit, choices};

#[test]
fn type_units_list_pixels_points_millimeters() {
    assert_eq!(choices("unitsAndRulers.typeUnits"), Some(&["pixels", "points", "mm"][..]));
}

#[test]
fn type_units_default_stays_points_and_names_round_trip() {
    assert_eq!(TypeUnit::default(), TypeUnit::Points);
    assert_eq!(TypeUnit::parse("points"), Some(TypeUnit::Points));
    assert_eq!(TypeUnit::parse("pixels"), Some(TypeUnit::Pixels));
    assert_eq!(TypeUnit::parse("mm"), Some(TypeUnit::Millimeters));
}
