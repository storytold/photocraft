//! #18500: `edit.transform.warp` refuses, with no History step, the targets the menu greys: more than one layer, a
//! layer that linked layers move with, and a group. One layer still warps. Smart object, type and shape layers among
//! several selected layers, and hidden or locked linked partners, are in `warp_mixed_targets_refused_tests.rs`.

use super::*;

const WARP: &str = "edit.transform.warp";
const SMART: &str = "layer.smartObjects.warp";

fn arc() -> Value {
    json!({"style": "arc", "bend": 50})
}

fn doc(s: &Session) -> &Document {
    &s.active().unwrap().doc
}

fn states(s: &Session) -> usize {
    s.active().unwrap().history.past_len()
}

fn document() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 200, "height": 160})).unwrap();
    s
}

/// A new pixel layer with a filled rectangle.
fn pixel_layer(s: &mut Session, r: Rect) -> LayerId {
    let id = LayerId(s.execute("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap());
    s.edit("fill", |doc, _| {
        let surface = doc.layer_mut(id).unwrap().surface_mut().unwrap();
        let px = photocraft_raster::from_rgba(&surface.format(), [1.0, 0.0, 0.0, 1.0]);
        surface.fill_rect(r, &px);
        Ok(())
    })
    .unwrap();
    id
}

/// Three pixel layers, bottom to top.
fn three_layers() -> (Session, [LayerId; 3]) {
    let mut s = document();
    let ids = [Rect::new(10, 10, 70, 60), Rect::new(80, 20, 150, 70), Rect::new(30, 90, 120, 150)].map(|r| pixel_layer(&mut s, r));
    (s, ids)
}

/// Selects `ids`; the last one is the active layer.
fn select(s: &mut Session, ids: &[LayerId]) {
    s.execute("layer.select", json!({"layer": ids[0].0})).unwrap();
    for id in &ids[1..] {
        s.execute("layer.select", json!({"layer": id.0, "mode": "add"})).unwrap();
    }
}

/// Groups `ids` and returns the group.
fn group(s: &mut Session, ids: &[LayerId]) -> LayerId {
    select(s, ids);
    LayerId(s.execute("layer.groupLayers", json!({})).unwrap()["layer"].as_u64().unwrap())
}

fn link(s: &mut Session, ids: &[LayerId]) {
    select(s, ids);
    s.execute("layer.linkLayers", json!({})).unwrap();
}

/// The warp is refused: the command is disabled for the selection, the call fails, and neither the document nor the
/// History changes.
fn assert_refused(s: &mut Session, params: Value, case: &str) {
    let (before, states_before) = (doc(s).clone(), states(s));
    if params.get("layer").is_none() {
        assert!(s.disabled_reason(WARP).is_some(), "{case}: the command stays enabled");
    }
    let reply = s.execute(WARP, params);
    assert!(reply.is_err(), "{case}: the warp ran, {reply:?}");
    assert!(*doc(s) == before, "{case}: nothing changed");
    assert_eq!(states(s), states_before, "{case}: no History state");
}

/// The warp runs on `layer` alone: it changes, no other layer does, and one History state is added.
fn assert_warps(s: &mut Session, params: Value, layer: LayerId, case: &str) {
    let (before, states_before) = (doc(s).clone(), states(s));
    s.execute(WARP, params).unwrap_or_else(|e| panic!("{case}: {e}"));
    // A group holds its layers, so it differs whenever one of them does: compare the layers themselves.
    for (_, _, l) in doc(s).walk().into_iter().filter(|(_, _, l)| !l.is_group()) {
        assert_eq!(Some(l) != before.layer(l.id), l.id == layer, "{case}: only the warped layer changes, layer {}", l.name);
    }
    assert_eq!(states(s), states_before + 1, "{case}: one History state");
}

#[test]
fn more_than_one_target_is_refused() {
    let (mut s, [a, b, _]) = three_layers();
    select(&mut s, &[a, b]);
    assert_refused(&mut s, arc(), "two layers");
    // A named layer is checked as the active one, and it is still one of two selected layers.
    let mut named = arc();
    named["layer"] = json!(a.0);
    assert_refused(&mut s, named, "a named layer among two selected");
    s.execute("select.rect", json!({"x": 20, "y": 20, "width": 100, "height": 40})).unwrap();
    assert_refused(&mut s, arc(), "two layers with a pixel selection");

    let (mut s, [a, b, c]) = three_layers();
    let g = group(&mut s, &[a, b]);
    select(&mut s, &[g, c]);
    assert_refused(&mut s, arc(), "a group plus a layer");
    select(&mut s, &[a, b]);
    assert_refused(&mut s, arc(), "two layers inside a group");
}

#[test]
fn a_group_is_refused() {
    let (mut s, [a, b, c]) = three_layers();
    let two = group(&mut s, &[a, b]);
    select(&mut s, &[two]);
    assert_refused(&mut s, arc(), "a group with two children");
    let one = group(&mut s, &[c]);
    select(&mut s, &[one]);
    assert_refused(&mut s, arc(), "a group with one child");

    // A call that names the group, with a pixel layer active.
    select(&mut s, &[c]);
    let mut params = arc();
    params["layer"] = json!(two.0);
    assert_refused(&mut s, params, "a named group");

    // The group is refused as the active layer of a selection that holds a smart object too.
    let (mut s, [a, b, c]) = three_layers();
    let g = group(&mut s, &[a, b]);
    select(&mut s, &[c]);
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    let smart = s.active().unwrap().active_layer.unwrap();
    select(&mut s, &[smart, g]);
    assert!(s.disabled_reason(WARP).is_some_and(|why| why.contains("group")), "the refusal names the group");
    assert_refused(&mut s, arc(), "a group, active, selected with a smart object");
}

#[test]
fn a_layer_that_linked_layers_move_with_is_refused() {
    let (mut s, [a, b, _]) = three_layers();
    link(&mut s, &[a, b]);
    select(&mut s, &[a]);
    assert_refused(&mut s, arc(), "a linked layer");
}

#[test]
fn one_layer_keeps_warping() {
    let (mut s, [a, b, c]) = three_layers();
    select(&mut s, &[c]);
    assert_warps(&mut s, arc(), c, "one pixel layer");

    group(&mut s, &[a, b]);
    select(&mut s, &[a]);
    assert_warps(&mut s, arc(), a, "one layer inside a group");

    select(&mut s, &[b]);
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    let smart = s.active().unwrap().active_layer.unwrap();
    assert_warps(&mut s, arc(), smart, "a smart object");
}

/// A call that names a layer is checked on that layer, so one outside the selection counts alone.
#[test]
fn a_call_naming_a_layer_outside_the_selection_warps_it() {
    let (mut s, [a, b, c]) = three_layers();
    select(&mut s, &[a, b]);
    let mut params = arc();
    params["layer"] = json!(c.0);
    assert_warps(&mut s, params, c, "a named layer outside the selection");
}

/// The receiver is a single mask, even when its host is linked to other layers.
#[test]
fn isolated_mask_warp_does_not_inherit_the_hosts_linked_partners() {
    for linked in [false, true] {
        for named in [false, true] {
            let (mut s, [a, b, _]) = three_layers();
            link(&mut s, &[a, b]);
            select(&mut s, &[b]);
            s.execute("layer.layerMask.revealAll", json!({})).unwrap();
            s.execute("layer.layerMask.linked", json!({"linked":linked})).unwrap();
            s.edit("pattern", |doc, _| {
                doc.layer_mut(b).unwrap().mask.as_mut().unwrap().surface.fill_rect(Rect::new(92, 30, 116, 54), &[0.0]);
                Ok(())
            })
            .unwrap();
            let mut params = arc();
            if named {
                params["layer"] = json!(b.0);
                params["target"] = json!("mask");
            } else {
                s.execute("channel.target", json!({"channel":"mask"})).unwrap();
            }
            if linked {
                assert_refused(&mut s, params.clone(), "the whole link group would warp");
                s.execute("select.rect", json!({"x":90,"y":28,"width":44,"height":40})).unwrap();
            }
            assert!(s.is_enabled_with(WARP, &params));
            let original = doc(&s).clone();
            assert_warps(&mut s, params, b, "isolated mask");
            assert_eq!(doc(&s).layer(b).unwrap().content, original.layer(b).unwrap().content);
            assert_ne!(doc(&s).layer(b).unwrap().mask, original.layer(b).unwrap().mask);
        }
    }
}

#[test]
fn linked_mask_flip_uses_the_centre_of_all_layers_that_move() {
    let (mut s, [a, b, c]) = three_layers();
    link(&mut s, &[a, b]);
    select(&mut s, &[a]);
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    let before = doc(&s).clone();
    s.execute("edit.transform.flipHorizontal", json!({"target":"mask"})).unwrap();
    // Combined extent x=10..150. Reflect both squares around x=80.
    let bounds = |id| doc(&s).layer(id).unwrap().surface().unwrap().content_bounds();
    assert_eq!(bounds(a), Rect::new(90, 10, 150, 60));
    assert_eq!(bounds(b), Rect::new(10, 20, 80, 70));
    assert_eq!(doc(&s).layer(c), before.layer(c));

    // Naming a layer uses its own centre (x=40), as in the Properties panel.
    assert!(s.undo());
    s.execute("edit.transform.flipHorizontal", json!({"layer":a.0, "target":"mask"})).unwrap();
    let bounds = |id| doc(&s).layer(id).unwrap().surface().unwrap().content_bounds();
    assert_eq!(bounds(a), Rect::new(10, 10, 70, 60));
    assert_eq!(bounds(b), Rect::new(-70, 20, 0, 70));
    assert_eq!(doc(&s).layer(c), before.layer(c));
}

#[test]
fn smart_object_warp_edits_only_the_object_or_its_isolated_mask_with_other_layers() {
    for linked in [false, true] {
        let (mut s, [a, b, _]) = three_layers();
        select(&mut s, &[b]);
        s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
        let smart = s.active().unwrap().active_layer.unwrap();
        s.execute("layer.layerMask.revealAll", json!({})).unwrap();
        s.edit("pattern", |doc, _| {
            doc.layer_mut(smart).unwrap().mask.as_mut().unwrap().surface.fill_rect(Rect::new(92, 30, 116, 54), &[0.0]);
            Ok(())
        })
        .unwrap();
        if linked {
            link(&mut s, &[a, smart]);
            select(&mut s, &[smart]);
        } else {
            select(&mut s, &[a, smart]);
        }
        let params = json!({"target":"mask","style":"arc","bend":50});
        let before = doc(&s).clone();
        let steps = states(&s);
        assert!(!s.is_enabled_with(WARP, &params));
        assert_refused(&mut s, params.clone(), "Edit Warp would carry the other layer");
        assert!(s.is_enabled(SMART));
        let raster = json!({"layer":a.0,"style":"arc","bend":30});
        assert!(!s.is_enabled_with(SMART, &raster));
        assert!(s.execute(SMART, raster).is_err());
        assert_eq!(doc(&s), &before);
        assert_eq!(states(&s), steps);
        let selected = s.active().unwrap().selected_layers().to_vec();
        for whole in [
            arc(),
            params.clone(),
            json!({"layer":smart.0,"style":"arc","bend":30}),
            json!({"style":"arc","bend":50,"target":null}),
            json!({"style":"arc","bend":50,"target":"pixels"}),
            json!({"style":"arc","bend":50,"target":"filterMask"}),
        ] {
            assert!(s.is_enabled_with(SMART, &whole), "{whole}");
            s.execute(SMART, whole).unwrap();
            assert!(matches!(&doc(&s).layer(smart).unwrap().content, LayerContent::Smart(sm) if sm.warp.is_some()));
            assert_ne!(doc(&s).layer(smart).unwrap().mask, before.layer(smart).unwrap().mask);
            assert_eq!(doc(&s).layer(a), before.layer(a));
            assert_eq!(s.active().unwrap().selected_layers(), selected);
            assert_eq!(states(&s), steps + 1);
            assert!(s.undo());
            assert_eq!(doc(&s), &before);
            assert_eq!(states(&s), steps);
        }
        select(&mut s, &[smart]);
        s.execute("select.rect", json!({"x":90,"y":28,"width":44,"height":40})).unwrap();
        let before = doc(&s).clone();
        assert!(s.is_enabled_with(SMART, &params));
        s.execute(SMART, params).unwrap();
        assert_eq!(doc(&s).layer(a), before.layer(a));
        assert_eq!(doc(&s).layer(smart).unwrap().content, before.layer(smart).unwrap().content);
        assert_ne!(doc(&s).layer(smart).unwrap().mask, before.layer(smart).unwrap().mask);
    }
}

#[test]
fn warp_preflight_checks_the_named_masks_link_group_in_both_directions() {
    for command in [WARP, SMART] {
        let (mut s, [a, b, partner]) = three_layers();
        let as_smart = |s: &mut Session, id| {
            select(s, &[id]);
            s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
            let smart = s.active().unwrap().active_layer.unwrap();
            s.execute("layer.layerMask.revealAll", json!({})).unwrap();
            smart
        };
        let single = as_smart(&mut s, a);
        let linked = as_smart(&mut s, b);
        link(&mut s, &[linked, partner]);
        for (active, named) in [(single, linked), (linked, single)] {
            let allowed = command == SMART || named == single;
            select(&mut s, &[active]);
            let params = json!({"layer":named.0,"target":"mask","style":"arc","bend":50});
            let before = doc(&s).clone();
            let steps = states(&s);
            assert_eq!(s.is_enabled_with(command, &params), allowed);
            assert_eq!(s.disabled_reason_with(command, &params).is_none(), allowed);
            assert_eq!(s.execute(command, params).is_ok(), allowed);
            assert_eq!(s.active().unwrap().active_layer, Some(active));
            assert_eq!(doc(&s).layer(active), before.layer(active));
            assert_eq!(doc(&s).layer(partner), before.layer(partner));
            assert_eq!(doc(&s).layer(named) != before.layer(named), allowed);
            assert!(matches!(&doc(&s).layer(named).unwrap().content, LayerContent::Smart(sm) if sm.warp.is_some() == allowed));
            assert_eq!(states(&s), steps + usize::from(allowed));
        }
    }
}

#[test]
fn a_refused_isolated_warp_leaves_the_pending_saved_channel_in_place() {
    for command in [WARP, "layer.smartObjects.warp"] {
        let (mut s, [partner, host, _]) = three_layers();
        select(&mut s, &[host]);
        if command != WARP {
            s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
        }
        let host = s.active().unwrap().active_layer.unwrap();
        link(&mut s, &[partner, host]);
        select(&mut s, &[host]);
        s.execute("layer.layerMask.revealAll", json!({})).unwrap();
        s.edit("Lock Position", |doc, _| {
            doc.layer_mut(host).unwrap().locks.position = true;
            Ok(())
        })
        .unwrap();
        s.execute("select.rect", json!({"x":90,"y":28,"width":44,"height":40})).unwrap();
        s.execute("channel.new", json!({"fill":"selection"})).unwrap();
        let original = doc(&s).clone();
        let steps = states(&s);
        s.execute("select.float", json!({"target":{"channel":0},"dx":1})).unwrap();
        let preview = crate::float_cmds::displayed(s.active().unwrap(), (0, 0)).unwrap();
        assert_ne!(preview.channels, original.channels);
        for target in [json!("mask"), json!({"channel":999}), json!("quickMask")] {
            let p = json!({"target":target,"style":"arc","bend":40});
            assert!(!s.is_enabled_with(command, &p));
            assert!(s.execute(command, p).is_err());
            assert_eq!(doc(&s), &original);
            assert_eq!(states(&s), steps);
            assert_eq!(crate::float_cmds::floating(s.active().unwrap()).unwrap().offset, (1, 0));
        }
        // Bad geometry is diagnosed by the command body, after admission.
        assert!(s.execute(command, json!({"target":{"channel":0},"style":"invalid"})).is_err());
        assert_eq!(doc(&s), &original);
        assert_eq!(states(&s), steps);
        assert_eq!(crate::float_cmds::displayed(s.active().unwrap(), (0, 0)).unwrap(), preview);
        assert_eq!(s.execute("select.drop", json!({})).unwrap()["dropped"], true);
        assert_eq!(doc(&s), &preview);
        assert_eq!(states(&s), steps + 1);
    }
}

#[test]
fn warp_menu_checks_single_colour_indices_like_sets() {
    let (mut s, _) = three_layers();
    for target in [json!({"color":99}), json!({"colors":[99]})] {
        let p = json!({"target":target,"style":"arc","bend":50});
        assert!(s.disabled_reason_with(WARP, &p).is_some());
        assert!(s.execute(WARP, p).is_err());
    }
}
