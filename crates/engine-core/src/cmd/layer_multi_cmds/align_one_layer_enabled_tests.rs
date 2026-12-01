//! #18442: Layer › Align is greyed when exactly one layer, one group or the Background alone is
//! selected and there is no pixel selection, instead of quietly aligning it to the canvas. Two
//! or more selected layers, a pixel selection, or a layer sitting in an artboard (#7945)
//! enable it. `layer.align.* {}` (to auto) with one layer outside an artboard and no selection
//! is refused with a message that says two layers or a selection are needed; an explicit
//! `to: "canvas"` still aligns one layer to the canvas.

use photocraft_doc::LayerId;
use photocraft_geom::Rect;
use serde_json::json;

use super::*;

/// The six Layer › Align entries.
const ENTRIES: [&str; 6] = ["topEdges", "verticalCenters", "bottomEdges", "leftEdges", "horizontalCenters", "rightEdges"];

/// The measurement document: 400 x 300, with A at (20, 30, 60, 70) and B at (150, 100, 211, 131).
const A: Rect = Rect::new(20, 30, 60, 70);
const B: Rect = Rect::new(150, 100, 211, 131);

fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 400, "height": 300})).unwrap();
    s
}

/// All six entries agree on the enabled state.
fn all(s: &Session, enabled: bool) -> bool {
    ENTRIES.iter().all(|kind| (crate::commands::find(&format!("layer.align.{kind}")).unwrap().enabled)(s).is_ok() == enabled)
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
    set_selection(s, ids.to_vec(), ids.last().copied(), ids.last().copied()).unwrap();
}

fn group(s: &mut Session, ids: &[LayerId]) -> LayerId {
    select(s, ids);
    LayerId(s.execute("layer.new.groupFromLayers", json!({})).unwrap()["layer"].as_u64().unwrap())
}

fn bounds(s: &Session, id: LayerId) -> Rect {
    s.active().unwrap().doc.layer(id).unwrap().surface().unwrap().content_bounds()
}

fn states(s: &Session) -> usize {
    s.active().unwrap().history.past_len()
}

#[test]
fn one_layer_alone_is_greyed_without_a_selection() {
    let mut s = session();
    let a = rect_layer(&mut s, A);
    select(&mut s, &[a]);
    assert!(all(&s, false), "one layer alone");
}

#[test]
fn the_background_alone_is_greyed() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 400, "height": 300, "background": "white"})).unwrap();
    let bg = s.active().unwrap().doc.layers[0].id;
    select(&mut s, &[bg]);
    assert!(all(&s, false), "the Background alone");
}

#[test]
fn one_group_alone_is_greyed() {
    let mut s = session();
    let (a, b) = (rect_layer(&mut s, A), rect_layer(&mut s, B));
    let g = group(&mut s, &[a, b]);
    select(&mut s, &[g]);
    assert!(all(&s, false), "one group alone");
}

#[test]
fn no_layer_selected_is_greyed() {
    let mut s = session();
    set_selection(&mut s, vec![], None, None).unwrap();
    assert!(all(&s, false), "no layer selected");
}

#[test]
fn no_document_is_greyed() {
    let s = crate::session();
    assert!(all(&s, false), "no document");
}

