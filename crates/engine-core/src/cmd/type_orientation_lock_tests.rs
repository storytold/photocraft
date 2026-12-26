//! #32350: Type › Orientation is greyed for a type layer with Lock All. The command refused it before, but looked available.

use photocraft_doc::LayerId;
use serde_json::{Value, json};

use crate::Session;

const BOTH: [&str; 2] = ["type.orientation.horizontal", "type.orientation.vertical"];
const VERTICAL: &str = "type.orientation.vertical";

/// Two horizontal type layers, the second one selected.
fn session() -> (Session, LayerId, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 200, "height": 100})).unwrap();
    let [first, second] = [20, 60].map(|y| {
        let made = s.execute("type.create", json!({"x": 10, "y": y, "text": "Ab", "size": 12})).unwrap();
        LayerId(made["layer"].as_u64().unwrap())
    });
    (s, first, second)
}

fn lock(s: &mut Session, id: LayerId, lock: &str) {
    s.edit("lock", |doc, _| {
        assert!(doc.layer_mut(id).unwrap().locks.set(lock, true));
        Ok(())
    })
    .unwrap();
}

fn vertical(s: &Session, id: LayerId) -> bool {
    let photocraft_doc::LayerContent::Text(t) = &s.active().unwrap().doc.layer(id).unwrap().content else { panic!("a type layer") };
    t.orientation == photocraft_doc::text::Orientation::Vertical
}

#[test]
fn a_type_layer_with_lock_all_greys_both_entries() {
    let (mut s, first, second) = session();
    assert!(BOTH.iter().all(|id| s.is_enabled(id)));
    lock(&mut s, second, "all");
    let steps = s.active().unwrap().history.entries();
    for id in BOTH {
        let reason = s.disabled_reason(id).unwrap_or_else(|| panic!("{id} is greyed"));
        assert!(reason.contains("is locked"), "{id}: {reason}");
        assert!(s.execute(id, json!({})).is_err(), "{id}");
    }
    assert!(!vertical(&s, second));
    // Naming the locked layer while an unlocked one is selected.
    s.execute("layer.select", json!({"layer": first.0})).unwrap();
    assert!(s.is_enabled(VERTICAL));
    assert!(s.execute(VERTICAL, json!({"layer": second.0})).unwrap_err().to_string().contains("is locked"));
    assert_eq!(s.active().unwrap().history.entries(), steps, "no history step");
}

#[test]
fn a_call_naming_an_unlocked_layer_runs_while_a_locked_one_is_selected() {
    let calls: [fn(LayerId) -> Value; 2] = [|id| json!({"layer": id.0}), |id| json!({"layers": [id.0]})];
    for call in calls {
        let (mut s, first, second) = session();
        lock(&mut s, second, "all");
        let params = call(first);
        assert!(s.is_enabled_with(VERTICAL, &params), "{params}");
        s.execute(VERTICAL, params.clone()).unwrap_or_else(|e| panic!("{params}: {e}"));
        assert!(vertical(&s, first) && !vertical(&s, second), "{params}");
    }
}

#[test]
fn a_call_naming_an_unlocked_layer_runs_while_no_type_layer_is_selected() {
    let calls: [fn(LayerId) -> Value; 2] = [|id| json!({"layer": id.0}), |id| json!({"layers": [id.0]})];
    for call in calls {
        let (mut s, first, second) = session();
        s.execute("layer.new.layer", json!({})).unwrap();
        assert!(!s.is_enabled(VERTICAL), "no type layer is selected");
        let params = call(first);
        assert!(s.is_enabled_with(VERTICAL, &params), "{params}");
        s.execute(VERTICAL, params.clone()).unwrap_or_else(|e| panic!("{params}: {e}"));
        assert!(vertical(&s, first) && !vertical(&s, second), "{params}");
    }
}

#[test]
fn a_position_lock_and_other_type_commands_stay_available() {
    let (mut s, _, second) = session();
    lock(&mut s, second, "position");
    s.execute(VERTICAL, json!({})).unwrap();
    assert!(vertical(&s, second));

    lock(&mut s, second, "all");
    for id in ["type.antiAlias.sharp", "type.openType.standardLigatures"] {
        assert!(s.is_enabled(id), "{id}");
    }
}

#[test]
fn unmeasured_locks_leave_the_entries_enabled() {
    let (mut s, first, second) = session();
    lock(&mut s, second, "all");
    s.execute("layer.select", json!({"layers": [first.0, second.0]})).unwrap();
    assert!(BOTH.iter().all(|id| s.is_enabled(id)), "a locked and an unlocked type layer");

    let (mut s, _, second) = session();
    s.execute("layer.groupLayers", json!({})).unwrap();
    let group = s.active().unwrap().active_layer.unwrap();
    s.execute("layer.select", json!({"layer": second.0})).unwrap();
    lock(&mut s, group, "all");
    assert!(BOTH.iter().all(|id| s.is_enabled(id)), "a lock from the group");
}
