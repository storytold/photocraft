//! #25796: `layer.new.group` placed with the base or a clipped layer of a clipping stack active
//! goes directly above the top clipped layer, unclipped, without disturbing the stack.

use photocraft_doc::{Layer, LayerContent, LayerId};
use serde_json::json;

use crate::Session;
use crate::layer_place::{Place, insert_new};

fn id_of(v: &serde_json::Value) -> LayerId {
    LayerId(v["layer"].as_u64().unwrap())
}

fn select(s: &mut Session, layer: LayerId) {
    s.execute("layer.select", json!({"layer": layer.0})).unwrap();
}

/// Top-to-bottom stack string, `*` marking clipped layers and braces a group's children.
fn stack(s: &Session) -> String {
    fn list(layers: &[Layer]) -> String {
        let row = |l: &Layer| {
            let name = format!("{}{}", l.name, if l.clipped { "*" } else { "" });
            match l.children() {
                Some(kids) => format!("{name}{{{}}}", list(kids)),
                None => name,
            }
        };
        layers.iter().rev().map(row).collect::<Vec<_>>().join(", ")
    }
    list(&s.active().unwrap().doc.layers)
}

/// Document with `Background`, `Base`, `C1*`, `C2*`, and optionally `Top`.
fn clipped_stack_session(with_top: bool) -> (Session, LayerId, LayerId, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 16, "background": "white"})).unwrap();
    let base = id_of(&s.execute("layer.new.layer", json!({"name": "Base"})).unwrap());
    let c1 = id_of(&s.execute("layer.new.layer", json!({"name": "C1"})).unwrap());
    s.execute("layer.setProps", json!({"layer": c1.0, "clipped": true})).unwrap();
    let c2 = id_of(&s.execute("layer.new.layer", json!({"name": "C2"})).unwrap());
    s.execute("layer.setProps", json!({"layer": c2.0, "clipped": true})).unwrap();
    if with_top {
        s.execute("layer.new.layer", json!({"name": "Top"})).unwrap();
    }
    (s, base, c1, c2)
}

fn assert_new_group_state(s: &Session, group_id: LayerId) {
    let st = s.active().unwrap();
    let group = st.doc.layer(group_id).unwrap();
    assert!(!group.clipped, "new group must not be clipped");
    assert!(group.children().unwrap().is_empty(), "new group must be empty");
    assert!(matches!(&group.content, LayerContent::Group(g) if g.expanded), "new group must start expanded");
    assert!(group.visible, "new group must be visible");
    assert!(!group.locks.any(), "new group must be unlocked");
    assert_eq!(st.active_layer, Some(group_id), "new group must be active");
    assert_eq!(st.selected_layers(), &[group_id], "new group must be the only selected layer");
}

#[test]
fn new_group_from_base_or_clipped_layer_goes_above_clipping_stack_unclipped() {
    for with_top in [false, true] {
        let want_before = if with_top { "Top, C2*, C1*, Base, Background" } else { "C2*, C1*, Base, Background" };
        let want_after = if with_top { "Top, Group 1{}, C2*, C1*, Base, Background" } else { "Group 1{}, C2*, C1*, Base, Background" };
        for active_kind in ["Base", "C1", "C2"] {
            let (mut s, base, c1, c2) = clipped_stack_session(with_top);
            assert_eq!(stack(&s), want_before);
            let anchor = match active_kind {
                "Base" => base,
                "C1" => c1,
                _ => c2,
            };
            select(&mut s, anchor);
            let group_id = id_of(&s.execute("layer.new.group", json!({})).unwrap());
            assert_eq!(stack(&s), want_after, "with_top={with_top}, active={active_kind}");
            assert_new_group_state(&s, group_id);

            s.execute("edit.undo", json!({})).unwrap();
            assert_eq!(stack(&s), want_before, "undo restores stack for active={active_kind}");
            assert_eq!(s.active().unwrap().active_layer, Some(anchor));
            s.execute("edit.redo", json!({})).unwrap();
            assert_eq!(stack(&s), want_after, "redo reapplies stack for active={active_kind}");
            assert_new_group_state(&s, group_id);
        }
    }
}

#[test]
fn new_group_above_clipping_stack_inside_a_group_stays_inside_that_group() {
    for active_kind in ["Base", "C1", "C2"] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 16, "height": 16, "background": "white"})).unwrap();
        let outer = id_of(&s.execute("layer.new.group", json!({"name": "Outer"})).unwrap());
        let base = id_of(&s.execute("layer.new.layer", json!({"name": "Base"})).unwrap());
        let c1 = id_of(&s.execute("layer.new.layer", json!({"name": "C1"})).unwrap());
        s.execute("layer.setProps", json!({"layer": c1.0, "clipped": true})).unwrap();
        let c2 = id_of(&s.execute("layer.new.layer", json!({"name": "C2"})).unwrap());
        s.execute("layer.setProps", json!({"layer": c2.0, "clipped": true})).unwrap();
        s.execute("layer.new.layer", json!({"name": "Top"})).unwrap();
        select(&mut s, outer);
        s.execute("layer.setExpanded", json!({"layer": outer.0, "expanded": false})).unwrap();
        s.execute("layer.new.layer", json!({"name": "AboveOuter"})).unwrap();
        s.execute("layer.setExpanded", json!({"layer": outer.0, "expanded": true})).unwrap();
        assert_eq!(stack(&s), "AboveOuter, Outer{Top, C2*, C1*, Base}, Background");

        let anchor = match active_kind {
            "Base" => base,
            "C1" => c1,
            _ => c2,
        };
        select(&mut s, anchor);
        let group_id = id_of(&s.execute("layer.new.group", json!({})).unwrap());
        assert_eq!(stack(&s), "AboveOuter, Outer{Top, Group 1{}, C2*, C1*, Base}, Background", "inside Outer with active={active_kind}");
        assert_new_group_state(&s, group_id);
    }
}

