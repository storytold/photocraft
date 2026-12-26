use photocraft_doc::{Document, Layer, LayerContent, LayerId, MAX_GROUP_DEPTH};
use serde_json::{Value, json};

use super::*;
use crate::Session;

/// Background, then `A` and `B` (`B` active).
fn session() -> (Session, LayerId, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 16})).unwrap();
    let a = id(s.execute("layer.new.layer", json!({"name": "A"})).unwrap());
    let b = id(s.execute("layer.new.layer", json!({"name": "B"})).unwrap());
    (s, a, b)
}

fn id(v: Value) -> LayerId {
    LayerId(v["layer"].as_u64().unwrap())
}

fn doc(s: &Session) -> &Document {
    &s.active().unwrap().doc
}

fn top(s: &Session) -> Vec<LayerId> {
    doc(s).layers.iter().map(|l| l.id).collect()
}

fn children(s: &Session, group: LayerId) -> Vec<LayerId> {
    doc(s).layer(group).unwrap().children().unwrap().iter().map(|l| l.id).collect()
}

fn set_expanded(s: &mut Session, group: LayerId, expanded: bool) {
    s.execute("layer.setExpanded", json!({"layer": group.0, "expanded": expanded})).unwrap();
}

fn select(s: &mut Session, layer: LayerId) {
    s.execute("layer.select", json!({"layer": layer.0})).unwrap();
}

#[test]
fn new_group_follows_the_top_selected_sibling_and_undo_restores_the_selection() {
    let (mut s, a, b) = session();
    let above = id(s.execute("layer.new.layer", json!({})).unwrap());
    for [first, active] in [[b, a], [a, b]] {
        s.execute("layer.select", json!({"layers": [first.0, active.0]})).unwrap();
        let selection = s.active().unwrap().selection().to_vec();
        let group = id(s.execute("layer.new.group", json!({})).unwrap());
        assert_eq!(top(&s)[1..], [a, b, group, above]);
        assert!(children(&s, group).is_empty());
        assert_eq!(s.active().unwrap().selected_layers(), &[group]);
        assert!(s.undo());
        assert_eq!(s.active().unwrap().selection(), selection);
        assert_eq!(s.active().unwrap().active_layer, Some(active));
    }
}

#[test]
fn new_group_uses_siblings_inside_a_group_but_keeps_below_and_mixed_placement() {
    let (mut s, a, b) = session();
    select(&mut s, a);
    let parent = id(s.execute("layer.groupLayers", json!({})).unwrap());
    let child = id(s.execute("layer.new.layer", json!({})).unwrap());
    s.execute("layer.select", json!({"layers": [child.0, a.0]})).unwrap();
    let group = id(s.execute("layer.new.group", json!({})).unwrap());
    assert_eq!(children(&s, parent), [a, child, group]);
    assert!(s.undo());
    let below = id(s.execute("layer.new.group", json!({"position": "below"})).unwrap());
    assert_eq!(children(&s, parent), [below, a, child]);

    for other in [b, parent] {
        s.execute("layer.select", json!({"layers": [other.0, a.0]})).unwrap();
        let group = id(s.execute("layer.new.group", json!({})).unwrap());
        assert_eq!(children(&s, parent), [below, a, group, child]);
        assert!(s.undo());
    }
}

#[test]
fn a_new_layer_goes_inside_an_open_active_group_and_above_a_closed_one() {
    let (mut s, a, b) = session();
    select(&mut s, a);
    let g = id(s.execute("layer.groupLayers", json!({})).unwrap());
    // Closed, the group keeps the new layer out, so it goes above it.
    set_expanded(&mut s, g, false);
    let above = id(s.execute("layer.new.layer", json!({})).unwrap());
    assert_eq!(top(&s)[1..], [g, above, b]);
    assert_eq!(children(&s, g), vec![a]);
    // Opened, it takes the new layer as its top layer.
    select(&mut s, g);
    set_expanded(&mut s, g, true);
    let inside = id(s.execute("layer.new.layer", json!({})).unwrap());
    assert_eq!(children(&s, g), vec![a, inside]);
    // A new empty group is open, so the next new layer goes into it (New Group, then New Layer).
    s.execute("select.deselectLayers", json!({})).unwrap();
    let empty = id(s.execute("layer.new.group", json!({})).unwrap());
    let first = id(s.execute("layer.new.layer", json!({})).unwrap());
    assert_eq!(children(&s, empty), vec![first]);
    // The same goes for the other new layers: adjustment, fill, type and shape layers.
    select(&mut s, empty);
    for (cmd, p) in [
        ("layer.newAdjustmentLayer.invert", json!({})),
        ("layer.newFillLayer.solidColor", json!({"color": "#ff0000"})),
        ("type.create", json!({"x": 2, "y": 10, "text": "Hi"})),
        ("shape.create", json!({"kind": "rect", "rect": [1, 1, 5, 5]})),
    ] {
        select(&mut s, empty);
        let l = id(s.execute(cmd, p).unwrap());
        assert_eq!(children(&s, empty).last(), Some(&l), "{cmd} goes inside the open group");
    }
}

