use craft::ui::runtime::env::{UnitKind, Units};
use photocraft_engine::prefs::{Unit, UnitsAndRulers};

pub mod kys_import;
pub mod prefs_ui;
pub(super) mod pressure_curve_ui;

/// The framework's unit for a length unit of the preferences: the one mapping between the two.
pub(crate) fn unit_kind(u: Unit) -> UnitKind {
    match u {
        Unit::Pixels => UnitKind::Pixels,
        Unit::Inches => UnitKind::Inches,
        Unit::Centimeters => UnitKind::Centimetres,
        Unit::Millimeters => UnitKind::Millimetres,
        Unit::Points => UnitKind::Points,
        Unit::Picas => UnitKind::Picas,
        Unit::Percent => UnitKind::Percent,
    }
}

/// A length of `px` document pixels as a smart guide's label shows it: in the ruler unit, percent of `extent`, with the
/// number written as the system's region does ("9,88 cm", #28935).
pub(crate) fn ruler_length(units: &Units, prefs: &UnitsAndRulers, px: f64, dpi: f64, extent: f64) -> String {
    let unit = prefs.rulers;
    // An exact half rounds away from zero, as the other ruler readouts do; the region's format alone would round it to even.
    let scale = 10f64.powi(unit.decimals() as i32);
    let value = (unit.from_px(px, dpi, extent, prefs.point_size.per_inch()) * scale).round() / scale;
    format!("{} {}", units.number_ungrouped(value, 0..=unit.decimals()), unit.suffix())
}
