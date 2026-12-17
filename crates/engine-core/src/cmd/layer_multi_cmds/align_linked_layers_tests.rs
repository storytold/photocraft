//! #18445: layers linked to a selected layer align on their own and widen the reference
//! rectangle, as the reference application does, instead of only following their partner's move.
//! Not measured with a pixel selection or with links into groups, so those keep the old behaviour.

use photocraft_doc::LayerId;
use photocraft_geom::Rect;
use serde_json::json;

use crate::Session;

fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 400, "height": 300})).unwrap();
    s
}

/// A new pixel layer with an opaque rectangle.
fn rect_layer(s: &mut Session, r: Rect) -> LayerId {
    let id = LayerId(s.execute("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap());
    s.edit("paint", |doc, _| {
        doc.layer_mut(id).unwrap().surface_mut().unwrap().fill_rect(r, &[1.0, 0.0, 0.0, 1.0]);
        Ok(())
    })
    .unwrap();
    id
}

fn select(s: &mut Session, ids: &[LayerId]) {
    s.execute("layer.select", json!({"layer": ids[0].0})).unwrap();
    for id in &ids[1..] {
        s.execute("layer.select", json!({"layer": id.0, "mode": "toggle"})).unwrap();
    }
}

/// Link two layers.
fn link(s: &mut Session, a: LayerId, b: LayerId) {
    select(s, &[a, b]);
    s.execute("layer.linkLayers", json!({})).unwrap();
}

fn bounds(s: &Session, id: LayerId) -> Rect {
    super::super::layer_bounds(s.active().unwrap().doc.layer(id).unwrap()).unwrap()
}

/// The issue's document: A (20,30,60,70) linked to C (250,150,280,230), B (150,100,211,131).
fn linked_doc(s: &mut Session) -> (LayerId, LayerId, LayerId) {
    let a = rect_layer(s, Rect::new(20, 30, 60, 70));
    let b = rect_layer(s, Rect::new(150, 100, 211, 131));
    let c = rect_layer(s, Rect::new(250, 150, 280, 230));
    link(s, a, c);
    (a, b, c)
}

#[test]
fn top_edges_linked_layer_aligns_on_its_own() {
    let mut s = session();
    let (a, b, c) = linked_doc(&mut s);
    select(&mut s, &[a, b]);
    s.execute("layer.align.topEdges", json!({})).unwrap();
    // C's top equals A's top (30), and C's height is unchanged.
    assert_eq!(bounds(&s, c), Rect::new(250, 30, 280, 110), "C aligns its own top edge");
}

#[test]
fn bottom_edges_linked_layer_widens_the_reference() {
    let mut s = session();
    let (a, b, c) = linked_doc(&mut s);
    select(&mut s, &[a, b]);
    s.execute("layer.align.bottomEdges", json!({})).unwrap();
    // The reference bottom is C's 230 (wider than A's 70 or B's 131).
    assert_eq!(bounds(&s, a), Rect::new(20, 190, 60, 230), "A's bottom equals the reference (C's) bottom");
    assert_eq!(bounds(&s, b), Rect::new(150, 199, 211, 230), "B's bottom equals the reference (C's) bottom");
    assert_eq!(bounds(&s, c), Rect::new(250, 150, 280, 230), "C is unchanged (its bottom is the reference)");
}

#[test]
fn one_layer_linked_partner_aligns_to_its_own_bounds() {
    let mut s = session();
    let (a, _, c) = linked_doc(&mut s);
    select(&mut s, &[a]);
    s.execute("layer.align.bottomEdges", json!({})).unwrap();
    // A stays; C's bottom equals A's bottom (70).
    assert_eq!(bounds(&s, a), Rect::new(20, 30, 60, 70), "A is unchanged (its bottom is the reference)");
    assert_eq!(bounds(&s, c), Rect::new(250, -10, 280, 70), "C's bottom equals A's bottom");
}

#[test]
fn a_position_locked_linked_layer_refuses_the_run() {
    let mut s = session();
    let (a, _, c) = linked_doc(&mut s);
    // Lock C's position.
    s.edit("lock", |doc, _| {
        doc.layer_mut(c).unwrap().locks.position = true;
        Ok(())
    })
    .unwrap();
    select(&mut s, &[a]);
    let before = (bounds(&s, a), bounds(&s, c));
    let states = s.active().unwrap().history.past_len();
    assert!(s.execute("layer.align.bottomEdges", json!({})).is_err(), "a position-locked linked layer refuses the run");
    assert_eq!((bounds(&s, a), bounds(&s, c)), before, "nothing moves");
    assert_eq!(s.active().unwrap().history.past_len(), states, "no history state");
}

#[test]
fn one_layer_plus_linked_partner_counts_as_two_for_enabled() {
    let mut s = session();
    let (a, _, _) = linked_doc(&mut s);
    select(&mut s, &[a]);
    // One layer plus a linked partner counts as two layers for the enabled state.
    assert!(s.is_enabled("layer.align.bottomEdges"), "one layer plus a linked partner is enabled");
}

#[test]
fn a_position_locked_linked_layer_refuses_also_when_it_would_stay() {
    let mut s = session();
    let a = rect_layer(&mut s, Rect::new(20, 30, 60, 70));
    // C's top is A's top already: Top Edges would leave it where it is.
    let c = rect_layer(&mut s, Rect::new(250, 30, 280, 110));
    link(&mut s, a, c);
    s.edit("lock", |doc, _| {
        doc.layer_mut(c).unwrap().locks.position = true;
        Ok(())
    })
    .unwrap();
    select(&mut s, &[a]);
    assert!(!s.is_enabled("layer.align.topEdges"), "a position-locked linked layer greys the entry as a selected one does");
    let states = s.active().unwrap().history.past_len();
    assert!(s.execute("layer.align.topEdges", json!({})).is_err(), "the run is refused before anything moves");
    assert_eq!(s.active().unwrap().history.past_len(), states, "no history state");
}

#[test]
fn a_linked_layer_centre_rounds_a_half_pixel_down() {
    let mut s = session();
    let a = rect_layer(&mut s, Rect::new(20, 30, 60, 70));
    // 81 px tall: centred on A's centre 50 it would sit at 9.5..90.5.
    let c = rect_layer(&mut s, Rect::new(250, 150, 280, 231));
    link(&mut s, a, c);
    select(&mut s, &[a]);
    s.execute("layer.align.verticalCenters", json!({})).unwrap();
    assert_eq!(bounds(&s, a), Rect::new(20, 30, 60, 70), "A is the reference");
    // A half pixel rounds towards +y, as for selected layers (#18282).
    assert_eq!(bounds(&s, c), Rect::new(250, 10, 280, 91));
}

#[test]
fn without_links_the_results_are_unchanged() {
    let mut s = session();
    let a = rect_layer(&mut s, Rect::new(20, 30, 60, 70));
    let b = rect_layer(&mut s, Rect::new(150, 100, 211, 131));
    // One layer, no selection, no link: refused and greyed (#18442).
    select(&mut s, &[a]);
    assert!(!s.is_enabled("layer.align.bottomEdges"), "one unlinked layer stays greyed");
    assert!(s.execute("layer.align.bottomEdges", json!({})).is_err(), "one unlinked layer is refused");
    // Two layers: the reference is their union.
    select(&mut s, &[a, b]);
    s.execute("layer.align.bottomEdges", json!({})).unwrap();
    assert_eq!(bounds(&s, a), Rect::new(20, 91, 60, 131));
    assert_eq!(bounds(&s, b), Rect::new(150, 100, 211, 131));
}

#[test]
fn with_a_pixel_selection_a_linked_layer_follows_its_partner() {
    // Not measured: keeps today's behaviour.
    let mut s = session();
    let (a, b, c) = linked_doc(&mut s);
    select(&mut s, &[a, b]);
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 400, "height": 250})).unwrap();
    s.execute("layer.align.bottomEdges", json!({})).unwrap();
    assert_eq!(bounds(&s, a), Rect::new(20, 210, 60, 250));
    assert_eq!(bounds(&s, c), Rect::new(250, 330, 280, 410), "C travels A's 180 px");
}

#[test]
fn a_link_into_a_group_follows_its_partner() {
    // Not measured: keeps today's behaviour.
    let mut s = session();
    let (a, b, c) = linked_doc(&mut s);
    select(&mut s, &[c]);
    s.execute("layer.groupLayers", json!({})).unwrap();
    select(&mut s, &[a, b]);
    s.execute("layer.align.bottomEdges", json!({})).unwrap();
    assert_eq!(bounds(&s, a), Rect::new(20, 91, 60, 131));
    assert_eq!(bounds(&s, c), Rect::new(250, 211, 280, 291), "C travels A's 61 px");
}
