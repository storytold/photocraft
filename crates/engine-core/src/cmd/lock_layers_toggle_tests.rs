//! #30765: Ctrl+/ (`layer.lockLayers` without locks) replaces the locks with Lock All, clears every
//! lock on the second press, follows the topmost selected layer and names the history step by what it did.

use photocraft_doc::{LayerId, Locks};
use serde_json::json;

use crate::Session;

fn id_of(value: serde_json::Value) -> LayerId {
    LayerId(value["layer"].as_u64().unwrap())
}

fn session() -> Session {
    let mut session = crate::session();
    session.execute("file.new", json!({"width": 40, "height": 40})).unwrap();
    session
}

/// Two layers, the second one above the first.
fn two_layers(session: &mut Session) -> (LayerId, LayerId) {
    let lower = id_of(session.execute("layer.new.layer", json!({"name": "Lower"})).unwrap());
    let upper = id_of(session.execute("layer.new.layer", json!({"name": "Upper"})).unwrap());
    (lower, upper)
}

fn select(session: &mut Session, ids: &[LayerId]) {
    session.execute("layer.select", json!({"layer": ids[0].0})).unwrap();
    for id in &ids[1..] {
        session.execute("layer.select", json!({"layer": id.0, "mode": "toggle"})).unwrap();
    }
}

fn set_locks(session: &mut Session, id: LayerId, locks: serde_json::Value) {
    session.execute("layer.setProps", json!({"layer": id.0, "locks": locks})).unwrap();
}

fn locks(session: &Session, id: LayerId) -> Locks {
    session.active().unwrap().doc.layer(id).unwrap().locks
}

fn last_step(session: &Session) -> String {
    session.active().unwrap().history.entries().last().cloned().unwrap().to_string()
}

fn only(set: impl FnOnce(&mut Locks)) -> Locks {
    let mut locks = Locks::default();
    set(&mut locks);
    locks
}

fn press(session: &mut Session) {
    session.execute("layer.lockLayers", json!({})).unwrap();
}

#[test]
fn a_transparency_lock_becomes_only_all_then_nothing() {
    let mut s = session();
    let (layer, _) = two_layers(&mut s);
    select(&mut s, &[layer]);
    set_locks(&mut s, layer, json!({"transparency": true}));
    press(&mut s);
    assert_eq!(locks(&s, layer), only(|l| l.all = true));
    press(&mut s);
    assert_eq!(locks(&s, layer), Locks::default());
}

#[test]
fn upper_all_over_lower_transparency_clears_both() {
    let mut s = session();
    let (lower, upper) = two_layers(&mut s);
    set_locks(&mut s, upper, json!({"all": true}));
    set_locks(&mut s, lower, json!({"transparency": true}));
    select(&mut s, &[lower, upper]);
    press(&mut s);
    assert_eq!(locks(&s, upper), Locks::default());
    assert_eq!(locks(&s, lower), Locks::default());
}

#[test]
fn upper_position_over_lower_all_leaves_only_all_on_both() {
    let mut s = session();
    let (lower, upper) = two_layers(&mut s);
    set_locks(&mut s, upper, json!({"position": true}));
    set_locks(&mut s, lower, json!({"all": true}));
    select(&mut s, &[lower, upper]);
    press(&mut s);
    assert_eq!(locks(&s, upper), only(|l| l.all = true));
    assert_eq!(locks(&s, lower), only(|l| l.all = true));
}

#[test]
fn the_topmost_layer_decides_whatever_the_selection_order() {
    let mut s = session();
    let (lower, upper) = two_layers(&mut s);
    set_locks(&mut s, upper, json!({"all": true}));
    select(&mut s, &[upper, lower]);
    press(&mut s);
    assert_eq!(locks(&s, upper), Locks::default());
    assert_eq!(locks(&s, lower), Locks::default());
}

#[test]
fn the_history_step_is_named_by_what_it_did() {
    let mut s = session();
    let (lower, upper) = two_layers(&mut s);
    select(&mut s, &[upper]);
    press(&mut s);
    assert_eq!(last_step(&s), "Lock Layer");
    press(&mut s);
    assert_eq!(last_step(&s), "Unlock Layer");
    select(&mut s, &[lower, upper]);
    press(&mut s);
    assert_eq!(last_step(&s), "Lock Layers");
    press(&mut s);
    assert_eq!(last_step(&s), "Unlock Layers");
}

#[test]
fn a_single_group_toggles_only_its_own_all_lock_and_keeps_its_other_locks() {
    let mut s = session();
    let child = id_of(s.execute("layer.new.layer", json!({"name": "Child"})).unwrap());
    let group = id_of(s.execute("layer.groupLayers", json!({})).unwrap());
    set_locks(&mut s, group, json!({"position": true, "transparency": true}));
    select(&mut s, &[group]);
    let base = Locks { position: true, transparency: true, ..Locks::default() };
    press(&mut s);
    assert_eq!(locks(&s, group), Locks { all: true, ..base });
    assert_eq!(locks(&s, child), Locks::default());
    assert_eq!(last_step(&s), "Lock Layers");
    press(&mut s);
    assert_eq!(locks(&s, group), base);
    assert_eq!(locks(&s, child), Locks::default());
    assert_eq!(last_step(&s), "Lock Layers");
}

#[test]
fn explicit_locks_keep_the_lock_layers_name() {
    let mut s = session();
    let (_, upper) = two_layers(&mut s);
    select(&mut s, &[upper]);
    s.execute("layer.lockLayers", json!({"position": true})).unwrap();
    assert_eq!(last_step(&s), "Lock Layers");
}

#[test]
fn a_group_and_a_layer_keep_the_all_only_toggle() {
    let mut s = session();
    let (lower, upper) = two_layers(&mut s);
    select(&mut s, &[lower]);
    let group = id_of(s.execute("layer.groupLayers", json!({})).unwrap());
    set_locks(&mut s, group, json!({"transparency": true}));
    select(&mut s, &[group, upper]);
    press(&mut s);
    assert_eq!(locks(&s, group), Locks { transparency: true, all: true, ..Locks::default() });
    assert_eq!(locks(&s, upper), only(|l| l.all = true));
    assert_eq!(last_step(&s), "Lock Layers");
    press(&mut s);
    assert_eq!(locks(&s, group), only(|l| l.transparency = true));
    assert_eq!(locks(&s, upper), Locks::default());
    assert_eq!(last_step(&s), "Lock Layers");
}

fn background(s: &Session) -> Option<LayerId> {
    s.active().unwrap().doc.background().map(|l| l.id)
}

/// The Background is known by its Transparency and Position locks: the shortcut switches only its
/// All lock, so it stays the Background over two presses, alone and with a pixel layer.
#[test]
fn the_background_stays_the_background() {
    for with_layer in [false, true] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 40, "height": 40, "background": "white"})).unwrap();
        let bg = background(&s).unwrap();
        let base = locks(&s, bg);
        let mut sel = vec![bg];
        if with_layer {
            let (layer, _) = two_layers(&mut s);
            sel.push(layer);
        }
        select(&mut s, &sel);
        press(&mut s);
        assert_eq!(background(&s), Some(bg), "with a layer: {with_layer}");
        assert_eq!(locks(&s, bg), Locks { all: true, ..base }, "with a layer: {with_layer}");
        press(&mut s);
        assert_eq!(background(&s), Some(bg), "with a layer: {with_layer}");
        assert_eq!(locks(&s, bg), base, "with a layer: {with_layer}");
    }
}
