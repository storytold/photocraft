use photocraft_doc::{Document, LayerId};
use serde_json::{Value, json};

use crate::Session;

fn id(v: Value) -> LayerId {
    LayerId(v["layer"].as_u64().unwrap())
}

fn doc(s: &Session) -> &Document {
    &s.active().unwrap().doc
}

fn top(s: &Session) -> Vec<LayerId> {
    doc(s).layers.iter().map(|l| l.id).collect()
}

fn children(s: &Session, group: LayerId) -> Vec<LayerId> {
    doc(s).layer(group).unwrap().children().unwrap().iter().map(|l| l.id).collect()
}

/// Background, layer `A`, and the open group `G` holding `A` (`G` active).
fn session_with_open_group() -> (Session, LayerId, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 16})).unwrap();
    let a = id(s.execute("layer.new.layer", json!({"name": "A"})).unwrap());
    let g = id(s.execute("layer.groupLayers", json!({})).unwrap());
    s.execute("layer.setExpanded", json!({"layer": g.0, "expanded": true})).unwrap();
    s.execute("layer.select", json!({"layer": g.0})).unwrap();
    (s, a, g)
}

#[test]
fn new_group_with_an_open_group_active_goes_above_it() {
    let (mut s, a, g) = session_with_open_group();
    let first = id(s.execute("layer.new.group", json!({})).unwrap());
    assert_eq!(children(&s, g), vec![a]);
    assert_eq!(top(&s)[1..], [g, first]);
    // The new group is empty and open, so a second New Group is a sibling, not a child.
    let second = id(s.execute("layer.new.group", json!({})).unwrap());
    assert!(children(&s, first).is_empty());
    assert_eq!(top(&s)[1..], [g, first, second]);
}

#[test]
fn new_group_with_an_empty_open_group_active_goes_above_it() {
    let (mut s, _a, _g) = session_with_open_group();
    s.execute("select.deselectLayers", json!({})).unwrap();
    let empty = id(s.execute("layer.new.group", json!({})).unwrap());
    let next = id(s.execute("layer.new.group", json!({})).unwrap());
    assert!(children(&s, empty).is_empty());
    assert_eq!(top(&s).last(), Some(&next));
}

#[test]
fn new_layer_still_goes_inside_an_open_group() {
    let (mut s, a, g) = session_with_open_group();
    let layer = id(s.execute("layer.new.layer", json!({})).unwrap());
    assert_eq!(children(&s, g), vec![a, layer]);
}

#[test]
fn new_group_with_a_layer_inside_a_group_active_goes_inside_that_group() {
    let (mut s, a, g) = session_with_open_group();
    s.execute("layer.select", json!({"layer": a.0})).unwrap();
    let inner = id(s.execute("layer.new.group", json!({})).unwrap());
    assert_eq!(children(&s, g), vec![a, inner]);
}

#[test]
fn new_group_below_an_open_group_keeps_going_below_it() {
    let (mut s, _a, g) = session_with_open_group();
    let below = id(s.execute("layer.new.group", json!({"position": "below"})).unwrap());
    let pos = |l: LayerId| top(&s).iter().position(|x| *x == l).unwrap();
    assert_eq!(pos(below) + 1, pos(g));
}
