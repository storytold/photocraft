//! #25080: the closed chip of the Brush Preset picker shows the reference application's tooltip. The tooltips inside the
//! picker are the library's.

use egui::accesskit::Role;

use super::rig::{bar, drag, rect_of, tooltip_at};
use crate::state::Tool;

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
