//! #25079: the picker's presets flow into several columns once the picker is wide enough for them: the default
//! picker shows one, a picker resized to about 580 pt two at the default thumbnail size, more with small thumbnails
//! and one with the largest.

use egui::accesskit::Role;
use egui::{Rect, vec2};
use egui_kittest::kittest::{NodeT, Queryable};

use super::rig::{Rig, canvas, click_at, drag, rect_of};
use crate::state::Tool;

/// The picker's popover.
fn popover(h: &Rig) -> Rect {
    h.query_all_by_role(Role::Dialog).find(|n| n.accesskit_node().label().as_deref() == Some("Brush Preset picker")).map(|n| n.rect()).expect("the picker")
}

/// The rects of the presets shown in the picker's list (named after a built-in preset).
fn preset_cells(h: &Rig) -> Vec<Rect> {
    let names: Vec<String> = h.state().session.tools.presets.iter().map(|p| p.name.clone()).collect();
    let pop = popover(h);
    let recent = h.query_all_by_label("Recent brushes").map(|n| n.rect()).next();
    h.root()
        .children_recursive()
        .filter(|n| matches!(n.accesskit_node().role(), Role::ListBoxOption | Role::TreeItem | Role::Row | Role::ListItem))
        .filter(|n| n.accesskit_node().label().is_some_and(|l| names.iter().any(|name| l.starts_with(name.as_str()))))
        .map(|n| n.rect())
        .filter(|r| pop.contains_rect(*r) && recent.is_none_or(|band| !band.intersects(*r)))
        .collect()
}

/// How many presets share the first shown line.
fn columns(h: &Rig) -> usize {
    let cells = preset_cells(h);
    let Some(top) = cells.iter().map(|r| r.top()).min_by(f32::total_cmp) else { return 0 };
    cells.iter().filter(|r| (r.top() - top).abs() < 1.0).count()
}

/// Moves the footer's Thumbnail size slider to its smallest (`false`) or largest (`true`) end.
fn thumbnails(h: &mut Rig, largest: bool) {
    let slider = rect_of(h, Role::Slider, "Thumbnail size").expect("the footer's thumbnail slider");
    let x = if largest { slider.right() - 1.0 } else { slider.left() + 1.0 };
    click_at(h, egui::pos2(x, slider.center().y));
    h.run_steps(4);
}

/// Widens the picker by its right edge to about `width` points.
fn widen(h: &mut Rig, width: f32) {
    let pop = popover(h);
    let edge = pop.right_center() - vec2(1.0, 0.0);
    drag(h, edge, edge + vec2(width - pop.width(), 0.0));
    h.run_steps(4);
}

#[test]
fn the_default_picker_shows_one_column() {
    let h = canvas(Tool::Brush);
    assert_eq!(columns(&h), 1, "the default picker at the default thumbnail size");
}

#[test]
fn a_wider_picker_shows_more_columns_and_smaller_thumbnails_more_still() {
    let mut h = canvas(Tool::Brush);
    let default = popover(&h).width();
    widen(&mut h, 580.0);
    assert_eq!(columns(&h), 2, "a picker about 580 pt wide at the default thumbnail size");
    widen(&mut h, default);
    assert_eq!(columns(&h), 1, "back at its old width the picker shows one column again");
    widen(&mut h, 580.0);
    thumbnails(&mut h, false);
    assert_eq!(columns(&h), 4, "the smallest thumbnails");
    thumbnails(&mut h, true);
    assert_eq!(columns(&h), 1, "the largest thumbnails keep one column");
}

#[test]
fn the_columns_flow_under_each_group() {
    let mut h = canvas(Tool::Brush);
    widen(&mut h, 580.0);
    thumbnails(&mut h, false);
    let cells = preset_cells(&h);
    let lines = {
        let mut tops: Vec<f32> = cells.iter().map(|r| r.top()).collect();
        tops.sort_by(f32::total_cmp);
        tops.dedup_by(|a, b| (*a - *b).abs() < 1.0);
        tops
    };
    assert!(lines.len() >= 2, "the presets fill more than one line: {cells:?}");
    let on_first = cells.iter().filter(|r| (r.top() - lines[0]).abs() < 1.0).count();
    assert!(on_first > 1, "a line holds several presets: {cells:?}");
    let first = cells.iter().filter(|r| (r.top() - lines[0]).abs() < 1.0).map(|r| r.left()).fold(f32::INFINITY, f32::min);
    let next = cells.iter().filter(|r| (r.top() - lines[1]).abs() < 1.0).map(|r| r.left()).fold(f32::INFINITY, f32::min);
    assert!((first - next).abs() < 1.0, "each line starts at the start edge: {first} vs {next}");
}
