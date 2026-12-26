//! Where New Blank Video Layer puts the layer when a group is active (#30671).

use photocraft_doc::LayerId;
use serde_json::{Value, json};

use crate::Session;

const BLANK: &str = "layer.videoLayers.newBlankVideoLayer";

fn id(result: Value) -> LayerId {
    LayerId(result["layer"].as_u64().unwrap())
}

/// Background, then the open group `Grp` holding `lower` and `upper`.
fn session() -> (Session, [LayerId; 3]) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 100, "height": 100})).unwrap();
    let group = id(s.execute("layer.new.group", json!({"name": "Grp"})).unwrap());
    let lower = id(s.execute("layer.new.layer", json!({})).unwrap());
    let upper = id(s.execute("layer.new.layer", json!({})).unwrap());
    assert_eq!(children(&s, group), [lower, upper]);
    (s, [group, lower, upper])
}

fn top(s: &Session) -> Vec<LayerId> {
    s.active().unwrap().doc.layers.iter().skip(1).map(|layer| layer.id).collect()
}

fn children(s: &Session, group: LayerId) -> Vec<LayerId> {
    s.active().unwrap().doc.layer(group).unwrap().children().unwrap().iter().map(|layer| layer.id).collect()
}

fn select(s: &mut Session, layer: LayerId) {
    s.execute("layer.select", json!({"layer": layer.0})).unwrap();
}

fn add_blank(s: &mut Session, active: LayerId) -> LayerId {
    select(s, active);
    let video = id(s.execute(BLANK, json!({})).unwrap());
    let d = s.active().unwrap();
    assert_eq!(d.active_layer, Some(video));
    assert!(d.doc.layer(video).unwrap().video.is_some());
    video
}

#[test]
fn an_open_group_gets_the_layer_above_it() {
    let (mut s, [group, lower, upper]) = session();
    s.execute("layer.setExpanded", json!({"layer": group.0, "expanded": true})).unwrap();
    let video = add_blank(&mut s, group);
    assert_eq!((top(&s), children(&s, group)), (vec![group, video], vec![lower, upper]));
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!((top(&s), children(&s, group)), (vec![group], vec![lower, upper]));
}

/// Passes on main too: a closed group already gets the layer above it.
#[test]
fn a_closed_group_gets_the_layer_above_it() {
    let (mut s, [group, lower, upper]) = session();
    s.execute("layer.setExpanded", json!({"layer": group.0, "expanded": false})).unwrap();
    let video = add_blank(&mut s, group);
    assert_eq!((top(&s), children(&s, group)), (vec![group, video], vec![lower, upper]));
}

#[test]
fn a_nested_group_gets_the_layer_above_it_in_its_parent() {
    let (mut s, [outer, lower, upper]) = session();
    let inner = id(s.execute("layer.new.group", json!({})).unwrap());
    let video = add_blank(&mut s, inner);
    assert_eq!((top(&s), children(&s, outer)), (vec![outer], vec![lower, upper, inner, video]));
    assert!(children(&s, inner).is_empty());
}

/// Passes on main too.
#[test]
fn a_layer_in_the_group_gets_the_layer_above_it_inside_the_group() {
    let (mut s, [group, lower, upper]) = session();
    let video = add_blank(&mut s, lower);
    assert_eq!((top(&s), children(&s, group)), (vec![group], vec![lower, video, upper]));
}

/// Not measured, so as before: a group locked with Lock All takes no layer made for editing, so
/// the layer goes above it. Passes on main too.
#[test]
fn a_locked_group_gets_the_layer_above_it() {
    let (mut s, [group, lower, upper]) = session();
    select(&mut s, group);
    s.execute("layer.lockLayers", json!({"all": true})).unwrap();
    let video = add_blank(&mut s, group);
    assert_eq!((top(&s), children(&s, group)), (vec![group, video], vec![lower, upper]));
}

/// Not measured, so as before: an empty layer is centred on the board, so an active artboard
/// takes it as its top layer. Passes on main too.
#[test]
fn an_active_artboard_takes_the_layer_as_before() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 100, "height": 100})).unwrap();
    let board = id(s.execute("layer.new.artboard", json!({"rect": [0, 0, 50, 50]})).unwrap());
    let video = add_blank(&mut s, board);
    assert_eq!(children(&s, board), vec![video]);
}
