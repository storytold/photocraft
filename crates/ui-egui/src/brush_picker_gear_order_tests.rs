//! #25082: the library block of the picker's gear menu reads Append Default Brushes…, Import Brushes…, Export
//! Selected Brushes…, as the reference application orders it.

use egui_kittest::kittest::{NodeT, Queryable};

use super::rig::{canvas, click_at, names};
use crate::state::Tool;

#[test]
fn append_default_comes_before_import_and_export_selected_after_it() {
    let mut h = canvas(Tool::Brush);
    let gear = h.get_by_label("Brush Preset Options").rect();
    click_at(&mut h, gear.center());
    let order = names(&h);
    let at = |name: &str| order.iter().position(|n| n == name).unwrap_or_else(|| panic!("{name} in the gear menu: {order:?}"));
    let (append, import, export) = (at("Append Default Brushes…"), at("Import Brushes…"), at("Export Selected Brushes…"));
    assert!(append < import && import < export, "Append Default, Import, Export Selected: {order:?}");
    // The view block before it is unchanged.
    assert!(at("Show Recent Brushes") < append, "the library block follows the view block");
    let top = |name: &str| h.get_by_label(name).rect().top();
    assert!(top("Append Default Brushes…") < top("Import Brushes…"), "Append Default is drawn above Import");
}
