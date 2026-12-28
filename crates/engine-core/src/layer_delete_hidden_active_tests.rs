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

/// Run the command; the names of the layers left, depth first, bottom to top.
fn delete_hidden(s: &mut Session) -> Vec<String> {
    s.execute("layer.delete.hiddenLayers", json!({})).unwrap();
    s.active().unwrap().doc.walk().into_iter().map(|(_, _, l)| l.name.clone()).collect()
}

fn name_of(s: &Session, layer: LayerId) -> String {
    s.active().unwrap().doc.layer(layer).unwrap().name.clone()
}

/// The name of the active layer after the command, which left exactly the layers `survivors`.
fn active_afterwards(s: &mut Session, survivors: &[&str]) -> String {
    assert_eq!(delete_hidden(s), survivors, "the layers left");
    active_name(s)
}

/// The name of the active layer, which is the only selected one.
fn active_name(s: &Session) -> String {
    let st = s.active().unwrap();
    assert_eq!(st.selected_layers(), [st.active_layer.unwrap()], "it is the only selected layer");
    st.doc.layer(st.active_layer.unwrap()).unwrap().name.clone()
}

#[test]
fn the_next_layer_below_becomes_active() {
    let (mut s, ids) = layers(&["A", "B", "C", "D"]);
    hide(&mut s, &[ids[2]]);
    select(&mut s, &[ids[2]], ids[2]);
    assert_eq!(active_afterwards(&mut s, &["Background", "A", "B", "D"]), "B");

    let (mut s, ids) = layers(&["A", "B", "C", "D"]);
    hide(&mut s, &[ids[1], ids[2]]);
    select(&mut s, &[ids[2]], ids[2]);
    assert_eq!(active_afterwards(&mut s, &["Background", "A", "D"]), "A", "a hidden one below goes too");
}

#[test]
fn a_hidden_background_makes_the_layer_above_active() {
    let (mut s, ids) = layers(&["A", "B", "C"]);
    let background = s.active().unwrap().doc.layers[0].id;
    hide(&mut s, &[background, ids[0]]);
    select(&mut s, &[background], background);
    assert_eq!(active_afterwards(&mut s, &["B", "C"]), "B");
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
    let group_name = name_of(&s, group);
    assert_eq!(delete_hidden(&mut s), [group_name.as_str(), "A", "B"], "the layers left");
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
    let group_name = name_of(&s, groups[1]);
    assert_eq!(delete_hidden(&mut s), [group_name.as_str(), "B"], "the layers left");
    assert_eq!(s.active().unwrap().active_layer, Some(groups[1]), "not B, which is inside it");
}

#[test]
fn a_selected_layer_that_stays_becomes_active() {
    let (mut s, ids) = layers(&["A", "B", "C", "D"]);
    hide(&mut s, &[ids[2]]);
    select(&mut s, &[ids[0], ids[2]], ids[2]);
    assert_eq!(active_afterwards(&mut s, &["Background", "A", "B", "D"]), "A");

    let (mut s, ids) = layers(&["A", "B", "C", "D"]);
    hide(&mut s, &[ids[2]]);
    select(&mut s, &ids[..3], ids[2]);
    assert_eq!(delete_hidden(&mut s), ["Background", "A", "B", "D"], "the layers left");
    assert_eq!(s.active().unwrap().active_layer, Some(ids[1]), "of two that stay, the nearest one below");
}

#[test]
fn an_active_layer_that_stays_is_kept() {
    let (mut s, ids) = layers(&["A", "B", "C", "D"]);
    hide(&mut s, &[ids[2]]);
    select(&mut s, &[ids[1]], ids[1]);
    assert_eq!(active_afterwards(&mut s, &["Background", "A", "B", "D"]), "B");
}

#[test]
fn a_layer_in_a_hidden_group_goes_with_it() {
    let (mut s, ids) = layers(&["A", "B", "C", "D"]);
    select(&mut s, &[ids[1], ids[2]], ids[2]);
    s.execute("layer.groupLayers", json!({})).unwrap();
    let group = s.active().unwrap().active_layer.unwrap();
    hide(&mut s, &[group]);
    select(&mut s, &[ids[2]], ids[2]);
    assert_eq!(active_afterwards(&mut s, &["Background", "A", "D"]), "A", "B is visible but its group is not");
}

#[test]
fn the_last_layer_of_a_group_makes_the_one_below_the_group_active() {
    let (mut s, ids) = layers(&["A", "B", "C", "D"]);
    select(&mut s, &[ids[1], ids[2]], ids[2]);
    s.execute("layer.groupLayers", json!({})).unwrap();
    hide(&mut s, &[ids[1]]);
    select(&mut s, &[ids[1]], ids[1]);
    let group = s.active().unwrap().doc.layers.iter().find(|l| l.children().is_some()).unwrap().name.clone();
    assert_eq!(active_afterwards(&mut s, &["Background", "A", &group, "C", "D"]), "A");
}
