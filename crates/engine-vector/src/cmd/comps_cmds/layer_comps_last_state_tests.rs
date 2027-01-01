//! Layer Comps: an edit after applying a comp moves the apply marker to Last Document State, which then stands
//! for the edited document (#30473).

use super::edited_since_marked;
use crate::Session;
use photocraft_doc::comps::capture_states;
use photocraft_doc::{CompLayerState, Layer, LayerId};
use photocraft_geom::Rect;
use serde_json::{Value, json};

/// A document with layers "Red" and "Blue", comp "A" of that layout and comp "B" with Red moved right. Returns
/// the session, Red and the layout before any comp, with "A" applied over it.
fn applied() -> (Session, LayerId, Vec<CompLayerState>) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 64, "height": 48})).unwrap();
    let red = s
        .edit("setup", |doc, _| {
            let fmt = doc.pixel_format();
            let mut red = Layer::raster("Red", fmt);
            red.surface_mut().unwrap().fill_rect(Rect::new(4, 4, 14, 14), &photocraft_raster::from_rgba(&fmt, [1.0, 0.0, 0.0, 1.0]));
            let mut blue = Layer::raster("Blue", fmt);
            blue.surface_mut().unwrap().fill_rect(Rect::new(30, 20, 40, 30), &photocraft_raster::from_rgba(&fmt, [0.0, 0.0, 1.0, 1.0]));
            let id = red.id;
            doc.layers.push(red);
            doc.layers.push(blue);
            Ok(id)
        })
        .unwrap();
    s.execute("layerComp.new", json!({"name": "A"})).unwrap();
    s.execute("layer.translate", json!({"layer": red.0, "dx": 20, "dy": 0})).unwrap();
    s.execute("layerComp.new", json!({"name": "B"})).unwrap();
    s.execute("layer.translate", json!({"layer": red.0, "dx": 0, "dy": 10})).unwrap();
    let before = layout(&s);
    s.execute("layerComp.apply", json!({"comp": "A"})).unwrap();
    (s, red, before)
}

fn layout(s: &Session) -> Vec<CompLayerState> {
    capture_states(&s.active().unwrap().doc)
}

fn edited(s: &Session) -> bool {
    edited_since_marked(s.active().unwrap())
}

fn last_state_marked(s: &mut Session) -> Value {
    s.execute("layerComp.list", json!({})).unwrap()["lastDocumentStateMarked"].clone()
}

fn opacity(s: &Session, layer: LayerId) -> f32 {
    s.active().unwrap().doc.layer(layer).unwrap().opacity
}