#[test]
fn new_layer_and_new_group_below_and_place_auto_keep_existing_clipping_behaviour() {
    let (mut s, base, _, _) = clipped_stack_session(true);
    select(&mut s, base);
    s.execute("layer.new.layer", json!({})).unwrap();
    assert_eq!(stack(&s), "Top, C2*, C1*, Layer 1*, Base, Background", "New Layer on Base joins clip stack");

    let (mut s, _, c1, _) = clipped_stack_session(true);
    select(&mut s, c1);
    s.execute("layer.new.layer", json!({})).unwrap();
    assert_eq!(stack(&s), "Top, C2*, Layer 1*, C1*, Base, Background", "New Layer on C1 joins clip stack");

    let (mut s, _, c1, _) = clipped_stack_session(true);
    select(&mut s, c1);
    s.execute("layer.new.group", json!({"position": "below"})).unwrap();
    assert_eq!(stack(&s), "Top, C2*, C1*, Group 1*{}, Base, Background", "New Group below C1 keeps today's rule");

    let (mut s, _, _, c2) = clipped_stack_session(true);
    select(&mut s, c2);
    s.execute("layer.new.group", json!({"position": "below"})).unwrap();
    assert_eq!(stack(&s), "Top, C2*, Group 1*{}, C1*, Base, Background", "New Group below C2 keeps today's rule");

    // Other callers of Place::Auto keep their existing behaviour.
    let (s, base, _, _) = clipped_stack_session(true);
    let mut d = (*s.active().unwrap().doc).clone();
    let gid = insert_new(&mut d, Some(base), Layer::group("AutoGroup", vec![]), Place::Auto);
    assert!(d.layer(gid).unwrap().clipped, "Place::Auto keeps existing clipping behaviour");
    let names: Vec<&str> = d.layers.iter().map(|l| l.name.as_str()).collect();
    assert_eq!(names, ["Background", "Base", "AutoGroup", "C1", "C2", "Top"]);
}

#[test]
fn unmeasured_artboard_group_base_and_locked_or_hidden_active_keep_existing_behaviour() {
    // 1. Clipping stack in an artboard document.
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 32, "height": 32, "background": "white"})).unwrap();
    let board = id_of(&s.execute("layer.new.artboard", json!({"rect": [0, 0, 16, 16], "name": "Board"})).unwrap());
    select(&mut s, board);
    let base = id_of(&s.execute("layer.new.layer", json!({"name": "Base"})).unwrap());
    let c1 = id_of(&s.execute("layer.new.layer", json!({"name": "C1"})).unwrap());
    s.execute("layer.setProps", json!({"layer": c1.0, "clipped": true})).unwrap();
    let c2 = id_of(&s.execute("layer.new.layer", json!({"name": "C2"})).unwrap());
    s.execute("layer.setProps", json!({"layer": c2.0, "clipped": true})).unwrap();
    select(&mut s, base);
    s.execute("layer.new.group", json!({})).unwrap();
    assert_eq!(stack(&s), "Board{C2*, C1*, Group 1*{}, Base}, Background", "artboard document keeps today's behaviour");

    // 2. Clipping stack whose base is a group (closed group base, and clipped child active).
    for active_is_base in [true, false] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 16, "height": 16, "background": "white"})).unwrap();
        let gbase = id_of(&s.execute("layer.new.group", json!({"name": "BaseGroup"})).unwrap());
        s.execute("layer.setExpanded", json!({"layer": gbase.0, "expanded": false})).unwrap();
        let c1 = id_of(&s.execute("layer.new.layer", json!({"name": "C1"})).unwrap());
        s.execute("layer.setProps", json!({"layer": c1.0, "clipped": true})).unwrap();
        let c2 = id_of(&s.execute("layer.new.layer", json!({"name": "C2"})).unwrap());
        s.execute("layer.setProps", json!({"layer": c2.0, "clipped": true})).unwrap();
        select(&mut s, if active_is_base { gbase } else { c1 });
        s.execute("layer.new.group", json!({})).unwrap();
        let want = if active_is_base { "C2*, C1*, Group 1*{}, BaseGroup{}, Background" } else { "C2*, Group 1*{}, C1*, BaseGroup{}, Background" };
        assert_eq!(stack(&s), want, "group base keeps today's behaviour (active_is_base={active_is_base})");
    }

    // 3. Clipping stack whose active layer is locked or hidden.
    for (active_is_base, prop, want) in [
        (true, json!({"locks": {"all": true}}), "Top, C2*, C1*, Group 1*{}, Base, Background"),
        (false, json!({"locks": {"position": true}}), "Top, C2*, Group 1*{}, C1*, Base, Background"),
        (true, json!({"visible": false}), "Top, C2*, C1*, Group 1*{}, Base, Background"),
        (false, json!({"visible": false}), "Top, C2*, Group 1*{}, C1*, Base, Background"),
    ] {
        let (mut s, base, c1, _) = clipped_stack_session(true);
        let target = if active_is_base { base } else { c1 };
        let mut params = prop.as_object().unwrap().clone();
        params.insert("layer".into(), json!(target.0));
        s.execute("layer.setProps", serde_json::Value::Object(params)).unwrap();
        select(&mut s, target);
        s.execute("layer.new.group", json!({})).unwrap();
        assert_eq!(stack(&s), want, "locked/hidden active keeps today's behaviour");
    }
}
