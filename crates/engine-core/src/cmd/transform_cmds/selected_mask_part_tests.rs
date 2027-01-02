//! #27482: a transform of a selected part of a layer mask leaves the background colour behind, and only Lock all
//! keeps the part in place, for the transform and for a drag of it.

use photocraft_doc::LayerId;
use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::Session;

const PART: Rect = Rect::new(8, 8, 16, 16);

/// A 64 x 48 px document at background colour grey 128 whose upper layer (`content`) has a white mask with a black
/// patch at [`PART`], and the patch selected.
fn patched(content: &str) -> (Session, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 64, "height": 48, "background": "white"})).unwrap();
    match content {
        "adjustment" => s.execute("layer.newAdjustmentLayer.invert", json!({})).unwrap(),
        _ => {
            s.execute("layer.new.layer", json!({})).unwrap();
            s.execute("layer.layerMask.revealAll", json!({})).unwrap()
        }
    };
    let id = s.active().unwrap().active_layer.unwrap();
    s.edit("patch", |doc, _| {
        doc.layer_mut(id).unwrap().mask.as_mut().unwrap().surface.fill_rect(PART, &[0.0]);
        Ok(())
    })
    .unwrap();
    s.execute("select.rect", json!({"x": 8, "y": 8, "width": 8, "height": 8})).unwrap();
    s.tools.background = [128.0 / 255.0, 128.0 / 255.0, 128.0 / 255.0, 1.0];
    (s, id)
}

fn link(s: &mut Session, id: LayerId, linked: bool) {
    s.edit("link", |doc, _| {
        doc.layer_mut(id).unwrap().mask.as_mut().unwrap().linked = linked;
        Ok(())
    })
    .unwrap();
}

fn lock(s: &mut Session, id: LayerId, locks: Value) {
    s.execute("layer.setProps", json!({"layer": id.0, "locks": locks})).unwrap();
}

/// The mask's level at (`x`, `y`), 0 to 255.
fn level(s: &Session, id: LayerId, x: i32, y: i32) -> f32 {
    (s.active().unwrap().doc.layer(id).unwrap().mask.as_ref().unwrap().surface.sample_channel(x, y, 0) * 255.0).round()
}

fn move_right(s: &mut Session, target: &Value) -> crate::Result<Value> {
    s.execute("edit.transform", json!({"matrix": [1, 0, 0, 1, 24, 0], "target": target}))
}

#[test]
fn the_part_leaves_the_background_colour() {
    for content in ["adjustment", "pixels"] {
        for linked in [true, false] {
            let (mut s, id) = patched(content);
            link(&mut s, id, linked);
            move_right(&mut s, &json!("mask")).unwrap();
            let at = |x| level(&s, id, x, 12);
            assert_eq!((at(12), at(36), at(4), at(24)), (128.0, 0.0, 255.0, 255.0), "{content}, linked: {linked}");
        }
    }
}

#[test]
fn the_transform_leaves_the_same_mask_as_a_drag_of_the_part() {
    // A soft edge too: the colour covers its share of the old value.
    let soft = || {
        let (mut s, id) = patched("pixels");
        s.execute("select.modify.feather", json!({"radius": 2})).unwrap();
        (s, id)
    };
    let ((mut moved, moved_id), (mut dragged, dragged_id)) = (soft(), soft());
    move_right(&mut moved, &json!("mask")).unwrap();
    dragged.execute("select.float", json!({"dx": 24, "dy": 0, "target": "mask"})).unwrap();
    dragged.execute("select.drop", json!({})).unwrap();
    for (x, y) in (0..64).flat_map(|x| [6, 8, 12, 17].map(|y| (x, y))) {
        let (a, b) = (level(&moved, moved_id, x, y), level(&dragged, dragged_id, x, y));
        assert!((a - b).abs() <= 1.0, "({x},{y}): {a} against {b}");
    }
}

