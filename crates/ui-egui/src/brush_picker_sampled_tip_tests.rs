//! #25078: with a sampled tip the picker keeps Hardness in place, greyed and empty, and offers "Restore to original
//! size" left of Size, which sets the tip's own size and then rests dim; a computed round tip has no such button.

use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use super::rig::{Rig, canvas, click_at, rect_of};
use crate::state::Tool;

const RESTORE: &str = "Restore to original size";

/// The canvas picker with preset `name` applied.
fn with_preset(name: &str) -> Rig {
    let mut h = canvas(Tool::Brush);
    h.state_mut().run("tools.setBrush", json!({"preset": name})).unwrap();
    h.run_steps(4);
    h
}

/// The sampled tip's own size: the larger side of its bitmap.
fn own_size(h: &Rig) -> f32 {
    let (w, h) = h.state().session.tools.brush.tip.bitmap_size().expect("a sampled tip");
    w.max(h) as f32
}

#[test]
fn a_sampled_tip_greys_hardness_in_place() {
    let round = with_preset("Hard Round");
    let sampled = with_preset("Chalk");
    let field = sampled.query_all_by_role(Role::SpinButton).find(|n| n.accesskit_node().label().is_some_and(|l| l.starts_with("Hardness")));
    let field = field.expect("the Hardness field stays");
    assert!(field.accesskit_node().is_disabled(), "the Hardness field is greyed");
    assert!(field.accesskit_node().value().is_none_or(|v| v.trim().is_empty()), "the Hardness field is empty: {:?}", field.accesskit_node().value());
    let slider = sampled.query_all_by_role(Role::Slider).find(|n| n.accesskit_node().label().as_deref() == Some("Hardness"));
    assert!(slider.is_some_and(|n| n.accesskit_node().is_disabled()), "the Hardness slider is greyed");
    // The search row and the presets below start where they start for a round tip.
    let gear = |h: &Rig| h.get_by_label("Brush Preset Options").rect().top();
    assert!((gear(&round) - gear(&sampled)).abs() < 1.0, "the layout does not move: {} vs {}", gear(&round), gear(&sampled));
}

#[test]
fn restore_to_original_size_sets_the_sampled_size_and_dims() {
    let mut h = with_preset("Chalk");
    h.state_mut().run("tools.setBrush", json!({"brush": {"size": 30}})).unwrap();
    h.run_steps(4);
    let button = rect_of(&h, Role::Button, RESTORE).expect("the restore button shows for a sampled tip");
    let size = rect_of(&h, Role::SpinButton, "Size")
        .or_else(|| h.query_all_by_role(Role::SpinButton).find(|n| n.accesskit_node().label().is_some_and(|l| l.starts_with("Size"))).map(|n| n.rect()));
    assert!(button.right() <= size.expect("the Size field").left() + 1.0, "the button sits left of Size");
    let own = own_size(&h);
    assert_ne!(own, 30.0, "the case needs a size other than the tip's own");
    let tips = super::rig::tooltip_at(&mut h, button.center());
    assert!(tips.iter().any(|t| t == RESTORE), "the button's tooltip: {tips:?}");
    click_at(&mut h, button.center());
    assert_eq!(h.state().session.tools.brush.size, own, "the tip's own size, not the preset's");
    let dim = h.query_all_by_role(Role::Button).find(|n| n.accesskit_node().label().as_deref() == Some(RESTORE)).expect("the button stays");
    assert!(dim.accesskit_node().is_disabled(), "the button dims once the size is the tip's own");
}

#[test]
fn a_round_tip_has_no_restore_button() {
    let h = with_preset("Hard Round");
    assert!(rect_of(&h, Role::Button, RESTORE).is_none(), "no restore button for a computed tip");
    let hardness = h.query_all_by_role(Role::SpinButton).find(|n| n.accesskit_node().label().is_some_and(|l| l.starts_with("Hardness")));
    assert!(hardness.is_some_and(|n| !n.accesskit_node().is_disabled()), "a round tip's Hardness is editable");
}
