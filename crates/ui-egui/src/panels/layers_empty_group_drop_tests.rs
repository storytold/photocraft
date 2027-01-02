//! #21728: a layer dragged onto the middle of a group made just now, which holds nothing yet, lands inside it, as it
//! does on a group that already has layers. The drop zones are craft-layers' (storytold/craft-libs#6758); these drive
//! them through PhotoCraft's Layers panel, its drop rules and `layer.moveTo`, from the footer's New Group button as
//! in the report.

use egui::{Modifiers, Pos2};
use egui_kittest::kittest::Queryable;
use photocraft_doc::{Document, LayerId};
use photocraft_engine::Session;
use serde_json::json;

use crate::layers_panel_nodes::{H, click, drag, layer_id, name_point, panel_harness, row};

fn doc(h: &H) -> &Document {
    &h.state().session.active().expect("a document").doc
}

/// A Background and "Dragged", then a click on the footer's New Group, which adds an empty group above "Dragged";
/// the harness and the group's id and name.
fn with_new_group() -> (H, LayerId, String) {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 64, "height": 64})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Dragged"})).unwrap();
    let mut h = panel_harness(s);
    let at = h.get_by_label("Create a new group").rect().center();
    click(&mut h, at, Modifiers::NONE);
    h.run_steps(2);
    let group = doc(&h).walk().into_iter().map(|(_, _, l)| l).find(|l| l.is_group()).expect("New Group adds a group");
    assert!(group.children().is_some_and(|c| c.is_empty()), "the new group holds nothing");
    let (id, name) = (group.id, group.name.clone());
    (h, id, name)
}

/// The point `share` of the way down the row named `name`, across the middle of its width.
fn down_row(h: &H, name: &str, share: f32) -> Pos2 {
    let r = row(h, name);
    Pos2::new(r.center().x, r.top() + r.height() * share)
}

/// Drags the row of "Dragged" to `to`; the parent "Dragged" then has.
fn drop_dragged(h: &mut H, to: Pos2) -> Option<LayerId> {
    let from = name_point(h, "Dragged");
    drag(h, from, to, Modifiers::NONE);
    let dragged = layer_id(h.state(), "Dragged");
    doc(h).layers.index().parent(dragged)
}

#[test]
fn a_layer_dropped_on_the_middle_of_a_new_empty_group_lands_inside_it() {
    let (mut h, group, name) = with_new_group();
    let steps = h.state().session.active().unwrap().history.past_len();
    let to = down_row(&h, &name, 0.5);
    assert_eq!(drop_dragged(&mut h, to), Some(group), "the middle of the empty group's row takes the layer inside");
    assert_eq!(h.state().session.active().unwrap().history.past_len(), steps + 1, "in one step");
}

#[test]
fn a_layer_dropped_on_the_top_edge_of_a_new_empty_group_lands_above_it() {
    let (mut h, group, name) = with_new_group();
    let to = down_row(&h, &name, 0.1);
    assert_eq!(drop_dragged(&mut h, to), None, "the top edge keeps the layer beside the group");
    let top = |id: LayerId| doc(&h).layers.iter().position(|l| l.id == id).expect("a top-level layer");
    let dragged = layer_id(h.state(), "Dragged");
    assert!(top(dragged) > top(group), "above the group: the stack lists bottom to top");
}
