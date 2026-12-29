//! #30522: Paste, Clear and Create Layer of a layer style refuse a layer with Lock All of its own. Partial locks, a
//! Lock All held by the group around the layer, and several selected layers keep the state they had.

use photocraft_doc::LayerId;
use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::Session;

const PASTE: &str = "layer.layerStyle.pasteLayerStyle";
const CLEAR: &str = "layer.layerStyle.clear";
const CREATE: &str = "layer.layerStyle.createLayer";

fn active(s: &Session) -> LayerId {
    s.active().unwrap().active_layer.unwrap()
}

fn painted_layer(s: &mut Session, name: &str) -> LayerId {
    s.execute("layer.new.layer", json!({"name": name})).unwrap();
    s.edit("square", |doc, active| {
        doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(8, 8, 24, 24), &[0.5, 0.5, 0.5, 1.0]);
        Ok(())
    })
    .unwrap();
    active(s)
}

/// Two painted layers, "Open" and above it the active "Styled" with a drop shadow. The stroke of "Open" is
/// on the style clipboard.
fn session() -> (Session, LayerId, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 32, "height": 32})).unwrap();
    let open = painted_layer(&mut s, "Open");
    s.execute("layer.layerStyle.stroke", json!({"size": 3})).unwrap();
    s.execute("layer.layerStyle.copyLayerStyle", json!({})).unwrap();
    let styled = painted_layer(&mut s, "Styled");
    s.execute("layer.layerStyle.dropShadow", json!({})).unwrap();
    (s, open, styled)
}

fn assert_refused(s: &mut Session, cmd: &str, params: Value) {
    let (doc, steps) = (s.active().unwrap().doc.clone(), s.active().unwrap().history.past_len());
    let error = s.execute(cmd, params.clone()).expect_err(&format!("{cmd} {params}")).to_string();
    assert!(error.contains("locked"), "{cmd} {params}: {error}");
    let after = s.active().unwrap();
    assert!(*after.doc == *doc, "{cmd} {params} changed the document");
    assert_eq!(after.history.past_len(), steps, "{cmd} {params} added a step");
}

fn assert_changes(s: &mut Session, cmd: &str, params: Value) {
    let doc = s.active().unwrap().doc.clone();
    s.execute(cmd, params.clone()).unwrap_or_else(|e| panic!("{cmd} {params}: {e}"));
    assert!(*s.active().unwrap().doc != *doc, "{cmd} {params} changed nothing");
}

#[test]
fn lock_all_greys_and_refuses_paste_clear_and_create_layer() {
    let (mut s, ..) = session();
    s.execute("layer.lockLayers", json!({"all": true})).unwrap();
    for cmd in [PASTE, CLEAR, CREATE] {
        assert!(!s.is_enabled(cmd), "{cmd}");
        assert_refused(&mut s, cmd, json!({}));
    }
    assert_refused(&mut s, CLEAR, json!({"effect": 0}));
    for cmd in ["layer.layerStyle.copyLayerStyle", "layer.layerStyle.hideAllEffects"] {
        assert!(s.is_enabled(cmd), "{cmd}");
    }
}

#[test]
fn a_locked_layer_named_by_the_command_is_refused_and_an_open_one_is_not() {
    let (mut s, open, styled) = session();
    s.execute("layer.lockLayers", json!({"all": true})).unwrap();
    // The locked layer is active: a command that names the open one still runs.
    for cmd in [CLEAR, PASTE, CREATE] {
        assert_changes(&mut s, cmd, json!({"layer": open.0}));
        s.execute("layer.select", json!({"layer": styled.0})).unwrap();
    }
    s.execute("layer.select", json!({"layer": open.0})).unwrap();
    for cmd in [PASTE, CLEAR, CREATE] {
        assert_refused(&mut s, cmd, json!({"layer": styled.0}));
        assert_refused(&mut s, cmd, json!({"layer": "Styled"}));
    }
    assert_refused(&mut s, CLEAR, json!({"layer": styled.0, "effect": 0}));
}

#[test]
fn a_locked_group_is_refused_as_a_layer_is() {
    let (mut s, ..) = session();
    s.execute("layer.new.groupFromLayers", json!({"name": "G"})).unwrap();
    s.execute("layer.layerStyle.dropShadow", json!({})).unwrap();
    s.execute("layer.lockLayers", json!({"all": true})).unwrap();
    for cmd in [PASTE, CLEAR] {
        assert_refused(&mut s, cmd, json!({}));
    }
}

#[test]
fn partial_locks_and_a_locked_group_around_the_layer_keep_the_commands() {
    let locks = [json!({"transparency": true}), json!({"pixels": true}), json!({"position": true})];
    for (lock, cmd) in locks.iter().flat_map(|lock| [PASTE, CLEAR, CREATE].map(|cmd| (lock, cmd))) {
        let (mut s, ..) = session();
        s.execute("layer.lockLayers", lock.clone()).unwrap();
        assert!(s.is_enabled(cmd), "{cmd} {lock}");
        assert_changes(&mut s, cmd, json!({}));
    }
    for cmd in [PASTE, CLEAR] {
        let (mut s, _, styled) = session();
        s.execute("layer.new.groupFromLayers", json!({"name": "G"})).unwrap();
        let group = active(&s);
        s.edit("lock", |doc, _| {
            doc.layer_mut(group).unwrap().locks.all = true;
            Ok(())
        })
        .unwrap();
        s.execute("layer.select", json!({"layer": styled.0})).unwrap();
        assert!(s.is_enabled(cmd), "{cmd}");
        assert_changes(&mut s, cmd, json!({}));
    }
}

#[test]
fn several_selected_layers_with_a_locked_one_keep_the_commands() {
    for cmd in [PASTE, CLEAR] {
        let (mut s, open, _) = session();
        s.execute("layer.lockLayers", json!({"all": true})).unwrap();
        s.execute("layer.select", json!({"layer": open.0, "mode": "add"})).unwrap();
        assert!(s.is_enabled(cmd), "{cmd}");
        assert_changes(&mut s, cmd, json!({}));
    }
}
