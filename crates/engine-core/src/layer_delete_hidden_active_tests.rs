//! The layer that is active after Delete Hidden Layers removed the active one (#30500).

use photocraft_doc::LayerId;
use serde_json::json;

use crate::Session;

/// Named layers over a Background, bottom to top.
fn layers(names: &[&str]) -> (Session, Vec<LayerId>) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    let ids = names.iter().map(|name| LayerId(s.execute("layer.new.layer", json!({"name": name})).unwrap()["layer"].as_u64().unwrap())).collect();
    (s, ids)
}

fn hide(s: &mut Session, layers: &[LayerId]) {
    for layer in layers {
        s.execute("layer.setProps", json!({"layer": layer.0, "visible": false})).unwrap();
    }
}

fn select(s: &mut Session, layers: &[LayerId], active: LayerId) {
    crate::layer_multi_cmds::set_selection(s, layers.to_vec(), Some(active), None).unwrap();
}

/// The name of the active layer after the command.
fn active_afterwards(s: &mut Session) -> String {
    s.execute("layer.delete.hiddenLayers", json!({})).unwrap();
    let st = s.active().unwrap();
    assert_eq!(st.selected_layers(), [st.active_layer.unwrap()], "it is the only selected layer");
    st.doc.layer(st.active_layer.unwrap()).unwrap().name.clone()
}

#[test]
fn the_next_layer_below_becomes_active() {
    let (mut s, ids) = layers(&["A", "B", "C", "D"]);
    hide(&mut s, &[ids[2]]);
    select(&mut s, &[ids[2]], ids[2]);
    assert_eq!(active_afterwards(&mut s), "B");

    let (mut s, ids) = layers(&["A", "B", "C", "D"]);
    hide(&mut s, &[ids[1], ids[2]]);
    select(&mut s, &[ids[2]], ids[2]);
    assert_eq!(active_afterwards(&mut s), "A", "a hidden one below goes too");
}

#[test]
fn a_hidden_background_makes_the_layer_above_active() {
    let (mut s, ids) = layers(&["A", "B", "C"]);
    let background = s.active().unwrap().doc.layers[0].id;
    hide(&mut s, &[background, ids[0]]);
    select(&mut s, &[background], background);
    assert_eq!(active_afterwards(&mut s), "B");
}

#[test]
fn a_collapsed_group_above_becomes_active_not_a_layer_inside_it() {
    let (mut s, ids) = layers(&["A", "B"]);
    select(&mut s, &ids, ids[1]);
    s.execute("layer.groupLayers", json!({})).unwrap();
    let group = s.active().unwrap().active_layer.unwrap();
    s.execute("layer.setExpanded", json!({"layer": group.0, "expanded": false})).unwrap();
    let background = s.active().unwrap().doc.layers[0].id;
    hide(&mut s, &[background]);
    select(&mut s, &[background], background);
    s.execute("layer.delete.hiddenLayers", json!({})).unwrap();
    assert_eq!(s.active().unwrap().active_layer, Some(group));
}

#[test]
fn an_active_layer_in_a_collapsed_group_makes_the_collapsed_group_above_active() {
    let (mut s, ids) = layers(&["A", "B"]);
    let groups = [ids[0], ids[1]].map(|layer| {
        select(&mut s, &[layer], layer);
        s.execute("layer.groupLayers", json!({})).unwrap();
        let group = s.active().unwrap().active_layer.unwrap();
        s.execute("layer.setExpanded", json!({"layer": group.0, "expanded": false})).unwrap();
        group
    });
    let background = s.active().unwrap().doc.layers[0].id;
    hide(&mut s, &[background, groups[0]]);
    select(&mut s, &[ids[0]], ids[0]);
    s.execute("layer.delete.hiddenLayers", json!({})).unwrap();
    assert_eq!(s.active().unwrap().active_layer, Some(groups[1]), "not B, which is inside it");
}

#[test]
fn a_selected_layer_that_stays_becomes_active() {
    let (mut s, ids) = layers(&["A", "B", "C", "D"]);
    hide(&mut s, &[ids[2]]);
    select(&mut s, &[ids[0], ids[2]], ids[2]);
    assert_eq!(active_afterwards(&mut s), "A");

    let (mut s, ids) = layers(&["A", "B", "C", "D"]);
    hide(&mut s, &[ids[2]]);
    select(&mut s, &ids[..3], ids[2]);
    s.execute("layer.delete.hiddenLayers", json!({})).unwrap();
    assert_eq!(s.active().unwrap().active_layer, Some(ids[1]), "of two that stay, the nearest one below");
}

#[test]
fn an_active_layer_that_stays_is_kept() {
    let (mut s, ids) = layers(&["A", "B", "C", "D"]);
    hide(&mut s, &[ids[2]]);
    select(&mut s, &[ids[1]], ids[1]);
    assert_eq!(active_afterwards(&mut s), "B");
}

#[test]
fn a_layer_in_a_hidden_group_goes_with_it() {
    let (mut s, ids) = layers(&["A", "B", "C", "D"]);
    select(&mut s, &[ids[1], ids[2]], ids[2]);
    s.execute("layer.groupLayers", json!({})).unwrap();
    let group = s.active().unwrap().active_layer.unwrap();
    hide(&mut s, &[group]);
    select(&mut s, &[ids[2]], ids[2]);
    assert_eq!(active_afterwards(&mut s), "A", "B is visible but its group is not");
}

#[test]
fn the_last_layer_of_a_group_makes_the_one_below_the_group_active() {
    let (mut s, ids) = layers(&["A", "B", "C", "D"]);
    select(&mut s, &[ids[1], ids[2]], ids[2]);
    s.execute("layer.groupLayers", json!({})).unwrap();
    hide(&mut s, &[ids[1]]);
    select(&mut s, &[ids[1]], ids[1]);
    assert_eq!(active_afterwards(&mut s), "A");
}