/// The three kinds of edit a comp records, each on Red.
fn edits(red: LayerId) -> [(&'static str, Value); 3] {
    [
        ("layer.setProps", json!({"layer": red.0, "visible": false})),
        ("layer.translate", json!({"layer": red.0, "dx": 3, "dy": 5})),
        ("layer.setProps", json!({"layer": red.0, "opacity": 0.5})),
    ]
}

#[test]
fn an_edit_after_applying_moves_the_marker_to_last_document_state() {
    for i in 0..3 {
        let (mut s, red, _) = applied();
        let (command, params) = edits(red).into_iter().nth(i).unwrap();
        assert!(!edited(&s));
        assert_eq!(last_state_marked(&mut s), json!(false));
        s.execute(command, params.clone()).unwrap();
        assert!(edited(&s), "{command} {params}");
        assert_eq!(last_state_marked(&mut s), json!(true), "{command} {params}");
        // The comp stays the one commands without a "comp" act on.
        assert!(s.active().unwrap().doc.last_applied_comp.is_some());
    }
}

#[test]
fn restore_after_an_edit_keeps_the_edit() {
    let (mut s, red, _) = applied();
    s.execute("layer.setProps", json!({"layer": red.0, "opacity": 0.5})).unwrap();
    let edited_layout = layout(&s);
    s.execute("layerComp.restoreLastDocumentState", json!({})).unwrap();
    assert_eq!(opacity(&s, red), 0.5);
    assert_eq!(layout(&s), edited_layout);
    assert_eq!(last_state_marked(&mut s), json!(true));
}

#[test]
fn the_edited_document_comes_back_after_applying_another_comp() {
    for i in 0..3 {
        let (mut s, red, _) = applied();
        let (command, params) = edits(red).into_iter().nth(i).unwrap();
        s.execute(command, params.clone()).unwrap();
        let edited_layout = layout(&s);
        s.execute("layerComp.apply", json!({"comp": "B"})).unwrap();
        assert_ne!(layout(&s), edited_layout);
        s.execute("layerComp.restoreLastDocumentState", json!({})).unwrap();
        assert_eq!(layout(&s), edited_layout, "{command} {params}");
    }
}

#[test]
fn an_edit_the_comp_does_not_record_still_becomes_the_last_document_state() {
    let (mut s, red, _) = applied();
    s.execute("layerComp.new", json!({"name": "Visibility only", "position": false, "appearance": false})).unwrap();
    s.execute("layerComp.apply", json!({"comp": "Visibility only"})).unwrap();
    s.execute("layer.translate", json!({"layer": red.0, "dx": 0, "dy": 7})).unwrap();
    let edited_layout = layout(&s);
    s.execute("layerComp.apply", json!({"comp": "B"})).unwrap();
    s.execute("layerComp.restoreLastDocumentState", json!({})).unwrap();
    assert_eq!(layout(&s), edited_layout);
}

#[test]
fn applying_the_marked_comp_again_after_an_edit_applies_it() {
    let (mut s, red, _) = applied();
    let applied_layout = layout(&s);
    s.execute("layer.translate", json!({"layer": red.0, "dx": 3, "dy": 5})).unwrap();
    let edited_layout = layout(&s);
    s.execute("layerComp.apply", json!({"comp": "A"})).unwrap();
    assert_eq!(layout(&s), applied_layout);
    assert!(!edited(&s));
    assert_eq!(last_state_marked(&mut s), json!(false));
    s.execute("layerComp.restoreLastDocumentState", json!({})).unwrap();
    assert_eq!(layout(&s), edited_layout);
}

#[test]
fn selecting_layers_does_not_move_the_marker() {
    let (mut s, red, _) = applied();
    s.execute("layer.select", json!({"layer": red.0})).unwrap();
    assert!(!edited(&s));
    assert_eq!(last_state_marked(&mut s), json!(false));
}

#[test]
fn cycling_comps_without_an_edit_keeps_the_first_saved_state() {
    let (mut s, _, before) = applied();
    for comp in ["B", "A", "B"] {
        s.execute("layerComp.apply", json!({"comp": comp})).unwrap();
        assert!(!edited(&s));
    }
    s.execute("layerComp.restoreLastDocumentState", json!({})).unwrap();
    assert_eq!(layout(&s), before);
}

#[test]
fn undoing_the_edit_puts_the_marker_back() {
    let (mut s, red, before) = applied();
    s.execute("layer.setProps", json!({"layer": red.0, "opacity": 0.5})).unwrap();
    assert!(edited(&s));
    assert!(s.undo());
    assert!(!edited(&s));
    assert_eq!(last_state_marked(&mut s), json!(false));
    // Back at the applied comp, the backup is still the layout from before the comps.
    s.execute("layerComp.restoreLastDocumentState", json!({})).unwrap();
    assert_eq!(layout(&s), before);
}

#[test]
fn a_visibility_change_that_leaves_no_history_step_moves_the_marker() {
    let (mut s, red, _) = applied();
    s.execute("history.options", json!({"makeLayerVisibilityChangesUndoable": false})).unwrap();
    s.execute("layer.setProps", json!({"layer": red.0, "visible": false})).unwrap();
    assert!(edited(&s));
    let edited_layout = layout(&s);
    s.execute("layerComp.apply", json!({"comp": "B"})).unwrap();
    s.execute("layerComp.restoreLastDocumentState", json!({})).unwrap();
    assert_eq!(layout(&s), edited_layout);
}

#[test]
fn without_a_marked_comp_nothing_counts_as_edited() {
    let (mut s, red, _) = applied();
    s.execute("layerComp.restoreLastDocumentState", json!({})).unwrap();
    s.execute("layer.setProps", json!({"layer": red.0, "opacity": 0.5})).unwrap();
    assert!(!edited(&s));
    assert_eq!(last_state_marked(&mut s), json!(true));
}
