//! #30479: layers linked to a selected layer are distributed as if they were selected.

use super::{LayerId, Rect, Session, json};
use crate::layer_multi_cmds::set_selection;

fn rectangle(s: &mut Session, bounds: Rect) -> LayerId {
    let id = LayerId(s.execute("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap());
    s.edit("Paint", |doc, _| {
        doc.layer_mut(id).unwrap().surface_mut().unwrap().fill_rect(bounds, &[1.0, 0.0, 0.0, 1.0]);
        Ok(())
    })
    .unwrap();
    id
}

fn select(s: &mut Session, ids: &[LayerId]) {
    set_selection(s, ids.to_vec(), None, None).unwrap();
}

/// The left edges of `ids` after Distribute › Left Edges.
fn left_edges(s: &mut Session, ids: [LayerId; 4]) -> [i32; 4] {
    s.execute("layer.distribute.leftEdges", json!({})).unwrap();
    ids.map(|id| left(s, id))
}

fn left(s: &Session, id: LayerId) -> i32 {
    s.active().unwrap().doc.layer(id).unwrap().surface().unwrap().content_bounds().x0
}

/// The issue's layers A, B, C and D, with the layers at `linked` linked.
fn document(linked: [usize; 2]) -> (Session, [LayerId; 4]) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 400, "height": 300})).unwrap();
    let ids = [Rect::new(20, 30, 60, 70), Rect::new(150, 100, 211, 131), Rect::new(250, 150, 280, 230), Rect::new(330, 60, 350, 110)]
        .map(|bounds| rectangle(&mut s, bounds));
    select(&mut s, &linked.map(|i| ids[i]));
    s.execute("layer.linkLayers", json!({})).unwrap();
    (s, ids)
}

#[test]
fn a_linked_layer_is_distributed_as_if_it_were_selected() {
    // Two selected layers and a linked third one: B goes halfway between A and C.
    let (mut s, ids @ [a, b, c, d]) = document([0, 2]);
    select(&mut s, &[a, b]);
    assert!(s.is_enabled("layer.distribute.leftEdges"));
    assert_eq!(left_edges(&mut s, ids), [20, 135, 250, 330]);
    s.execute("layer.distribute.vertically", json!({})).unwrap();
    assert_eq!(s.active().unwrap().doc.layer(b).unwrap().surface().unwrap().content_bounds().y0, 95);
    select(&mut s, &[b, d]);
    assert!(!s.is_enabled("layer.distribute.leftEdges"), "neither has a linked layer");
    // C, linked to A, is locked. It is the fixed end, so only the check before the moves refuses it, whether C is
    // selected as well or not. Lock All leaves the menu enabled.
    for lock_all in [true, false] {
        s.edit("Lock", |doc, _| {
            let locks = &mut doc.layer_mut(c).unwrap().locks;
            (locks.all, locks.position) = (lock_all, !lock_all);
            Ok(())
        })
        .unwrap();
        for selected in [&[a, b][..], &[a, b, c]] {
            select(&mut s, selected);
            assert_eq!(s.is_enabled("layer.distribute.leftEdges"), lock_all, "{selected:?}");
            let refusal = s.execute("layer.distribute.leftEdges", json!({})).unwrap_err().to_string();
            assert!(refusal.contains("position-locked"), "{refusal}");
        }
    }
    assert!(!s.is_enabled("layer.distribute.leftEdges"));

    let (mut s, ids @ [.., d]) = document([0, 2]);
    let background = s.active().unwrap().doc.background().unwrap().id;
    select(&mut s, &[background, d]);
    s.execute("layer.linkLayers", json!({})).unwrap();
    select(&mut s, &ids);
    assert!(s.disabled_reason("layer.distribute.leftEdges").unwrap().contains("Background"));

    // The linked layer moves by itself, whether it is selected as well or not.
    for with_c in [false, true] {
        let (mut s, ids @ [a, b, c, d]) = document([0, 2]);
        select(&mut s, &[a, b, d, c][..if with_c { 4 } else { 3 }]);
        assert_eq!(left_edges(&mut s, ids), [20, 123, 227, 330], "C selected: {with_c}");
    }

    // A linked layer without content cannot be spaced, so it (and its mask) still follows its partner.
    let (mut s, [a, b, c, d]) = document([1, 3]);
    s.edit("Mask only", |doc, _| {
        let mut mask = photocraft_doc::LayerMask::hide_all();
        mask.surface.fill_rect(Rect::new(330, 60, 350, 110), &[1.0]);
        let layer = doc.layer_mut(d).unwrap();
        layer.surface_mut().unwrap().fill_rect(Rect::new(0, 0, 400, 300), &[0.0; 4]);
        layer.mask = Some(mask);
        Ok(())
    })
    .unwrap();
    select(&mut s, &[a, b, c]);
    s.execute("layer.distribute.leftEdges", json!({})).unwrap();
    let mask = s.active().unwrap().doc.layer(d).unwrap().mask.as_ref().unwrap().surface.content_bounds();
    assert_eq!((left(&s, b), mask.x0), (135, 315));
}

#[test]
fn a_pixel_selection_or_a_link_into_a_group_keeps_linked_layers_following() {
    for grouped in [false, true] {
        // D is linked to B, which moves 15 px to the left.
        let (mut s, ids @ [a, b, c, d]) = document([1, 3]);
        if grouped {
            select(&mut s, &[d]);
            s.execute("layer.groupLayers", json!({})).unwrap();
        }
        select(&mut s, &[a, b]);
        if !grouped {
            s.execute("select.rect", json!({"x": 0, "y": 0, "width": 400, "height": 300})).unwrap();
        }
        assert!(!s.is_enabled("layer.distribute.leftEdges"));
        select(&mut s, &[a, b, c]);
        assert_eq!(left_edges(&mut s, ids), [20, 135, 250, 315], "grouped: {grouped}");
    }
}

#[test]
fn a_linked_group_around_selected_layers_keeps_todays_behaviour() {
    let (mut s, [a, b, c, d]) = document([1, 2]);
    select(&mut s, &[b, c]);
    s.execute("layer.linkLayers", json!({"linked": false})).unwrap();
    let group = LayerId(s.execute("layer.groupLayers", json!({})).unwrap()["layer"].as_u64().unwrap());
    select(&mut s, &[a, group]);
    s.execute("layer.linkLayers", json!({})).unwrap();
    select(&mut s, &[a, b]);
    assert!(!s.is_enabled("layer.distribute.leftEdges"), "the group is not a third layer");
    // Not measured: the group follows A, which stays, and does not take a place of its own.
    select(&mut s, &[a, b, c, d]);
    assert_eq!(left_edges(&mut s, [a, b, c, d]), [20, 150, 250, 330]);
}
