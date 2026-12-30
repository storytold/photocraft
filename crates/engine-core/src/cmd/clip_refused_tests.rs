//! #30561: `layer.createClippingMask` is disabled and changes neither layers nor History for a
//! group or artboard, the bottom layer inside a group, the Background, and several selected layers
//! that are not adjacent. Clipping onto a pixel layer, the Background, a group or a hidden layer,
//! between two layers inside a group, and on a layer with Lock All still work; a clipped group in
//! an opened file is kept; several adjacent layers with a group among them keep today's behaviour.

use super::*;

const CLIP: &str = "layer.createClippingMask";

fn doc(s: &Session) -> &Document {
    &s.active().unwrap().doc
}

fn states(s: &Session) -> usize {
    s.active().unwrap().history.past_len()
}

fn layer_id(v: Value) -> LayerId {
    LayerId(v["layer"].as_u64().unwrap())
}

fn select_only(s: &mut Session, id: LayerId) {
    s.execute("layer.select", json!({"layer": id.0})).unwrap();
}

fn select_many(s: &mut Session, ids: &[LayerId]) {
    select_only(s, ids[0]);
    for &id in &ids[1..] {
        s.execute("layer.select", json!({"layer": id.0, "mode": "add"})).unwrap();
    }
}

fn assert_refused(s: &mut Session, label: &str) {
    let before_doc = doc(s).clone();
    let before_states = states(s);
    assert!(!s.is_enabled(CLIP), "{label}: command must be disabled");
    let reply = s.execute(CLIP, json!({}));
    assert!(reply.is_err(), "{label}: command must fail, got {reply:?}");
    assert!(*doc(s) == before_doc, "{label}: layers must not change");
    assert_eq!(states(s), before_states, "{label}: history must not change");
}

#[test]
fn refused_for_group_and_artboard() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 40})).unwrap();
    let group = layer_id(s.execute("layer.new.group", json!({"name": "G"})).unwrap());
    select_only(&mut s, group);
    assert_refused(&mut s, "a group selected alone");

    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 40})).unwrap();
    let layer = layer_id(s.execute("layer.new.layer", json!({"name": "L"})).unwrap());
    select_only(&mut s, layer);
    let board = layer_id(s.execute("layer.new.artboardFromLayers", json!({})).unwrap());
    assert!(doc(&s).layer(board).is_some_and(|l| l.artboard().is_some()));
    select_only(&mut s, board);
    assert_refused(&mut s, "an artboard selected alone");
}

#[test]
fn refused_for_bottom_layer_inside_group() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 40})).unwrap();
    let a = layer_id(s.execute("layer.new.layer", json!({"name": "A"})).unwrap());
    let b = layer_id(s.execute("layer.new.layer", json!({"name": "B"})).unwrap());
    select_many(&mut s, &[a, b]);
    s.execute("layer.groupLayers", json!({})).unwrap();

    select_only(&mut s, a);
    assert_refused(&mut s, "the bottom layer inside a group");
}

#[test]
fn refused_for_background() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 40})).unwrap();
    let bg = doc(&s).layers[0].id;
    assert!(doc(&s).is_background(bg));
    select_only(&mut s, bg);
    assert_refused(&mut s, "a lone Background");

    let _top = layer_id(s.execute("layer.new.layer", json!({"name": "Top"})).unwrap());
    select_only(&mut s, bg);
    assert_refused(&mut s, "the Background with another layer above it");
}

#[test]
fn refused_for_non_adjacent_selected_layers() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 40})).unwrap();
    let bg = doc(&s).layers[0].id;
    let l1 = layer_id(s.execute("layer.new.layer", json!({"name": "L1"})).unwrap());
    let _l2 = layer_id(s.execute("layer.new.layer", json!({"name": "L2"})).unwrap());
    let l3 = layer_id(s.execute("layer.new.layer", json!({"name": "L3"})).unwrap());

    select_many(&mut s, &[bg, l3]);
    assert_refused(&mut s, "Background and non-adjacent top layer");

    select_many(&mut s, &[l1, l3]);
    assert_refused(&mut s, "two non-adjacent pixel layers");

    // Non-adjacent layers inside a group, and a layer inside a group with one outside.
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 40})).unwrap();
    let outside = layer_id(s.execute("layer.new.layer", json!({"name": "Outside"})).unwrap());
    let c0 = layer_id(s.execute("layer.new.layer", json!({"name": "C0"})).unwrap());
    let c1 = layer_id(s.execute("layer.new.layer", json!({"name": "C1"})).unwrap());
    let c2 = layer_id(s.execute("layer.new.layer", json!({"name": "C2"})).unwrap());
    select_many(&mut s, &[c0, c1, c2]);
    let group = layer_id(s.execute("layer.groupLayers", json!({})).unwrap());

    select_many(&mut s, &[c0, c2]);
    assert_refused(&mut s, "non-adjacent layers inside a group");

    select_many(&mut s, &[outside, c0]);
    assert_refused(&mut s, "layers across a group boundary");

    select_many(&mut s, &[group, c0]);
    assert_refused(&mut s, "a group and its own child");
}

