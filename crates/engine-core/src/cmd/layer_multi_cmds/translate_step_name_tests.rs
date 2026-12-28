//! #31368: `layer.translate` with `"stepName":"Free Transform"` (Properties' X and Y for a smart object) names the
//! step and changes nothing else: the canvas, linked layers, locks and the hidden-layer refusal stay as for a "Move".

use super::move_board_test_util::{add_named_rect, board, doc, into, lock, select};
use super::*;

/// A smart object "Object" made from a grey layer covering `r`, made active.
fn smart(s: &mut Session, r: Rect) -> LayerId {
    let id = add_named_rect(s, r, "Object");
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    s.active().unwrap().active_layer.unwrap_or(id)
}

/// What a move can change: the canvas, every layer's place, parent and visibility, and the selection.
fn state(s: &Session) -> String {
    let d = doc(s);
    let layers: Vec<String> =
        d.walk().into_iter().map(|(path, _, l)| format!("{} {:?} {:?} {}", l.name, path, photocraft_compose::layer_bounds(l, d.bounds()), l.visible)).collect();
    format!("{:?} {:?} {:?}", d.size, layers, d.selection.as_ref().map(|m| m.content_bounds()))
}

/// Runs `setup` twice and moves its layer by `dx`,`dy` once as a "Move" and once named "Free Transform": both
/// give the same result and the same document, only the step's name differs.
fn same_as_a_move(setup: impl Fn() -> (Session, LayerId), dx: i32, dy: i32) -> (Session, Result<Value>) {
    // Layer ids differ between the two sessions, so the move names the layer.
    let (mut moved, _) = setup();
    let (mut named, _) = setup();
    let plain = moved.execute("layer.translate", json!({"layer": "Object", "dx": dx, "dy": dy}));
    let steps = named.active().unwrap().history.past_len();
    let free = named.execute("layer.translate", json!({"layer": "Object", "dx": dx, "dy": dy, "stepName": "Free Transform"}));
    assert_eq!(plain.as_ref().map_err(ToString::to_string), free.as_ref().map_err(ToString::to_string), "the same outcome");
    assert_eq!(state(&moved), state(&named), "the same document");
    if free.is_ok() {
        let h = &named.active().unwrap().history;
        assert_eq!((h.past_len(), h.undo_label()), (steps + 1, Some("Free Transform")), "one step named Free Transform");
    }
    (named, free)
}

#[test]
fn the_step_is_named_free_transform_only_when_asked() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 400, "height": 300})).unwrap();
    let id = smart(&mut s, Rect::new(100, 100, 200, 200));
    s.execute("layer.translate", json!({"layer": id.0, "dx": 10, "dy": 0})).unwrap();
    assert_eq!(s.active().unwrap().history.undo_label(), Some("Move"), "the default name");
    let steps = s.active().unwrap().history.past_len();
    assert!(s.execute("layer.translate", json!({"layer": id.0, "dx": 10, "dy": 0, "stepName": "Rotate"})).is_err());
    assert_eq!(s.active().unwrap().history.past_len(), steps, "another name is refused");
}

#[test]
fn a_loose_smart_object_moved_past_an_artboard_documents_canvas_grows_it_as_a_move_does() {
    let setup = || {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 400, "height": 300})).unwrap();
        board(&mut s, [0, 0, 200, 300], "Board1");
        // A loose smart object, beside the board: moved past the canvas, it grows the canvas (#23473).
        let id = smart(&mut s, Rect::new(250, 100, 350, 200));
        select(&mut s, id);
        (s, id)
    };
    let before = doc(&setup().0).size;
    let (s, moved) = same_as_a_move(setup, 300, 0);
    moved.expect("the move is taken");
    assert_ne!(doc(&s).size, before, "the canvas grew to hold the moved layer");
}

#[test]
fn a_linked_layer_moves_whole_with_a_selection_active() {
    let setup = || {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 400, "height": 300})).unwrap();
        let linked = add_named_rect(&mut s, Rect::new(20, 20, 80, 80), "Linked");
        let id = smart(&mut s, Rect::new(100, 100, 200, 200));
        s.execute("layer.select", json!({"layer": linked.0, "mode": "add"})).unwrap();
        s.execute("layer.linkLayers", json!({})).unwrap();
        select(&mut s, id);
        s.execute("select.rect", json!({"x": 0, "y": 0, "width": 50, "height": 50})).unwrap();
        (s, id)
    };
    let (s, moved) = same_as_a_move(setup, 40, 10);
    moved.expect("the move is taken");
    let d = doc(&s);
    let linked = d.walk().into_iter().find(|(_, _, l)| l.name == "Linked").unwrap().2;
    assert_eq!(photocraft_compose::layer_bounds(linked, d.bounds()), Rect::new(60, 30, 120, 90), "the linked layer moved whole");
}

#[test]
fn a_smart_object_on_a_position_locked_board_moves_as_a_move_does() {
    let setup = || {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 1000, "height": 700})).unwrap();
        let b = board(&mut s, [50, 50, 400, 400], "Board1");
        let id = smart(&mut s, Rect::new(100, 100, 200, 200));
        into(&mut s, id, b);
        lock(&mut s, b, "position");
        select(&mut s, id);
        (s, id)
    };
    same_as_a_move(setup, 30, 30).1.expect("a layer on a position-locked board still moves");
}

#[test]
fn a_hidden_smart_object_is_refused_as_a_move_is() {
    let setup = || {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 400, "height": 300})).unwrap();
        let id = smart(&mut s, Rect::new(100, 100, 200, 200));
        s.execute("layer.hideLayers", json!({"layer": id.0})).unwrap();
        (s, id)
    };
    assert!(same_as_a_move(setup, 30, 0).1.is_err(), "the hidden layer is refused");
}

#[test]
fn another_step_name_leaves_a_floating_selection_floating() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 400, "height": 300})).unwrap();
    let id = smart(&mut s, Rect::new(100, 100, 200, 200));
    add_named_rect(&mut s, Rect::new(0, 0, 400, 300), "Pixels");
    s.execute("select.rect", json!({"x": 10, "y": 10, "width": 40, "height": 40})).unwrap();
    s.execute("select.float", json!({"dx": 5, "dy": 0})).unwrap();
    assert!(s.active().unwrap().floating.is_some(), "setup floats");
    let steps = s.active().unwrap().history.past_len();
    let refused = s.execute("layer.translate", json!({"layer": id.0, "dx": 10, "dy": 0, "stepName": "Rotate"}));
    assert!(refused.is_err(), "another name is refused");
    assert!(s.active().unwrap().floating.is_some(), "the selection still floats");
    assert_eq!(s.active().unwrap().history.past_len(), steps, "and no step was added");
}