#[test]
fn two_or_more_layers_stay_enabled() {
    // A + B.
    let mut s = session();
    let (a, b) = (rect_layer(&mut s, A), rect_layer(&mut s, B));
    select(&mut s, &[a, b]);
    assert!(all(&s, true), "A + B");

    // A + Background.
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 400, "height": 300, "background": "white"})).unwrap();
    let bg = s.active().unwrap().doc.layers[0].id;
    let a = rect_layer(&mut s, A);
    select(&mut s, &[bg, a]);
    assert!(all(&s, true), "A + Background");

    // Group + A.
    let mut s = session();
    let (a, b) = (rect_layer(&mut s, A), rect_layer(&mut s, B));
    let g = group(&mut s, &[a, b]);
    let c = rect_layer(&mut s, Rect::new(300, 20, 340, 60));
    select(&mut s, &[g, c]);
    assert!(all(&s, true), "group + A");

    // Hidden layer + A.
    let mut s = session();
    let (a, b) = (rect_layer(&mut s, A), rect_layer(&mut s, B));
    s.execute("layer.hideLayers", json!({"layer": b.0})).unwrap();
    select(&mut s, &[a, b]);
    assert!(all(&s, true), "hidden layer + A");

    // Empty layer + A.
    let mut s = session();
    let a = rect_layer(&mut s, A);
    let empty = LayerId(s.execute("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap());
    select(&mut s, &[a, empty]);
    assert!(all(&s, true), "empty layer + A");
}

#[test]
fn a_pixel_selection_enables_one_layer_and_one_group() {
    // One layer.
    let mut s = session();
    let a = rect_layer(&mut s, A);
    select(&mut s, &[a]);
    s.execute("select.rect", json!({"x": 200, "y": 100, "width": 50, "height": 50})).unwrap();
    assert!(all(&s, true), "one layer + a selection");

    // One group.
    let mut s = session();
    let (a, b) = (rect_layer(&mut s, A), rect_layer(&mut s, B));
    let g = group(&mut s, &[a, b]);
    select(&mut s, &[g]);
    s.execute("select.rect", json!({"x": 200, "y": 100, "width": 50, "height": 50})).unwrap();
    assert!(all(&s, true), "one group + a selection");
}

/// #7945, not measured for this change: a layer sitting in an artboard stays enabled and aligns
/// to its artboard.
#[test]
fn a_layer_in_an_artboard_stays_enabled_and_aligns_to_the_artboard() {
    let mut s = session();
    let board = LayerId(s.execute("layer.new.artboard", json!({"name": "Board", "rect": [50, 50, 250, 250]})).unwrap()["layer"].as_u64().unwrap());
    let a = rect_layer(&mut s, Rect::new(80, 80, 120, 120));
    s.execute("layer.moveTo", json!({"layer": a.0, "target": board.0, "position": "into"})).unwrap();
    select(&mut s, &[a]);
    assert!(all(&s, true), "one layer in an artboard");
    s.execute("layer.align.leftEdges", json!({})).unwrap();
    assert_eq!(bounds(&s, a), Rect::new(50, 80, 90, 120), "Left Edges to the artboard");
}

#[test]
fn auto_with_one_layer_outside_an_artboard_is_refused() {
    for kind in ENTRIES {
        let mut s = session();
        let a = rect_layer(&mut s, A);
        select(&mut s, &[a]);
        let before = states(&s);
        let err = s.execute(&format!("layer.align.{kind}"), json!({})).unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("two") && msg.contains("selection"), "{kind}: {msg}");
        assert_eq!(bounds(&s, a), A, "{kind}: the layer moved");
        assert_eq!(states(&s), before, "{kind}: a history state was added");
    }
}

/// #10337 / PR #10358: an explicit `to: "canvas"` still aligns one layer to the canvas.
#[test]
fn an_explicit_canvas_still_aligns_one_layer() {
    // Left Edges: A (20, 30, 60, 70) belongs at x0 0.
    let mut s = session();
    let a = rect_layer(&mut s, A);
    select(&mut s, &[a]);
    s.execute("layer.align.leftEdges", json!({"to": "canvas"})).unwrap();
    assert_eq!(bounds(&s, a), Rect::new(0, 30, 40, 70), "Left Edges to the canvas");
    // Horizontal Centers: the canvas is 400 wide, so A, 40 wide, belongs at 180.
    let mut s = session();
    let a = rect_layer(&mut s, A);
    select(&mut s, &[a]);
    s.execute("layer.align.horizontalCenters", json!({"to": "canvas"})).unwrap();
    assert_eq!(bounds(&s, a), Rect::new(180, 30, 220, 70), "Horizontal Centers to the canvas");
}

/// With a pixel selection, one layer or group aligns to the selection (the row reads "Align
/// Layers to Selection").
#[test]
fn one_layer_aligns_to_a_selection() {
    // One layer: Left Edges to the selection's x0 200.
    let mut s = session();
    let a = rect_layer(&mut s, A);
    select(&mut s, &[a]);
    s.execute("select.rect", json!({"x": 200, "y": 100, "width": 50, "height": 50})).unwrap();
    s.execute("layer.align.leftEdges", json!({})).unwrap();
    assert_eq!(bounds(&s, a), Rect::new(200, 30, 240, 70), "Left Edges to the selection");
    // One group: the group's x0 is 20, so it moves by 180.
    let mut s = session();
    let (a, b) = (rect_layer(&mut s, A), rect_layer(&mut s, B));
    let g = group(&mut s, &[a, b]);
    select(&mut s, &[g]);
    s.execute("select.rect", json!({"x": 200, "y": 100, "width": 50, "height": 50})).unwrap();
    s.execute("layer.align.leftEdges", json!({})).unwrap();
    assert_eq!(bounds(&s, a), Rect::new(200, 30, 240, 70), "the group's layer A");
    assert_eq!(bounds(&s, b), Rect::new(330, 100, 391, 131), "the group's layer B");
}

/// Two or more selected layers still align to each other.
#[test]
fn two_layers_still_align_to_each_other() {
    let mut s = session();
    let (a, b) = (rect_layer(&mut s, A), rect_layer(&mut s, B));
    select(&mut s, &[a, b]);
    s.execute("layer.align.leftEdges", json!({})).unwrap();
    // The union's x0 is 20: A stays, B (x0 150) moves to 20.
    assert_eq!([bounds(&s, a), bounds(&s, b)], [A, Rect::new(20, 100, 81, 131)], "A + B");
}