/// With no layer selected, the group on top of the stack decides as if it were active (#32063).
#[test]
fn with_no_layer_selected_a_new_layer_goes_inside_an_open_top_group_and_above_a_closed_one() {
    let (mut s, a, b) = session();
    select(&mut s, b);
    let g = id(s.execute("layer.groupLayers", json!({})).unwrap());
    for open in [true, false] {
        set_expanded(&mut s, g, open);
        s.execute("select.deselectLayers", json!({})).unwrap();
        let l = id(s.execute("layer.new.layer", json!({})).unwrap());
        if open {
            assert_eq!(children(&s, g), [b, l]);
        } else {
            assert_eq!(top(&s)[1..], [a, g, l]);
        }
        assert!(s.undo());
    }
}

#[test]
fn artboards_keep_shared_auto_placement_and_locked_groups_take_new_layers() {
    let (mut s, _, b) = session();
    let board = id(s.execute("layer.new.artboard", json!({"rect": [0, 0, 16, 16]})).unwrap());
    set_expanded(&mut s, board, false);
    select(&mut s, board);
    let l = id(s.execute("layer.newAdjustmentLayer.invert", json!({})).unwrap());
    assert_eq!(doc(&s).artboard_of(l), Some(board), "shared Auto callers still enter a closed artboard");
    // Photoshop puts a new layer inside an open group locked with Lock All too; the layer is
    // locked through the group.
    select(&mut s, b);
    let g = id(s.execute("layer.new.group", json!({})).unwrap());
    s.execute("layer.setProps", json!({"layer": g.0, "locks": {"all": true}})).unwrap();
    select(&mut s, g);
    let inside = id(s.execute("layer.new.layer", json!({})).unwrap());
    assert_eq!(children(&s, g), vec![inside]);
    assert!(doc(&s).effective_locks(inside).all);
}

#[test]
fn below_puts_the_new_layer_under_the_active_layer() {
    let (mut s, a, b) = session();
    let bg = top(&s)[0];
    let l = id(s.execute("layer.new.layer", json!({"position": "below"})).unwrap());
    assert_eq!(top(&s), vec![bg, a, l, b]);
    // Never under the Background, and never inside an open group.
    select(&mut s, bg);
    let l2 = id(s.execute("layer.new.layer", json!({"position": "below"})).unwrap());
    assert_eq!(top(&s)[..2], [bg, l2]);
    let g = id(s.execute("layer.new.group", json!({})).unwrap());
    let l3 = id(s.execute("layer.new.layer", json!({"position": "below"})).unwrap());
    assert!(children(&s, g).is_empty());
    let root = top(&s);
    assert_eq!(root.iter().position(|x| *x == l3).unwrap() + 1, root.iter().position(|x| *x == g).unwrap());
    assert!(s.execute("layer.new.layer", json!({"position": "yes"})).is_err());
}

/// The second and later of several new layers stack above the first, even when the first is an
/// open group: it must not swallow them.
#[test]
fn later_layers_of_a_batch_go_above_the_first() {
    let (s, _, b) = session();
    let mut d = doc(&s).clone();
    let first = insert_new(&mut d, Some(b), Layer::group("open", vec![]), Place::Auto);
    let next = Layer::raster("next", d.pixel_format());
    let second = insert_new(&mut d, Some(first), next, Place::Above);
    let root: Vec<LayerId> = d.layers.iter().map(|l| l.id).collect();
    assert_eq!(root[root.len() - 2..], [first, second]);
    assert!(d.layer(first).unwrap().children().unwrap().is_empty());
}