#[test]
fn a_whole_mask_an_alpha_channel_and_the_layers_own_move_keep_the_default() {
    let (mut s, id) = patched("adjustment");
    s.execute("select.deselect", json!({})).unwrap();
    move_right(&mut s, &json!("mask")).unwrap();
    assert_eq!((level(&s, id, 12, 12), level(&s, id, 36, 12)), (255.0, 0.0), "a whole mask");

    let (mut s, id) = patched("pixels");
    s.edit("paint", |doc, _| {
        doc.layer_mut(id).unwrap().surface_mut().unwrap().fill_rect(PART, &[1.0, 0.0, 0.0, 1.0]);
        Ok(())
    })
    .unwrap();
    move_right(&mut s, &json!("pixels")).unwrap();
    assert_eq!((level(&s, id, 12, 12), level(&s, id, 36, 12)), (255.0, 0.0), "the mask follows its layer's selected pixels");

    let (mut s, _) = patched("pixels");
    s.execute("select.saveSelection", json!({"name": "Alpha"})).unwrap();
    move_right(&mut s, &json!({"channel": 0})).unwrap();
    let channel = &s.active().unwrap().doc.channels[0].surface;
    assert!(channel.sample_channel(12, 12, 0) < 0.01 && channel.sample_channel(36, 12, 0) > 0.99, "an alpha channel");
}

#[test]
fn lock_position_lets_the_part_move_and_lock_all_does_not() {
    for (content, linked) in [("adjustment", true), ("adjustment", false), ("pixels", true), ("pixels", false)] {
        for (locks, moves) in [(json!({"position": true}), true), (json!({"all": true}), false)] {
            let locked = || {
                let (mut s, id) = patched(content);
                link(&mut s, id, linked);
                lock(&mut s, id, locks.clone());
                s
            };
            assert_eq!(move_right(&mut locked(), &json!("mask")).is_ok(), moves, "transform, {content}, linked: {linked}, {locks}");
            let dragged = locked().execute("select.float", json!({"dx": 24, "dy": 0, "target": "mask"}));
            assert_eq!(dragged.is_ok(), moves, "drag, {content}, linked: {linked}, {locks}");
        }
    }
}

#[test]
fn a_group_around_the_layer_locks_the_part_the_same_way() {
    for (locks, moves) in [(json!({"position": true}), true), (json!({"all": true}), false)] {
        let (mut s, id) = patched("pixels");
        let group = s.execute("layer.groupLayers", json!({})).unwrap()["layer"].as_u64().unwrap();
        lock(&mut s, LayerId(group), locks.clone());
        s.execute("layer.select", json!({"layer": id.0})).unwrap();
        assert_eq!(move_right(&mut s, &json!("mask")).is_ok(), moves, "{locks}");
    }
}

#[test]
fn a_locked_layer_inside_a_group_does_not_hold_a_part_of_the_groups_mask() {
    let (mut s, id) = patched("pixels");
    lock(&mut s, id, json!({"all": true}));
    let group = LayerId(s.execute("layer.groupLayers", json!({})).unwrap()["layer"].as_u64().unwrap());
    s.execute("select.deselect", json!({})).unwrap();
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    s.execute("select.rect", json!({"x": 8, "y": 8, "width": 8, "height": 8})).unwrap();
    move_right(&mut s, &json!("mask")).unwrap();
    assert_eq!((level(&s, group, 12, 12), level(&s, group, 36, 12)), (128.0, 255.0));
}

#[test]
fn lock_position_still_holds_the_whole_mask_and_the_pixels() {
    let (mut s, id) = patched("adjustment");
    lock(&mut s, id, json!({"position": true}));
    s.execute("select.deselect", json!({})).unwrap();
    assert!(move_right(&mut s, &json!("mask")).is_err(), "the adjustment layer's whole mask");

    let (mut s, id) = patched("pixels");
    lock(&mut s, id, json!({"position": true}));
    assert!(!s.is_enabled("select.float"), "a drag of the selected pixels");
}
