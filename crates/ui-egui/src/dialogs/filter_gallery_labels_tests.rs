//! #30060: the names of two Filter Gallery settings, and the percent sign of Scaling.

use super::*;

/// The setting `key` of a filter.
fn setting(filter: &str, key: &str) -> Param {
    PcCatalog.filter(filter).unwrap().params.into_iter().find(|p| p.key == key).unwrap_or_else(|| panic!("{filter} has no {key}"))
}

#[test]
fn the_names_and_the_unit_are_the_measured_ones() {
    for (filter, key, name) in [
        ("charcoal", "lightDarkBalance", "Light/Dark Balance"),
        ("graphicPen", "lightDarkBalance", "Light/Dark Balance"),
        ("stamp", "lightDarkBalance", "Light/Dark Balance"),
        ("cutout", "numberOfLevels", "Number of Levels"),
    ] {
        assert_eq!(setting(filter, key).label.as_str(), name, "{filter}");
    }
    for filter in ["conteCrayon", "glass", "roughPastels", "texturizer", "underpainting"] {
        let scaling = setting(filter, "scaling");
        assert_eq!(scaling.unit, Some(UnitKind::Percent), "{filter}");
        assert!(matches!(scaling.kind, ParamKind::Range { min, max, .. } if (min, max) == (50.0, 200.0)), "{filter}: the number stays the same");
    }
    // The others keep the name made from their key, and no unit.
    let edge = setting("cutout", "edgeSimplicity");
    assert_eq!((edge.label.as_str(), edge.unit), ("Edge Simplicity", None));
}