#[test]
fn allowed_onto_pixel_background_group_hidden_and_inside_group() {
    // Onto Background, onto a pixel layer, onto a hidden layer, onto a group.
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 40})).unwrap();
    let over_bg = layer_id(s.execute("layer.new.layer", json!({"name": "OverBG"})).unwrap());
    assert!(s.is_enabled(CLIP));
    s.execute(CLIP, json!({})).unwrap();
    assert!(doc(&s).layer(over_bg).unwrap().clipped, "clip onto Background");

    let base = layer_id(s.execute("layer.new.layer", json!({"name": "Base"})).unwrap());
    let over_pixel = layer_id(s.execute("layer.new.layer", json!({"name": "OverPixel"})).unwrap());
    assert!(s.is_enabled(CLIP));
    s.execute(CLIP, json!({})).unwrap();
    assert!(doc(&s).layer(over_pixel).unwrap().clipped, "clip onto pixel layer");

    let hidden = layer_id(s.execute("layer.new.layer", json!({"name": "Hidden"})).unwrap());
    s.execute("layer.hideLayers", json!({"layer": hidden.0})).unwrap();
    let over_hidden = layer_id(s.execute("layer.new.layer", json!({"name": "OverHidden"})).unwrap());
    assert!(s.is_enabled(CLIP));
    s.execute(CLIP, json!({})).unwrap();
    assert!(doc(&s).layer(over_hidden).unwrap().clipped, "clip onto hidden layer");

    let group = layer_id(s.execute("layer.new.group", json!({"name": "G"})).unwrap());
    s.edit("close group", |doc, _| {
        if let LayerContent::Group(g) = &mut doc.layer_mut(group).unwrap().content {
            g.expanded = false;
        }
        Ok(())
    })
    .unwrap();
    let over_group = layer_id(s.execute("layer.new.layer", json!({"name": "OverGroup"})).unwrap());
    assert_eq!(doc(&s).path_of(over_group).unwrap().len(), 1, "OverGroup sits above G, not inside it");
    select_only(&mut s, over_group);
    assert!(s.is_enabled(CLIP));
    s.execute(CLIP, json!({})).unwrap();
    assert!(doc(&s).layer(over_group).unwrap().clipped, "clip onto group");
    let _ = base;

    // Between two layers inside a group.
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 40})).unwrap();
    let c0 = layer_id(s.execute("layer.new.layer", json!({"name": "C0"})).unwrap());
    let c1 = layer_id(s.execute("layer.new.layer", json!({"name": "C1"})).unwrap());
    select_many(&mut s, &[c0, c1]);
    s.execute("layer.groupLayers", json!({})).unwrap();

    select_only(&mut s, c1);
    assert!(s.is_enabled(CLIP));
    s.execute(CLIP, json!({})).unwrap();
    assert!(doc(&s).layer(c1).unwrap().clipped, "clip upper layer onto lower inside group");
}

#[test]
fn allowed_with_lock_all() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 40})).unwrap();
    let locked = layer_id(s.execute("layer.new.layer", json!({"name": "Locked"})).unwrap());
    s.execute("layer.setProps", json!({"layer": locked.0, "locks": {"all": true}})).unwrap();
    assert!(doc(&s).layer(locked).unwrap().locks.all);
    select_only(&mut s, locked);
    assert!(s.is_enabled(CLIP), "Lock All still allows clipping");
    s.execute(CLIP, json!({})).unwrap();
    assert!(doc(&s).layer(locked).unwrap().clipped);
}

#[test]
fn clipped_group_in_opened_file_is_kept() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 32, "height": 32})).unwrap();
    let _base = layer_id(s.execute("layer.new.layer", json!({"name": "Base"})).unwrap());
    let group = layer_id(s.execute("layer.new.group", json!({"name": "ClippedGroup"})).unwrap());
    s.edit("clip group", |doc, _| {
        doc.layer_mut(group).unwrap().clipped = true;
        Ok(())
    })
    .unwrap();
    let path = std::env::temp_dir().join(format!("photocraft_clip_group_{}.psd", std::process::id()));
    s.execute("file.saveACopy", json!({"path": path.to_str().unwrap()})).unwrap();

    let mut opened = crate::session();
    opened.execute("file.openAs", json!({"path": path.to_str().unwrap()})).unwrap();
    let _ = std::fs::remove_file(&path);

    let found = doc(&opened).walk().into_iter().find(|(_, _, l)| l.name == "ClippedGroup").map(|(_, _, l)| l.clipped);
    assert_eq!(found, Some(true), "a clipped group in an opened file stays clipped");
}

#[test]
fn unmeasured_adjacent_layers_with_group_keeps_todays_behaviour() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 40})).unwrap();
    let base = layer_id(s.execute("layer.new.layer", json!({"name": "Base"})).unwrap());
    let group = layer_id(s.execute("layer.new.group", json!({"name": "G"})).unwrap());
    select_many(&mut s, &[base, group]);
    assert!(s.is_enabled(CLIP), "adjacent layers with a group among them keep today's behaviour");
    s.execute(CLIP, json!({})).unwrap();
    assert!(doc(&s).layer(group).unwrap().clipped);
}
