//! #30764: with a group and a layer selected, Lock Layers puts Position on the layer only.

use photocraft_doc::Locks;
use serde_json::json;

use photocraft_doc::LayerId;

use crate::Session;

struct Fixture {
    session: Session,
    group: LayerId,
    inside: LayerId,
    layer: LayerId,
    other_group: LayerId,
}

fn id_of(value: serde_json::Value) -> LayerId {
    LayerId(value["layer"].as_u64().unwrap())
}

fn fixture() -> Fixture {
    let mut session = crate::session();
    session.execute("file.new", json!({"width": 40, "height": 40})).unwrap();
    let layer = id_of(session.execute("layer.new.layer", json!({"name": "Layer"})).unwrap());
    let inside = id_of(session.execute("layer.new.layer", json!({"name": "Inside"})).unwrap());
    session.execute("layer.select", json!({"layer": inside.0})).unwrap();
    let group = id_of(session.execute("layer.groupLayers", json!({})).unwrap());
    // Group Layers leaves the new group open and selected; select the plain top-level layer so the next
    // layer and its group land at the top level, beside `group`, not inside it.
    session.execute("layer.select", json!({"layer": layer.0})).unwrap();
    let other_layer = id_of(session.execute("layer.new.layer", json!({"name": "Other"})).unwrap());
    session.execute("layer.select", json!({"layer": other_layer.0})).unwrap();
    let other_group = id_of(session.execute("layer.groupLayers", json!({})).unwrap());
    Fixture { session, group, inside, layer, other_group }
}

fn select(session: &mut Session, ids: &[LayerId]) {
    session.execute("layer.select", json!({"layer": ids[0].0})).unwrap();
    for id in &ids[1..] {
        session.execute("layer.select", json!({"layer": id.0, "mode": "toggle"})).unwrap();
    }
}

fn locks(session: &Session, id: LayerId) -> Locks {
    session.active().unwrap().doc.layer(id).unwrap().locks
}

fn position() -> Locks {
    Locks { position: true, ..Locks::default() }
}

fn all() -> Locks {
    Locks { all: true, ..Locks::default() }
}

#[test]
fn group_and_layer_selected_position_lock_goes_to_the_layer_only() {
    let mut f = fixture();
    select(&mut f.session, &[f.group, f.layer]);
    f.session.execute("layer.lockLayers", json!({"position": true})).unwrap();
    assert_eq!(locks(&f.session, f.layer), position());
    assert_eq!(locks(&f.session, f.group), Locks::default());
    assert_eq!(locks(&f.session, f.inside), Locks::default());
}

#[test]
fn the_dialog_params_with_the_other_locks_off_still_skip_the_group_position() {
    let mut f = fixture();
    select(&mut f.session, &[f.group, f.layer]);
    f.session.execute("layer.lockLayers", json!({"transparency": false, "pixels": false, "position": true, "artboard": false, "all": false})).unwrap();
    assert_eq!(locks(&f.session, f.layer), position());
    assert_eq!(locks(&f.session, f.group), Locks::default());
}

#[test]
fn several_groups_without_a_layer_keep_locking_every_group() {
    let mut f = fixture();
    let top: Vec<LayerId> = f.session.active().unwrap().doc.layers.iter().map(|l| l.id).collect();
    assert!(top.contains(&f.group) && top.contains(&f.other_group), "the two groups are siblings at the top level");
    select(&mut f.session, &[f.group, f.other_group]);
    f.session.execute("layer.lockLayers", json!({"position": true})).unwrap();
    assert_eq!(locks(&f.session, f.group), position());
    assert_eq!(locks(&f.session, f.other_group), position());
    assert_eq!(locks(&f.session, f.layer), Locks::default());
}

#[test]
fn a_group_and_a_layer_inside_it_keep_locking_both() {
    let mut f = fixture();
    select(&mut f.session, &[f.group, f.inside]);
    f.session.execute("layer.lockLayers", json!({"position": true})).unwrap();
    assert_eq!(locks(&f.session, f.group), position());
    assert_eq!(locks(&f.session, f.inside), position());
}

#[test]
fn the_other_locks_keep_going_to_the_group_too() {
    let mut f = fixture();
    select(&mut f.session, &[f.group, f.layer]);
    f.session.execute("layer.lockLayers", json!({"pixels": true})).unwrap();
    let pixels = Locks { pixels: true, ..Locks::default() };
    assert_eq!(locks(&f.session, f.layer), pixels);
    assert_eq!(locks(&f.session, f.group), pixels);
}

#[test]
fn ctrl_slash_with_a_group_and_a_layer_keeps_toggling_all_on_both() {
    let mut f = fixture();
    select(&mut f.session, &[f.group, f.layer]);
    f.session.execute("layer.lockLayers", json!({})).unwrap();
    assert_eq!(locks(&f.session, f.layer), all());
    assert_eq!(locks(&f.session, f.group), all());
    f.session.execute("layer.lockLayers", json!({})).unwrap();
    assert_eq!(locks(&f.session, f.layer), Locks::default());
    assert_eq!(locks(&f.session, f.group), Locks::default());
}

#[test]
fn unlocking_position_still_reaches_the_group() {
    for params in [json!({"position": false}), json!({"transparency": false, "pixels": false, "position": false, "artboard": false, "all": false})] {
        let mut f = fixture();
        select(&mut f.session, &[f.group]);
        f.session.execute("layer.lockLayers", json!({"position": true})).unwrap();
        assert_eq!(locks(&f.session, f.group), position());
        select(&mut f.session, &[f.group, f.layer]);
        f.session.execute("layer.lockLayers", params.clone()).unwrap();
        assert_eq!(locks(&f.session, f.group), Locks::default(), "{params}");
        assert_eq!(locks(&f.session, f.layer), Locks::default(), "{params}");
    }
}
