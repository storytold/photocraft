//! #28239: a preset made from the open Brush Preset picker is scrolled into view there.

use egui::Rect;
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT, Queryable};

use super::rig::{Rig, canvas, click_at, picker_open, rect_of};
use crate::state::Tool;

/// The rows of the open picker's presets in list order, by name. One cut by the list's edge is less tall than the rest.
fn tiles(h: &Rig) -> Vec<(String, Rect)> {
    let rows = h.query_all_by_role(Role::TreeItem);
    let named = rows.filter_map(|node| node.accesskit_node().label().map(|label| (label, node.rect())));
    named.filter_map(|(label, rect)| Some((label.strip_suffix(" px")?.rsplit_once(", ")?.0.to_owned(), rect))).collect()
}

#[test]
fn a_new_preset_is_scrolled_to_and_a_pick_of_a_visible_one_does_not_scroll() {
    let mut h = canvas(Tool::Brush);
    let plus = h.get_by_label("New Brush Preset").rect().center();
    click_at(&mut h, plus);
    let ok = rect_of(&h, Role::Button, "OK").expect("the New Brush dialog's OK").center();
    click_at(&mut h, ok);
    h.run_steps(5);
    assert!(picker_open(&h), "the picker stays open");

    let made = h.state().session.tools.current_preset.clone().expect("the new preset is current");
    let shown = tiles(&h);
    let whole = shown.iter().map(|(_, rect)| rect.height()).fold(0.0, f32::max);
    let new = shown.iter().find(|(name, _)| *name == made).expect("the new preset's row").1;
    assert!(whole > 0.0 && new.height() >= whole - 0.5, "the new preset's row {new:?} shows wholly, {whole} high");

    let (other, at) = shown.iter().rfind(|(name, rect)| *name != made && rect.height() >= whole - 0.5).expect("another whole row");
    click_at(&mut h, at.center());
    assert_eq!(h.state().session.tools.current_preset.as_ref(), Some(other), "the click picks it");
    let now = tiles(&h).into_iter().find(|(name, _)| *name == made).map(|(_, rect)| rect);
    assert_eq!(now, Some(new), "the list did not move");
}
