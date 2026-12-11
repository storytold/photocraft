use super::*;
use std::sync::Arc;

const COMMANDS: [&str; 3] = [PUPPET, PERSPECTIVE, "edit.contentAwareScale"];

fn setup(grouped: bool) -> (Session, LayerId, LayerId, Option<LayerId>) {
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
    s.restore_layer_selection(Some(ids[1]), &ids, Some(ids[0])).unwrap();
    let group = if grouped {
        s.execute("layer.groupLayers", json!({})).unwrap();
        Some(s.active().unwrap().active_layer.unwrap())
    } else {
        None
    };
    s.restore_layer_selection(Some(ids[1]), &ids, Some(ids[0])).unwrap();
    (s, ids[0], ids[1], group)
}

#[test]
fn several_pixel_layers_refuse_distorts_without_edits() {
    for grouped in [false, true] {
        for cmd in COMMANDS {
            let (mut s, _, _, _) = setup(grouped);
            let before = s.active().unwrap().doc.clone();
            let history = s.active().unwrap().history.past_len();
            let params = match cmd {
                PUPPET => json!({"pins": [{"src": [4, 4], "dst": [4, 4]}, {"src": [24, 16], "dst": [20, 12]}]}),
                PERSPECTIVE => json!({"planes": [{"src": [[0, 0], [32, 0], [32, 24], [0, 24]], "dst": [[0, 0], [24, 0], [24, 16], [0, 16]]}]}),
                _ => json!({"scaleX": 50, "scaleY": 50}),
            };
            let result = s.execute(cmd, params);
            assert!(result.is_err(), "{cmd}, grouped={grouped}: {result:?}");
            assert!(!s.is_enabled(cmd), "{cmd}, grouped={grouped}");
            assert!(Arc::ptr_eq(&before, &s.active().unwrap().doc), "{cmd}: document changed");
            assert_eq!(s.active().unwrap().history.past_len(), history, "{cmd}: history changed");
        }
    }
}

#[test]
fn single_layers_and_group_plus_layer_keep_distorts_enabled() {
    for grouped in [false, true] {
        let (mut s, _, b, group) = setup(grouped);
        s.select_layer(b).unwrap();
        for cmd in COMMANDS {
            assert!(s.is_enabled(cmd), "{cmd}, grouped={grouped}");
        }
        if let Some(g) = group {
            s.restore_layer_selection(Some(b), &[g, b], Some(g)).unwrap();
            for cmd in COMMANDS {
                assert!(s.is_enabled(cmd), "{cmd}: group plus layer");
            }
        }
    }
}

#[test]
fn one_selected_linked_layer_keeps_distorts_enabled() {
    let (mut s, _, b, _) = setup(false);
    s.execute("layer.linkLayers", json!({})).unwrap();
    s.select_layer(b).unwrap();
    for cmd in COMMANDS {
        assert!(s.is_enabled(cmd), "{cmd}: one selected linked layer");
    }
}

#[test]
fn content_aware_scale_naming_its_layer_runs_with_several_layers_selected() {
    let (mut s, a, b, _) = setup(false);
    let before = s.active().unwrap().doc.clone();
    let params = json!({"layer": a.0, "scaleX": 50, "scaleY": 50});
    assert!(s.is_enabled_with("edit.contentAwareScale", &params));
    assert!(!s.is_enabled("edit.contentAwareScale"), "the menu stays greyed");
    s.execute("edit.contentAwareScale", params).unwrap();
    assert!(!Arc::ptr_eq(&before, &s.active().unwrap().doc), "the named layer was scaled");
    assert_eq!(s.active().unwrap().active_layer, Some(b), "the active layer is kept");
}

#[test]
fn a_named_layer_is_checked_by_its_own_kind_not_the_active_layers() {
    let (mut s, a, b, _) = setup(false);
    s.execute("type.create", json!({"x": 2, "y": 10, "text": "Hi", "size": 8})).unwrap();
    let text = s.active().unwrap().active_layer.unwrap();
    assert_ne!(text, a);
    // A pixel layer named while a type layer is active is enabled.
    for cmd in [PUPPET, PERSPECTIVE, "edit.contentAwareScale"] {
        assert!(s.is_enabled_with(cmd, &json!({"layer": a.0})), "{cmd}: a pixel layer named, a type layer active");
        assert!(!s.is_enabled_with(cmd, &json!({"layer": text.0})), "{cmd}: a type layer named");
    }
    // A type layer named while a pixel layer is active is not.
    s.select_layer(b).unwrap();
    for cmd in [PUPPET, PERSPECTIVE, "edit.contentAwareScale"] {
        assert!(!s.is_enabled_with(cmd, &json!({"layer": text.0})), "{cmd}: a type layer named, a pixel layer active");
    }
}

#[test]
fn a_warp_naming_its_layer_runs_with_several_layers_selected() {
    for cmd in [PUPPET, PERSPECTIVE] {
        let (mut s, a, b, _) = setup(false);
        let before = s.active().unwrap().doc.clone();
        let params = match cmd {
            PUPPET => json!({"layer": a.0, "pins": [{"src": [4, 4], "dst": [4, 4]}, {"src": [24, 16], "dst": [20, 12]}]}),
            _ => json!({"layer": a.0, "planes": [{"src": [[0, 0], [32, 0], [32, 24], [0, 24]], "dst": [[0, 0], [24, 0], [24, 16], [0, 16]]}]}),
        };
        assert!(s.is_enabled_with(cmd, &params), "{cmd}: names its layer");
        assert!(!s.is_enabled(cmd), "{cmd}: the menu stays greyed");
        let result = s.execute(cmd, params).unwrap();
        assert_eq!(result["changed"], json!(true), "{cmd}");
        assert!(!Arc::ptr_eq(&before, &s.active().unwrap().doc), "{cmd}: the named layer was warped");
        assert_eq!(s.active().unwrap().active_layer, Some(b), "{cmd}: the active layer is kept");
    }
}
