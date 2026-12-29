//! #31392: Lock All on a layer refuses its vector mask's Density, Feather and Delete. The mask can still be switched,
//! unlinked and loaded as a selection, and what was not measured works as before.

use photocraft_doc::{LayerId, VectorMask};
use serde_json::{Value, json};

use crate::Session;

const EDIT: &str = "layer.vectorMask.edit";

/// An active layer whose vector mask is a square, with `locks`.
fn session(locks: Value) -> (Session, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 40})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Masked"})).unwrap();
    let square = json!({"subpaths": [{"closed": true, "knots": [[10, 10], [30, 10], [30, 30], [10, 30]]}]});
    s.execute("layer.vectorMask.add", json!({"path": square})).unwrap();
    s.execute("layer.lockLayers", locks).unwrap();
    let id = s.active().unwrap().active_layer.unwrap();
    (s, id)
}

fn mask(s: &Session, id: LayerId) -> VectorMask {
    s.active().unwrap().doc.layer(id).unwrap().vector_mask.clone().unwrap()
}

fn steps(s: &Session) -> usize {
    s.active().unwrap().history.past_len()
}

#[test]
fn density_feather_and_delete_are_refused_and_add_no_step() {
    let (mut s, id) = session(json!({"all": true}));
    let (before, count) = (mask(&s, id), steps(&s));
    let calls = [
        (EDIT, json!({"density": 50})),
        (EDIT, json!({"feather": 5})),
        (EDIT, json!({"density": 50, "enabled": false})),
        (EDIT, json!({"feather": 5, "layer": id.0})),
        ("layer.vectorMask.delete", json!({})),
    ];
    for (command, params) in calls {
        let error = s.execute(command, params.clone()).unwrap_err().to_string();
        assert!(error.contains("\"Masked\" is locked"), "{command} {params}: {error}");
        assert_eq!(mask(&s, id), before, "{command} {params}");
        assert_eq!(steps(&s), count, "{command} {params}");
    }
}

#[test]
fn switching_unlinking_and_loading_the_mask_still_work() {
    let (mut s, id) = session(json!({"all": true}));
    s.execute(EDIT, json!({"enabled": false})).unwrap();
    s.execute(EDIT, json!({"linked": false})).unwrap();
    assert!(!mask(&s, id).enabled && !mask(&s, id).linked);
    s.execute(EDIT, json!({"enabled": true})).unwrap();
    s.execute("select.loadSelection", json!({"channel": "vectorMask", "operation": "new"})).unwrap();
    assert!(s.active().unwrap().doc.selection.is_some());
}

#[test]
fn a_partial_lock_a_locked_group_and_the_path_keep_working() {
    for locks in [json!({"pixels": true}), json!({"position": true}), json!({"transparency": true})] {
        let (mut s, id) = session(locks.clone());
        s.execute(EDIT, json!({"density": 50, "feather": 5})).unwrap();
        assert_eq!((mask(&s, id).density, mask(&s, id).feather), (0.5, 5.0), "{locks}");
    }
    let (mut s, id) = session(json!({"all": false}));
    s.execute("layer.new.groupFromLayers", json!({"name": "G"})).unwrap();
    s.edit("lock", |doc, group| {
        doc.layer_mut(group.unwrap()).unwrap().locks.all = true;
        Ok(())
    })
    .unwrap();
    s.execute(EDIT, json!({"layer": id.0, "density": 50})).unwrap();
    assert_eq!(mask(&s, id).density, 0.5);

    let (mut s, id) = session(json!({"all": true}));
    s.execute(EDIT, json!({"invert": true})).unwrap();
    assert!(mask(&s, id).path.inverted);
}
