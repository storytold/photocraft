//! Group Layers (Ctrl+G) needs a selected layer other than the Background: with only the Background
//! selected it is greyed and changes nothing (#27147). The Background selected together with other
//! layers is not measured and still groups, and Group from Layers and New Group are as before.

use super::*;

const GROUP_LAYERS: &str = "layer.groupLayers";

/// A 32 x 32 document with a white Background and the pixel layers Red and Green above it.
fn session() -> (Session, LayerId, [LayerId; 2]) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 32, "height": 32, "background": "white"})).unwrap();
    let bg = s.active().unwrap().doc.layers[0].id;
    assert!(s.active().unwrap().doc.is_background(bg));
    let ids = ["Red", "Green"].map(|name| made(s.execute("layer.new.layer", json!({"name": name})).unwrap()));
    (s, bg, ids)
}

fn made(reply: Value) -> LayerId {
    LayerId(reply["layer"].as_u64().unwrap())
}

fn select(s: &mut Session, ids: &[LayerId], active: LayerId) {
    set_selection(s, ids.to_vec(), Some(active), Some(active)).unwrap();
}

/// The layers, the selected ones and the history states.
fn snapshot(s: &Session) -> (photocraft_doc::layer_tree::LayerTree, Vec<LayerId>, Vec<String>) {
    let d = s.active().unwrap();
    (d.doc.layers.clone(), d.selected_layers().to_vec(), d.history.entries())
}

fn children(s: &Session, group: LayerId) -> Vec<LayerId> {
    s.active().unwrap().doc.layer(group).unwrap().children().unwrap().iter().map(|l| l.id).collect()
}

fn assert_greyed_and_inert(s: &mut Session, case: &str) {
    assert!(!s.is_enabled(GROUP_LAYERS), "{case}: greyed");
    let before = snapshot(s);
    assert!(s.execute(GROUP_LAYERS, json!({})).is_err(), "{case}: refused");
    assert!(snapshot(s) == before, "{case}: neither the layers nor the history change");
}

#[test]
fn a_document_with_only_a_background_is_not_grouped() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 32, "height": 32, "background": "white"})).unwrap();
    assert_greyed_and_inert(&mut s, "a new document");
}

#[test]
fn the_background_selected_below_other_layers_is_not_grouped() {
    let (mut s, bg, _) = session();
    select(&mut s, &[bg], bg);
    assert_greyed_and_inert(&mut s, "only the Background selected");
}

#[test]
fn other_layers_without_the_background_still_group_in_one_step() {
    let (mut s, bg, [red, green]) = session();
    for ids in [&[green][..], &[red, green]] {
        select(&mut s, ids, green);
        assert!(s.is_enabled(GROUP_LAYERS), "{} selected", ids.len());
        let steps = s.active().unwrap().history.entries().len();
        let group = made(s.execute(GROUP_LAYERS, json!({})).unwrap());
        assert_eq!(children(&s, group), ids);
        assert!(s.active().unwrap().doc.is_background(bg));
        let history = s.active().unwrap().history.entries();
        assert_eq!((history.len(), history.last().map(String::as_str)), (steps + 1, Some("Group Layers")));
        s.undo();
    }
}

#[test]
fn the_background_with_another_layer_still_groups() {
    let (mut s, bg, [red, _]) = session();
    for active in [red, bg] {
        select(&mut s, &[bg, red], active);
        let group = made(s.execute(GROUP_LAYERS, json!({})).unwrap());
        assert_eq!(children(&s, group), [bg, red]);
        s.undo();
    }
}

#[test]
fn a_named_layer_still_groups_while_the_background_is_selected() {
    let (mut s, bg, [red, _]) = session();
    select(&mut s, &[bg], bg);
    let group = made(s.execute(GROUP_LAYERS, json!({"layer": red.0})).unwrap());
    assert_eq!(children(&s, group), [red]);
}

#[test]
fn group_from_layers_and_new_group_are_as_before_with_the_background_selected() {
    let (mut s, bg, _) = session();
    select(&mut s, &[bg], bg);
    assert_eq!(s.disabled_reason("layer.new.groupFromLayers").as_deref(), Some("the Background layer can't go into a group"));
    let group = made(s.execute("layer.new.group", json!({})).unwrap());
    assert!(children(&s, group).is_empty(), "New Group makes an empty group");
    assert!(s.active().unwrap().doc.is_background(bg));
}
