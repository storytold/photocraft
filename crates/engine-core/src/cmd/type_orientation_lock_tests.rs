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
fn a_lock_refusal_leaves_a_floating_selection_floating() {
    // The second type layer is locked by `lock_on` (itself or its group); the call names it, or runs on a
    // selection that holds it, while pixels of the raster layer float.
    for (lock_on_group, key) in [(false, Some("layer")), (false, Some("layers")), (false, None), (true, Some("layers"))] {
        let (mut s, first, second) = session();
        let locked = if lock_on_group {
            s.execute("layer.groupLayers", json!({})).unwrap();
            s.active().unwrap().active_layer.unwrap()
        } else {
            second
        };
        // Outside the group, so that the raster layer isn't locked with it.
        s.execute("layer.select", json!({"layer": first.0})).unwrap();
        s.execute("layer.new.layer", json!({})).unwrap();
        let raster = s.active().unwrap().active_layer.unwrap();
        s.edit("paint", |doc, _| {
            doc.layer_mut(raster).unwrap().surface_mut().unwrap().fill_rect(photocraft_geom::Rect::new(10, 10, 30, 30), &[1.0, 0.0, 0.0, 1.0]);
            Ok(())
        })
        .unwrap();
        lock(&mut s, locked, "all");
        if key.is_none() {
            s.execute("layer.select", json!({"layers": [first.0, second.0]})).unwrap();
            s.execute("layer.select", json!({"layer": raster.0, "mode": "add"})).unwrap();
        }
        s.execute("select.rect", json!({"x": 10, "y": 10, "width": 20, "height": 20})).unwrap();
        s.execute("select.float", json!({"dx": 15, "dy": 0})).unwrap();
        let steps = s.active().unwrap().history.entries();
        let params = match key {
            Some("layer") => json!({"layer": second.0}),
            Some(_) => json!({"layers": [second.0]}),
            None => json!({}),
        };
        let error = s.execute(VERTICAL, params.clone()).unwrap_err().to_string();
        assert!(error.contains("is locked"), "{lock_on_group} {params}: {error}");
        let st = s.active().unwrap();
        assert!(crate::float_cmds::floating(st).is_some(), "{lock_on_group} {params}: still floating");
        assert_eq!(st.history.entries(), steps, "{lock_on_group} {params}: no history step");
    }
}

#[test]
fn an_unknown_layer_is_reported_with_the_documents_layers() {
    // Not a small number: ids come from one process-wide counter, so a layer made elsewhere could get it (#3343).
    let missing = u64::MAX;
    let calls = [json!({"layer": missing}), json!({"layers": [missing]})];
    for floating in [false, true] {
        for params in &calls {
            let (mut s, _, _) = session();
            if floating {
                s.execute("layer.new.layer", json!({})).unwrap();
                let raster = s.active().unwrap().active_layer.unwrap();
                s.edit("paint", |doc, _| {
                    doc.layer_mut(raster).unwrap().surface_mut().unwrap().fill_rect(photocraft_geom::Rect::new(10, 10, 30, 30), &[1.0, 0.0, 0.0, 1.0]);
                    Ok(())
                })
                .unwrap();
                s.execute("select.rect", json!({"x": 10, "y": 10, "width": 20, "height": 20})).unwrap();
                s.execute("select.float", json!({"dx": 15, "dy": 0})).unwrap();
            }
            let steps = s.active().unwrap().history.entries();
            for id in BOTH {
                let error = s.execute(id, params.clone()).unwrap_err();
                let text = error.to_string();
                assert!(text.contains("the document's layers are"), "{floating} {id} {params}: {text}");
                assert!(matches!(error, crate::EngineError::UnknownLayer { .. }), "{floating} {id} {params}: {text}");
            }
            let st = s.active().unwrap();
            assert_eq!(crate::float_cmds::floating(st).is_some(), floating, "{floating} {params}: the float stays as it was");
            assert_eq!(st.history.entries(), steps, "{floating} {params}: no history step");
        }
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
    s.execute("layer.new.layer", json!({})).unwrap();
    let raster = s.active().unwrap().active_layer.unwrap();
    lock(&mut s, second, "all");
    s.execute("layer.select", json!({"layer": second.0})).unwrap();
    s.execute("layer.select", json!({"layer": raster.0, "mode": "add"})).unwrap();
    assert!(BOTH.iter().all(|id| s.is_enabled(id)), "a locked type layer and a pixel layer");
    assert!(s.execute(VERTICAL, json!({})).unwrap_err().to_string().contains("is locked"));

    let (mut s, _, second) = session();
    s.execute("layer.groupLayers", json!({})).unwrap();
    let group = s.active().unwrap().active_layer.unwrap();
    s.execute("layer.select", json!({"layer": second.0})).unwrap();
    lock(&mut s, group, "all");
    assert!(BOTH.iter().all(|id| s.is_enabled(id)), "a lock from the group");
}
