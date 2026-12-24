//! #25080: the Brush Preset picker's controls show the reference application's tooltips: the closed chip on every
//! tool that has it, the angle and roundness widget, the + button, Size and Hardness.

use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT, Queryable};

use super::rig::{bar, canvas, drag, rect_of, tooltip_at};
use crate::state::Tool;

#[test]
fn the_chip_explains_itself_on_every_tool_that_shows_it() {
    for tool in [Tool::Brush, Tool::Pencil, Tool::Eraser, Tool::CloneStamp, Tool::HistoryBrush] {
        let mut h = bar(tool);
        let chip = rect_of(&h, Role::ComboBox, "Brush Preset picker").unwrap_or_else(|| panic!("{tool:?}: the chip"));
        let tips = tooltip_at(&mut h, chip.center());
        assert!(tips.iter().any(|tip| tip == "Click to open the Brush Preset picker"), "{tool:?}: {tips:?}");
    }
}

#[test]
fn a_drag_off_the_chip_does_not_show_its_tooltip_at_the_release_point() {
    const TIP: &str = "Click to open the Brush Preset picker";
    let mut h = bar(Tool::Brush);
    let chip = rect_of(&h, Role::ComboBox, "Brush Preset picker").expect("the chip");
    let away = chip.center() + egui::vec2(220.0, 180.0);
    assert!(tooltip_at(&mut h, chip.center()).iter().any(|tip| tip == TIP));
    drag(&mut h, chip.center(), away);
    assert!(!tooltip_at(&mut h, away).iter().any(|tip| tip == TIP), "a retained focus must not show a tooltip away from the chip");
    assert!(tooltip_at(&mut h, chip.center()).iter().any(|tip| tip == TIP), "hovering the chip still explains it");
    let tip = rect_of(&h, Role::Tooltip, TIP).expect("the chip tooltip");
    assert!(tip.left() < chip.right() && tip.right() > chip.left(), "the tooltip stays beside the chip");
}

#[test]
fn the_pickers_controls_show_the_reference_tooltips() {
    let mut h = canvas(Tool::Brush);
    let widget = h.get_by_label("Tip angle and roundness").rect();
    let plus = h.get_by_label("New Brush Preset").rect();
    let size = rect_of(&h, Role::Slider, "Size").expect("the Size slider");
    let hardness = rect_of(&h, Role::Slider, "Hardness").expect("the Hardness slider");
    for (at, tip) in [
        (widget.center(), "Set the brush angle and roundness"),
        (plus.center(), "Create a new preset from this brush"),
        (size.center(), "Set the diameter for the primary brush and scale the dual brush"),
        (hardness.center(), "Set the brush hardness"),
    ] {
        let tips = tooltip_at(&mut h, at);
        assert!(tips.iter().any(|t| t == tip), "{tip:?} shows: {tips:?}");
    }
}

#[test]
fn the_accessible_names_still_start_with_the_visible_labels() {
    let h = canvas(Tool::Brush);
    for label in ["Size", "Hardness"] {
        let named = h.query_all_by_role(Role::SpinButton).any(|node| node.accesskit_node().label().is_some_and(|name| name.starts_with(label)));
        assert!(named, "the {label} field is named for its label");
    }
}
