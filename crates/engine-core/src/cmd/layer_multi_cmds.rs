//! Multi-layer selection and the commands that act on it: ⌘/⇧-click selection, Select › All /
//! Deselect / Find Layers, Layer › Align and Distribute, Link Layers, Merge Layers, Group from
//! Layers, Arrange › Reverse, Lock Layers and Rename Layer.
//!
//! The selection itself lives in [`DocState::selected_layers`] (UI state, like the active layer):
//! changing it never adds a history step. Every structural change below is one history step.

use photocraft_color::PixelFormat;
use photocraft_doc::{Document, Layer, LayerContent, LayerId, Locks};
use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::commands::{CommandSpec, int_i32};
use crate::{DocState, EngineError, Result, Session};

mod align;
mod moves;
mod selection;
mod structure;

pub use crate::damage::{SHAPE_BOUNDS_MAX_PX, layer_bounds, same_pixels, selection_only_change, shape_pixel_bounds, shape_pixel_bounds_with, step_damage};
use align::{align, distribute, position_locked};
pub(crate) use moves::MOCKUP_CYCLE;
use moves::link_groups;
pub use moves::position_locked as locked_for_move;
pub use moves::shift_surface;
#[cfg(test)]
pub(crate) use moves::with_links;
pub use moves::{
    MoveAim, affected_mockups, background_moves, move_locks, move_targets, move_to, moved, moved_target, moved_wrapping, moves_inks, moves_mask_alone,
    preview_move, set_position, split_move, translate, wrapped_delta,
};
pub(crate) use moves::{
    mockup_dependency_order, move_layer_fitting, translate_step_name, validate_mockup_dependencies, wrap_path, wrap_surface, wraps_linked_masks,
};
pub use selection::targets;
pub use selection::top_level;
use selection::{doc_state, find_layers, select_all_layers, select_linked};
pub(crate) use selection::{mask_targets, recorded_step, reselect};
pub use selection::{select, selected, set_selection};
pub(crate) use structure::can_merge_down;
pub use structure::layers_top_down;
pub(crate) use structure::rename_name_index;
pub(crate) use structure::{can_group_layers, can_group_named_layer, check_group_depth, relink_copies};
pub use structure::{delete_selected, duplicate_selected, duplicate_selected_with_links, group_layers, set_visible_selected};
pub use structure::{deletion_neighbours, merges_clipping_mask};
use structure::{link_layers, lock_layers, merge_layers, rename_layer, reverse};

// ---------- enabled predicates ----------

fn has_layer(s: &Session) -> std::result::Result<(), String> {
    if selected(s).is_empty() { Err("no layer selected".into()) } else { Ok(()) }
}
fn can_lock(s: &Session) -> std::result::Result<(), String> {
    has_layer(s)?;
    crate::cmd::table::model::layer_menu::locks_available(s)
}
fn has_doc(s: &Session) -> std::result::Result<(), String> {
    doc_state(s).map(|_| ())
}
fn two_plus(s: &Session) -> std::result::Result<(), String> {
    if selected(s).len() >= 2 { Ok(()) } else { Err("select two or more layers".into()) }
}
fn can_align(s: &Session) -> std::result::Result<(), String> {
    let d = doc_state(s)?;
    let sel = d.selected_layers();
    if sel.is_empty() {
        return Err("no layer selected".into());
    }
    // A selected layer with Lock Position greys the entries (#18443); so does a linked layer that joins the
    // alignment, and one layer plus such a partner counts as two layers (#18445).
    let partners = align::joining_partners(&d.doc, sel);
    let held: Vec<LayerId> = sel.iter().chain(&partners).copied().collect();
    if let Some(refusal) = position_locked(&d.doc, &held, false) {
        return Err(refusal);
    }
    match held.len() {
        n if n >= 2 => Ok(()),
        _ => {
            // One layer (or one group, or the Background): a pixel selection, an artboard to
            // align to (#7945), or being an artboard itself (which aligns to the canvas) is
            // needed (#18442).
            let has_selection = d.doc.selection.as_ref().is_some_and(|m| !m.content_bounds().is_empty());
            let in_artboard = d.doc.artboard_of(sel[0]).is_some_and(|b| b != sel[0]);
            let is_artboard = d.doc.layer(sel[0]).is_some_and(|l| l.artboard().is_some());
            if has_selection || in_artboard || is_artboard { Ok(()) } else { Err("select two or more layers or make a selection".into()) }
        }
    }
}
/// The precondition of an align with an explicit `to: "canvas"` (#10337): a document and a selected layer, which may be
/// alone. A selected layer with Lock Position or Lock All still refuses it, as the command does when it runs: the
/// menu rule's exception for one layer does not reach the locks, and a pixel selection lifts them as it does there.
pub(crate) fn can_align_to_canvas(s: &Session) -> std::result::Result<(), String> {
    let d = doc_state(s)?;
    let sel = d.selected_layers();
    if sel.is_empty() {
        return Err("no layer selected".into());
    }
    position_locked(&d.doc, sel, true).map_or(Ok(()), Err)
}
fn can_distribute(s: &Session) -> std::result::Result<(), String> {
    let d = doc_state(s)?;
    let sel = d.selected_layers();
    // Where links join, a layer linked to a selected one counts as selected (#30479).
    let joining = align::distribute_partners(&d.doc, sel);
    let partners = joining.as_deref().unwrap_or_default();
    if d.doc.background().is_some_and(|bg| sel.contains(&bg.id) || partners.contains(&bg.id)) {
        return Err("cannot distribute layers with the Background selected or linked to a selected layer".into());
    }
    if sel.len() + partners.len() < 3 {
        return Err("select three or more layers to distribute".into());
    }
    // A layer with Lock Position that takes part greys the entries, as for Align (#30481). Lock All is refused by the
    // command only: its menu state was not measured.
    position_locked(&d.doc, &align::distribute_items(&d.doc, sel, partners), false).map_or(Ok(()), Err)
}
fn can_link(s: &Session) -> std::result::Result<(), String> {
    let d = doc_state(s)?;
    let sel = d.selected_layers();
    match sel.len() {
        0 => Err("no layer selected".into()),
        1 if d.doc.layer(sel[0]).is_none_or(|l| l.link_group.is_none()) => Err("select two or more layers to link".into()),
        _ => Ok(()),
    }
}
fn has_linked(s: &Session) -> std::result::Result<(), String> {
    let d = doc_state(s)?;
    if link_groups(&d.doc, d.selected_layers()).is_empty() { Err("the selected layers are not linked".into()) } else { Ok(()) }
}