#[test]
fn nesting_stops_at_the_group_depth_limit() {
    let mut doc = Document::new("deep", photocraft_doc::Size::new(8, 8), photocraft_color::ColorMode::Rgb, photocraft_color::SampleType::U8);
    // A chain of open groups as deep as allowed, with a layer at the bottom.
    let mut inner = Layer::raster("deep", doc.pixel_format());
    let deep_id = inner.id;
    let mut ids = Vec::new();
    for i in 0..MAX_GROUP_DEPTH {
        let g = Layer::group(format!("g{i}"), vec![inner]);
        ids.push(g.id);
        inner = g;
    }
    doc.layers.push(inner);
    assert_eq!(doc.max_group_depth(), MAX_GROUP_DEPTH);
    let innermost = *ids.first().unwrap();
    // A plain layer fits beside `deep`, inside the innermost group (the depth stays the same)…
    let layer = Layer::raster("fits", doc.pixel_format());
    let l = insert_new(&mut doc, Some(innermost), layer, Place::Auto);
    assert_eq!(doc.max_group_depth(), MAX_GROUP_DEPTH);
    assert!(doc.layer(innermost).unwrap().children().unwrap().iter().any(|c| c.id == l));
    // …but a group with a layer in it would go one deeper: it goes beside the group instead.
    let nested = Layer::group("nested", vec![Layer::raster("x", doc.pixel_format())]);
    let n = insert_new(&mut doc, Some(innermost), nested, Place::Auto);
    assert_eq!(doc.max_group_depth(), MAX_GROUP_DEPTH);
    assert!(!doc.layer(innermost).unwrap().children().unwrap().iter().any(|c| c.id == n));
    assert!(doc.layer(deep_id).is_some());
}

#[test]
fn a_missing_or_stale_anchor_means_the_top_of_the_stack() {
    let (s, _, _) = session();
    let mut d = doc(&s).clone();
    for anchor in [None, Some(LayerId(u64::MAX))] {
        for place in [Place::Auto, Place::Above, Place::Below] {
            let layer = Layer::raster("x", d.pixel_format());
            let l = insert_new(&mut d, anchor, layer, place);
            assert_eq!(d.layers.last().map(|x| x.id), Some(l), "{anchor:?} {place:?}");
        }
    }
    assert!(matches!(d.layers.last().unwrap().content, LayerContent::Raster(_)));
}

/// An artboard takes a new layer whose content is centred on it, and a new empty layer; content
/// placed elsewhere (Place and Paste centre on the canvas) stays at the top level instead of
/// being clipped away by the board.
#[test]
fn an_artboard_takes_only_content_that_is_on_it() {
    let (mut s, _, _) = session();
    let board = id(s.execute("layer.new.artboard", json!({"rect": [0, 0, 8, 8]})).unwrap());
    let mut d = doc(&s).clone();
    let raster = |d: &Document, r: photocraft_geom::Rect| {
        let mut l = Layer::raster("content", d.pixel_format());
        l.surface_mut().unwrap().fill_rect(r, &[1.0, 0.0, 0.0, 1.0]);
        l
    };
    let on = raster(&d, photocraft_geom::Rect::new(1, 1, 5, 5));
    let on = insert_new(&mut d, Some(board), on, Place::Auto);
    assert_eq!(d.artboard_of(on), Some(board));
    let off = raster(&d, photocraft_geom::Rect::new(10, 10, 16, 16));
    let off = insert_new(&mut d, Some(board), off, Place::Auto);
    assert_eq!(d.artboard_of(off), None);
    let root: Vec<LayerId> = d.layers.iter().map(|l| l.id).collect();
    assert_eq!(root.iter().position(|x| *x == off), root.iter().position(|x| *x == board).map(|i| i + 1));
}

