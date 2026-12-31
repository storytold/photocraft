//! Puppet Warp, Perspective Warp and Content-Aware Scale refuse a group plus a layer and a layer with a
//! linked partner (#25372), as they refuse several layers (#18501): disabled, refused, nothing changes.
use super::*;
use std::sync::Arc;

const COMMANDS: [&str; 3] = [PUPPET, PERSPECTIVE, "edit.contentAwareScale"];

fn params(cmd: &str) -> Value {
    match cmd {
        PUPPET => json!({"pins": [{"src": [4, 4], "dst": [4, 4]}, {"src": [24, 16], "dst": [20, 12]}]}),
        PERSPECTIVE => json!({"planes": [{"src": [[0, 0], [32, 0], [32, 24], [0, 24]], "dst": [[0, 0], [24, 0], [24, 16], [0, 16]]}]}),
        _ => json!({"scaleX": 50, "scaleY": 50}),
    }
}

/// Two painted layers A and B; B is active and selected alone.
fn setup() -> (Session, LayerId, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 32, "height": 24})).unwrap();
    let mut ids = Vec::new();
    for name in ["A", "B"] {
        s.execute("layer.new.layer", json!({"name": name})).unwrap();
        let id = s.active().unwrap().active_layer.unwrap();
        s.edit("paint", |doc, _| {
            doc.layer_mut(id).unwrap().surface_mut().unwrap().fill_rect(Rect::new(0, 0, 32, 24), &[1.0, 0.0, 0.0, 1.0]);
            Ok(())
        })
        .unwrap();
        ids.push(id);
    }
    s.select_layer(ids[1]).unwrap();
    (s, ids[0], ids[1])
}

fn assert_refused(s: &mut Session, what: &str, expected: &str, forbidden: &str) {
    for cmd in COMMANDS {
        let before = s.active().unwrap().doc.clone();
        let history = s.active().unwrap().history.past_len();
        assert!(!s.is_enabled(cmd), "{cmd}: {what} is disabled");
        let disabled = s.disabled_reason(cmd).unwrap_or_else(|| panic!("{cmd}: {what} has a disabled reason"));
        assert!(disabled.contains(expected) && !disabled.contains(forbidden), "{cmd}: {what} disabled_reason: {disabled}");
        let result = s.execute(cmd, params(cmd));
        let err = result.expect_err(&format!("{cmd}: {what} should be refused")).to_string();
        assert!(err.contains(expected) && !err.contains(forbidden), "{cmd}: {what} execute error: {err}");
        assert!(Arc::ptr_eq(&before, &s.active().unwrap().doc), "{cmd}: {what}: document changed");
        assert_eq!(s.active().unwrap().history.past_len(), history, "{cmd}: {what}: history changed");
    }
}

#[test]
fn a_group_plus_a_layer_is_refused() {
    let (mut s, a, b) = setup();
    s.select_layer(a).unwrap();
    s.execute("layer.groupLayers", json!({})).unwrap();
    let group = s.active().unwrap().active_layer.unwrap();
    s.restore_layer_selection(Some(b), &[group, b], Some(group)).unwrap();
    assert_refused(&mut s, "a group plus a layer", "select a single layer", "unlink");
}

#[test]
fn a_layer_with_a_linked_partner_is_refused() {
    let (mut s, a, b) = setup();
    s.restore_layer_selection(Some(b), &[a, b], Some(a)).unwrap();
    s.execute("layer.linkLayers", json!({})).unwrap();
    // Both linked layers selected: multiple-layer message applies.
    assert_refused(&mut s, "two selected linked layers", "select a single layer", "unlink");
    // Single linked layer selected: message tells the user to unlink first.
    s.select_layer(a).unwrap();
    assert_refused(&mut s, "a linked layer", "unlink", "select a single layer");
}

#[test]
fn a_group_alone_and_an_unlinked_layer_stay_enabled() {
    let (mut s, a, b) = setup();
    for cmd in COMMANDS {
        assert!(s.is_enabled(cmd), "{cmd}: one layer");
    }
    s.select_layer(a).unwrap();
    s.execute("layer.groupLayers", json!({})).unwrap();
    let group = s.active().unwrap().active_layer.unwrap();
    s.restore_layer_selection(Some(group), &[group], Some(group)).unwrap();
    assert!(!several_layers_selected(&s.active().unwrap().doc, &[group]), "a group alone is not measured");
    assert!(several_layers_selected(&s.active().unwrap().doc, &[group, b]), "a group plus a layer");
}