fn bad(cmd: &str, msg: impl Into<String>) -> EngineError {
    EngineError::BadParams { cmd: cmd.into(), msg: msg.into() }
}

/// Is more than one layer selected (so single-layer commands should act on the whole set)?
pub fn multi(s: &Session, p: &Value) -> bool {
    p.get("layer").is_none() && selected(s).len() > 1
}

// ---------- registry ----------

pub fn specs() -> Vec<CommandSpec> {
    macro_rules! spec {
        ($id:expr, $label:expr, $menu:expr, $sc:expr, $params:expr, $enabled:expr, $run:expr) => {
            CommandSpec { id: $id, label: $label, menu: $menu, shortcut: $sc, params: $params, enabled: $enabled, journal: true, run: $run }
        };
    }
    const ALIGN: &str = r##"{"to":"auto|layers|selection|canvas"="auto"} (auto: the active selection's bounds when there is one, however many layers are selected; else one layer aligns to the canvas and several to their combined bounds)"##;
    vec![
        spec!("select.allLayers", "All Layers", &["Select"], Some("Cmd+Alt+A"), "{}", has_doc, |s, _| select_all_layers(s)),
        spec!("select.deselectLayers", "Deselect Layers", &["Select"], None, "{}", has_doc, |s, _| {
            set_selection(s, Vec::new(), None, None)?;
            if let Some(st) = s.active_mut() {
                st.set_active_layer(None);
                st.selection_mut().clear();
            }
            Ok(Value::Null)
        }),
        spec!(
            "select.findLayers",
            "Find Layers",
            &["Select"],
            Some("Cmd+Alt+Shift+F"),
            r##"{"name":str?} (filters the Layers panel by Name, a case-insensitive substring, selecting none of the matches; without `name` the panel's Name text is kept; replies with the matching layers)"##,
            has_doc,
            find_layers
        ),
        spec!("layer.selectLinkedLayers", "Select Linked Layers", &["Layer"], None, "{}", has_linked, |s, _| select_linked(s)),
        spec!("layer.align.topEdges", "Top Edges", &["Layer", "Align"], None, ALIGN, can_align, |s, p| align(s, p, "topEdges")),
        spec!("layer.align.verticalCenters", "Vertical Centers", &["Layer", "Align"], None, ALIGN, can_align, |s, p| align(s, p, "verticalCenters")),
        spec!("layer.align.bottomEdges", "Bottom Edges", &["Layer", "Align"], None, ALIGN, can_align, |s, p| align(s, p, "bottomEdges")),
        spec!("layer.align.leftEdges", "Left Edges", &["Layer", "Align"], None, ALIGN, can_align, |s, p| align(s, p, "leftEdges")),
        spec!("layer.align.horizontalCenters", "Horizontal Centers", &["Layer", "Align"], None, ALIGN, can_align, |s, p| align(s, p, "horizontalCenters")),
        spec!("layer.align.rightEdges", "Right Edges", &["Layer", "Align"], None, ALIGN, can_align, |s, p| align(s, p, "rightEdges")),
        spec!("layer.distribute.topEdges", "Top Edges", &["Layer", "Distribute"], None, "{}", can_distribute, |s, _| distribute(s, "topEdges")),
        spec!("layer.distribute.verticalCenters", "Vertical Centers", &["Layer", "Distribute"], None, "{}", can_distribute, |s, _| distribute(
            s,
            "verticalCenters"
        )),
        spec!("layer.distribute.bottomEdges", "Bottom Edges", &["Layer", "Distribute"], None, "{}", can_distribute, |s, _| distribute(s, "bottomEdges")),
        spec!("layer.distribute.leftEdges", "Left Edges", &["Layer", "Distribute"], None, "{}", can_distribute, |s, _| distribute(s, "leftEdges")),
        spec!("layer.distribute.horizontalCenters", "Horizontal Centers", &["Layer", "Distribute"], None, "{}", can_distribute, |s, _| distribute(
            s,
            "horizontalCenters"
        )),
        spec!("layer.distribute.rightEdges", "Right Edges", &["Layer", "Distribute"], None, "{}", can_distribute, |s, _| distribute(s, "rightEdges")),
        spec!(
            "layer.distribute.horizontally",
            "Horizontally",
            &["Layer", "Distribute"],
            None,
            "{} (equal horizontal gaps)",
            can_distribute,
            |s, _| distribute(s, "horizontally")
        ),
        spec!("layer.distribute.vertically", "Vertically", &["Layer", "Distribute"], None, "{} (equal vertical gaps)", can_distribute, |s, _| distribute(
            s,
            "vertically"
        )),
        spec!(
            "layer.linkLayers",
            "Link Layers",
            &["Layer"],
            None,
            r#"{"linked":bool?} (omitted: toggle; explicit true links, false unlinks)"#,
            can_link,
            link_layers
        ),
        spec!("layer.mergeLayers", "Merge Layers", &["Layer"], Some("Cmd+E"), "{} (one layer selected: Merge Down)", structure::can_merge_layers, |s, _| {
            merge_layers(s)
        }),
        spec!(
            "layer.new.groupFromLayers",
            "Group from Layers…",
            &["Layer", "New"],
            None,
            r##"{"layer":id?,"name":text?,"color":"none|red|orange|yellow|green|seafoam|blue|indigo|magenta|fuchsia|violet|gray"="none","mode":str="passThrough" (blend mode),"opacity":0..100=100 (percent)} (no layer: every selected layer; the new group starts expanded with one target and collapsed with multiple targets)"##,
            structure::can_group_from_layers,
            structure::group_from_layers
        ),
        spec!("layer.arrange.reverse", "Reverse", &["Layer", "Arrange"], None, "{}", structure::can_reverse, |s, _| reverse(s)),
        spec!(
            "layer.lockLayers",
            "Lock Layers…",
            &["Layer"],
            Some("Cmd+/"),
            r##"{"transparency":bool?,"pixels":bool?,"position":bool?,"artboard":bool?,"all":bool?} (selected layers; none given: toggle lock all)"##,
            can_lock,
            lock_layers
        ),
        spec!(
            "layer.renameLayer",
            "Rename Layer",
            &["Layer"],
            None,
            r##"{"layer":id?,"layers":json?,"name":str,"number":bool=false,"start":0..999999999=1,"digits":1..9=3} (layers: a list of ids, unique names, or {name, occurrence} references; use "selected" for the selection top to bottom; occurrence is zero-based in document order; number appends a zero-padded count)"##,
            has_layer,
            rename_layer
        ),
    ]
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod group_from_layers_history_tests;

#[cfg(test)]
mod layers_panel_parity_tests;

#[cfg(test)]
mod tile_damage_tests;

#[cfg(test)]
mod group_from_layers_background_tests;

#[cfg(test)]
mod group_from_layers_clipping_tests;

#[cfg(test)]
mod merge_down_enabled_tests;

#[cfg(test)]
mod merge_layers_history_match_tests;

#[cfg(test)]
mod group_from_layers_one_layer_expanded_tests;

#[cfg(test)]
mod group_layers_background_tests;

#[cfg(test)]
mod move_board_test_util;

#[cfg(test)]
mod move_artboard_overlap_tests;

#[cfg(test)]
mod move_join_board_by_area_tests;

#[cfg(test)]
mod move_leave_board_top_tests;

#[cfg(test)]
mod move_nest_locked_target_tests;

#[cfg(test)]
mod move_board_position_lock_tests;

#[cfg(test)]
mod translate_step_name_tests;

#[cfg(test)]
mod move_board_takes_layers_tests;

#[cfg(test)]
mod align_one_layer_enabled_tests;

#[cfg(test)]
mod distribute_background_enabled_tests;

#[cfg(test)]
mod reverse_parents_tests;

#[cfg(test)]
#[path = "lock_layers_stored_flags_tests.rs"]
mod lock_layers_stored_flags_tests;