/// An artboard is never nested or clipped: a copied board goes beside the anchor's top-level
/// layer, even after a first copy went into a group, and never joins a clipping mask.
#[test]
fn artboards_stay_at_the_top_level_and_unclipped() {
    let (mut s, a, b) = session();
    let board = id(s.execute("layer.new.artboard", json!({"rect": [0, 0, 8, 8]})).unwrap());
    s.execute("layer.setProps", json!({"layer": b.0, "clipped": true})).unwrap();
    let mut d = doc(&s).clone();
    let copy = d.layer(board).unwrap().duplicate();
    // On a clipping base: at the top level above its clipping mask (B keeps A as its base), not
    // clipped.
    let c = insert_new(&mut d, Some(a), copy.duplicate(), Place::Auto);
    let root: Vec<LayerId> = d.layers.iter().map(|l| l.id).collect();
    let at = |id: LayerId| root.iter().position(|x| *x == id).unwrap();
    assert_eq!((at(b), at(c)), (at(a) + 1, at(a) + 2));
    assert!(!d.layer(c).unwrap().clipped);
    // After a layer that went into an open group: beside the group, not inside it.
    let g = insert_new(&mut d, Some(a), Layer::group("open", vec![]), Place::Above);
    let first = Layer::raster("first", d.pixel_format());
    let first = insert_new(&mut d, Some(g), first, Place::Auto);
    assert!(d.layer(g).unwrap().children().unwrap().iter().any(|l| l.id == first));
    let second = insert_new(&mut d, Some(first), copy, Place::Above);
    assert!(d.layers.iter().any(|l| l.id == second), "the board is not nested in the group");
    assert_eq!(d.artboards().len(), 3);
}

/// A copied clipped layer pasted into an empty group has nothing below it to clip to.
#[test]
fn a_clipped_layer_with_nothing_below_is_released() {
    let (s, _, b) = session();
    let mut d = doc(&s).clone();
    let g = insert_new(&mut d, Some(b), Layer::group("empty", vec![]), Place::Auto);
    let mut l = Layer::raster("was clipped", d.pixel_format());
    l.clipped = true;
    let l = insert_new(&mut d, Some(g), l, Place::Auto);
    assert!(d.layer(g).unwrap().children().unwrap().iter().any(|c| c.id == l));
    assert!(!d.layer(l).unwrap().clipped);
}

/// A copied clipped layer pasted off the board, beside a layer on it, goes above the board
/// unclipped (#11441 review): clipped to the board, the board's composite would hide it.
#[test]
fn a_clipped_paste_off_the_board_lands_above_it_unclipped() {
    let (mut s, _, _) = session();
    let board = id(s.execute("layer.new.artboard", json!({"rect": [0, 0, 8, 8]})).unwrap());
    let mut d = doc(&s).clone();
    let mut on = Layer::raster("on", d.pixel_format());
    on.surface_mut().unwrap().fill_rect(photocraft_geom::Rect::new(1, 1, 5, 5), &[1.0, 0.0, 0.0, 1.0]);
    let on = insert_new(&mut d, Some(board), on, Place::Auto);
    let mut off = Layer::raster("was clipped", d.pixel_format());
    off.surface_mut().unwrap().fill_rect(photocraft_geom::Rect::new(10, 10, 16, 16), &[1.0, 0.0, 0.0, 1.0]);
    off.clipped = true;
    let off = insert_new(&mut d, Some(on), off, Place::AutoEditable);
    assert_eq!(d.artboard_of(off), None);
    let root: Vec<LayerId> = d.layers.iter().map(|l| l.id).collect();
    assert_eq!(root.iter().position(|x| *x == off), root.iter().position(|x| *x == board).map(|i| i + 1));
    assert!(!d.layer(off).unwrap().clipped, "not clipped to the board");
}

/// A clipped layer put directly above an artboard with [`Place::Above`] keeps its flag
/// (#11441 review): it is the layer after a pasted board, stacked as it was copied.
#[test]
fn a_clipped_layer_placed_above_an_artboard_stays_clipped() {
    let (mut s, _, _) = session();
    let board = id(s.execute("layer.new.artboard", json!({"rect": [0, 0, 8, 8]})).unwrap());
    let mut d = doc(&s).clone();
    let mut l = Layer::raster("clipped", d.pixel_format());
    l.clipped = true;
    let l = insert_new(&mut d, Some(board), l, Place::Above);
    let root: Vec<LayerId> = d.layers.iter().map(|x| x.id).collect();
    assert_eq!(root.iter().position(|x| *x == l), root.iter().position(|x| *x == board).map(|i| i + 1));
    assert!(d.layer(l).unwrap().clipped);
}

/// Boards `A` at (0,0)-(40,40) and `B` above it at (50,0)-(90,40) on a 100×60 document, as a
/// plain document with a red-filled layer on `A`; returns it with the ids of `A`, `B` and that layer.
fn two_boards() -> (Document, LayerId, LayerId, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 100, "height": 60})).unwrap();
    let a = id(s.execute("layer.new.artboard", json!({"rect": [0, 0, 40, 40]})).unwrap());
    let b = id(s.execute("layer.new.artboard", json!({"rect": [50, 0, 40, 40]})).unwrap());
    let mut d = doc(&s).clone();
    let layer = Layer::raster("on A", d.pixel_format());
    let on_a = insert_new(&mut d, Some(a), layer, Place::Auto);
    (d, a, b, on_a)
}

fn red_at(d: &Document, x0: i32, y0: i32) -> Layer {
    let mut l = Layer::raster("red", d.pixel_format());
    l.surface_mut().unwrap().fill_rect(photocraft_geom::Rect::new(x0, y0, x0 + 6, y0 + 6), &[1.0, 0.0, 0.0, 1.0]);
    l
}

/// A later layer of a run (Paste, copied layers, video frames) that is centred off every board
/// stays on the top level above the board, where it shows, even when the first one joined a
/// higher board: the first layer's board does not clip it away.
#[test]
fn a_later_layer_centred_off_every_board_does_not_follow_the_first_into_a_higher_board() {
    let (mut d, a, b, on_a) = two_boards();
    let first = red_at(&d, 67, 17);
    let first = insert_new(&mut d, Some(on_a), first, Place::AutoEditable);
    assert_eq!(d.artboard_of(first), Some(b), "the first layer is centred on B");
    let second = red_at(&d, 70, 47);
    let second = insert_new(&mut d, Some(first), second, Place::AboveNew);
    assert_eq!(d.artboard_of(second), None, "not inside B, which would clip it");
    let root: Vec<LayerId> = d.layers.iter().map(|l| l.id).collect();
    let at = |x: LayerId| root.iter().position(|y| *y == x).unwrap();
    assert!(at(second) > at(b) && at(b) > at(a), "above B");
    assert!(!d.layer(second).unwrap().clipped);
}

/// A later layer centred on the same board as the first stays with it.
#[test]
fn a_later_layer_centred_on_the_first_ones_board_joins_it() {
    let (mut d, _a, b, on_a) = two_boards();
    let first = red_at(&d, 67, 17);
    let first = insert_new(&mut d, Some(on_a), first, Place::AutoEditable);
    let second = red_at(&d, 60, 5);
    let second = insert_new(&mut d, Some(first), second, Place::AboveNew);
    assert_eq!(d.artboard_of(second), Some(b));
}

/// A higher board that refuses auto-nesting (Prevent Auto-Nesting) takes no content: the layer
/// goes directly above it, as a Move drop leaves it.
#[test]
fn content_does_not_join_a_higher_board_that_prevents_auto_nesting() {
    let (mut d, _a, b, on_a) = two_boards();
    d.layer_mut(b).unwrap().locks.artboard = true;
    let l = red_at(&d, 67, 17);
    let l = insert_new(&mut d, Some(on_a), l, Place::AutoEditable);
    assert_eq!(d.artboard_of(l), None);
    let root: Vec<LayerId> = d.layers.iter().map(|x| x.id).collect();
    assert_eq!(root.iter().position(|x| *x == l), root.iter().position(|x| *x == b).map(|i| i + 1));
}

/// A clipped later layer of a run stays directly above its base, clipped, even when its own
/// pixels are centred off the board the base is on: split from the base it would lose its mask.
#[test]
fn a_clipped_later_layer_stays_above_its_base_inside_the_board() {
    let (mut d, a, _b, on_a) = two_boards();
    let base = red_at(&d, 10, 10);
    let base = insert_new(&mut d, Some(on_a), base, Place::AutoEditable);
    assert_eq!(d.artboard_of(base), Some(a));
    let mut clip = red_at(&d, 70, 47);
    clip.clipped = true;
    let clip = insert_new(&mut d, Some(base), clip, Place::AboveNew);
    assert_eq!(d.artboard_of(clip), Some(a), "with its base");
    assert!(d.layer(clip).unwrap().clipped);
    let kids: Vec<LayerId> = d.layer(a).unwrap().children().unwrap().iter().map(|l| l.id).collect();
    let at = |x: LayerId| kids.iter().position(|y| *y == x).unwrap();
    assert_eq!(at(clip), at(base) + 1);
}
