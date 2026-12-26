//! #29730: Edit > Transform > Again repeats the newest Rotate or Flip of a layer, with the same
//! matrix about the same point.

use photocraft_color::{ColorMode, SampleType};
use photocraft_doc::{Document, LayerId};
use photocraft_geom::{Rect, Size};
use serde_json::json;

use crate::Session;
use crate::actions_cmds::ActionsExt;

const AGAIN: &str = "edit.transform.again";
const A: Rect = Rect { x0: 200, y0: 150, x1: 600, y1: 450 };
const B: Rect = Rect { x0: 700, y0: 500, x1: 800, y1: 600 };
/// The quadrants of A, from the top left one clockwise.
const COLORS: [[f32; 3]; 4] = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [1.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

/// The layers A, in four colours, and B above it. A is active.
fn session() -> (Session, LayerId, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 1000, "height": 700, "background": "white"})).unwrap();
    let mut layer = |rects: &[(Rect, [f32; 3])]| {
        s.execute("layer.new.layer", json!({})).unwrap();
        s.edit("paint", |doc, active| {
            let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
            for (rect, [r, g, b]) in rects {
                surface.fill_rect(*rect, &[*r, *g, *b, 1.0]);
            }
            Ok(())
        })
        .unwrap();
        s.active().unwrap().active_layer.unwrap()
    };
    let (cx, cy) = (400, 300);
    let quadrants = [Rect::new(A.x0, A.y0, cx, cy), Rect::new(cx, A.y0, A.x1, cy), Rect::new(cx, cy, A.x1, A.y1), Rect::new(A.x0, cy, cx, A.y1)];
    let a = layer(&std::array::from_fn::<_, 4, _>(|i| (quadrants[i], COLORS[i])));
    let b = layer(&[(B, [0.0, 0.0, 0.0])]);
    s.execute("layer.select", json!({"layer": a.0})).unwrap();
    (s, a, b)
}

fn bounds(s: &Session, id: LayerId) -> Rect {
    s.active().unwrap().doc.layer(id).unwrap().surface().unwrap().covered_bounds()
}

fn color(s: &Session, id: LayerId, x: i32, y: i32) -> [f32; 3] {
    let p = s.active().unwrap().doc.layer(id).unwrap().surface().unwrap().rgba(x, y);
    [p[0], p[1], p[2]]
}

#[test]
fn again_repeats_each_rotate_and_flip_about_the_same_point() {
    for (command, twice_is_the_start) in [("rotate180", true), ("flipHorizontal", true), ("flipVertical", true), ("rotate90Cw", false), ("rotate90Ccw", false)]
    {
        let (mut s, a, _) = session();
        assert!(!s.is_enabled(AGAIN), "nothing to repeat yet");
        s.execute(&format!("edit.transform.{command}"), json!({})).unwrap();
        assert_ne!(color(&s, a, 390, 290), COLORS[0], "{command} moved the colours");
        assert!(s.is_enabled(AGAIN), "{command}");
        let steps = s.active().unwrap().history.past_len();
        s.execute(AGAIN, json!({})).unwrap();
        let history = &s.active().unwrap().history;
        assert_eq!((history.past_len(), history.undo_label()), (steps + 1, Some("Transform Again")), "{command}");
        // Two quarter turns are a half turn.
        assert_eq!(bounds(&s, a), A, "{command}");
        let first = if twice_is_the_start { 0 } else { 2 };
        let corners = [(210, 160), (590, 160), (590, 440), (210, 440)];
        for (i, (x, y)) in corners.into_iter().enumerate() {
            assert_eq!(color(&s, a, x, y), COLORS[(first + i) % 4], "{command} at {x},{y}");
        }
    }
}

#[test]
fn again_on_another_layer_keeps_the_point_of_the_first() {
    let (mut s, a, b) = session();
    s.execute("edit.transform.rotate90Cw", json!({})).unwrap();
    assert_eq!(bounds(&s, a), Rect::new(250, 100, 550, 500));
    s.execute("layer.select", json!({"layer": b.0})).unwrap();
    s.execute(AGAIN, json!({})).unwrap();
    assert_eq!(bounds(&s, b), Rect::new(100, 600, 200, 700), "turned about the middle of A");
}

#[test]
fn the_newest_transform_wins() {
    let shift = json!({"matrix": [1, 0, 0, 1, 10, 0]});
    let (mut s, a, _) = session();
    s.execute("edit.transform", shift.clone()).unwrap();
    s.execute("edit.transform.rotate90Cw", json!({})).unwrap();
    let turned = bounds(&s, a);
    s.execute(AGAIN, json!({})).unwrap();
    assert_eq!((bounds(&s, a).width(), bounds(&s, a).height()), (turned.height(), turned.width()), "Again turns");

    let (mut s, a, _) = session();
    s.execute("edit.transform.rotate90Cw", json!({})).unwrap();
    s.execute("edit.transform", shift).unwrap();
    let moved = bounds(&s, a);
    s.execute(AGAIN, json!({})).unwrap();
    assert_eq!(bounds(&s, a), moved.translate(10, 0), "Again moves");
}

/// A batch takes its steps back out of the journal and keeps their edits.
#[test]
fn a_turn_taken_out_of_the_journal_gives_way_to_the_one_before() {
    let (mut s, _, b) = session();
    s.execute("edit.transform.rotate90Cw", json!({})).unwrap();
    s.execute("layer.select", json!({"layer": b.0})).unwrap();
    let journal = s.journal.len();
    s.execute("edit.transform.flipHorizontal", json!({})).unwrap();
    s.journal.truncate(journal);
    s.execute(AGAIN, json!({})).unwrap();
    assert_eq!(bounds(&s, b), Rect::new(100, 600, 200, 700), "turned about the middle of A");
}

/// Undo Typing takes an entry of its own out from before a later turn.
#[test]
fn a_turn_is_found_after_an_entry_before_it_left_the_journal() {
    let (mut s, a, _) = session();
    s.execute("edit.transform.rotate90Cw", json!({})).unwrap();
    s.journal.remove(0);
    s.execute(AGAIN, json!({})).unwrap();
    assert_eq!(bounds(&s, a), A, "two quarter turns");
}

/// Again after a turned mask was not measured: it repeats what it did before.
#[test]
fn a_turned_mask_is_not_repeated() {
    let (mut s, a, _) = session();
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    s.edit("unlink", |doc, _| {
        let mask = doc.layer_mut(a).unwrap().mask.as_mut().unwrap();
        mask.linked = false;
        mask.surface.fill_rect(Rect::new(300, 200, 400, 250), &[0.0]);
        Ok(())
    })
    .unwrap();
    // Nor does it pass for a turn of the layer whose place in the journal it takes.
    let journal = s.journal.len();
    s.execute("edit.transform.rotate90Cw", json!({"target": "pixels"})).unwrap();
    assert!(s.is_enabled(AGAIN));
    s.journal.truncate(journal);
    s.execute("edit.transform.rotate90Cw", json!({"target": "mask"})).unwrap();
    assert!(!s.is_enabled(AGAIN));

    // A vector mask turns by a command of its own.
    let (mut s, a, _) = session();
    let triangle = photocraft_doc::Path::new(vec![photocraft_doc::Subpath::polygon(&[(300.0, 200.0), (400.0, 200.0), (400.0, 250.0)])]);
    s.edit("vector mask", |doc, _| {
        doc.layer_mut(a).unwrap().vector_mask = Some(photocraft_doc::VectorMask::new(triangle));
        Ok(())
    })
    .unwrap();
    let journal = s.journal.len();
    s.execute("edit.transform.rotate90Cw", json!({"target": "pixels"})).unwrap();
    s.journal.truncate(journal);
    s.execute("edit.transform.rotate90Cw", json!({"target": "vectorMask"})).unwrap();
    assert!(!s.is_enabled(AGAIN), "vector mask");
}

/// Nor was Again in a document of another size, where the point would be another one.
#[test]
fn a_document_of_another_size_does_not_repeat_the_turn() {
    let (mut s, a, _) = session();
    s.execute("edit.transform.rotate90Cw", json!({})).unwrap();
    for (size, repeats) in [((1000, 700), true), ((500, 700), false)] {
        s.execute("file.new", json!({"width": size.0, "height": size.1})).unwrap();
        assert_eq!(s.is_enabled(AGAIN), repeats, "{size:?}");
    }
    s.execute("document.activate", json!({"document": 0})).unwrap();
    s.execute(AGAIN, json!({})).unwrap();
    assert_eq!(bounds(&s, a), A, "back in the first document");
}

/// A stored id is no opening: a file of another size that carries the id of the closed turned document
/// does not take its turn.
#[test]
fn another_file_with_the_stored_id_of_the_turned_document_does_not_repeat_the_turn() {
    for (size, repeats) in [((500, 700), false), ((1000, 700), true)] {
        let (mut s, _, _) = session();
        s.execute("edit.transform.rotate90Cw", json!({})).unwrap();
        let id = s.active().unwrap().doc.id;
        s.execute("file.close", json!({"save": "discard"})).unwrap();
        let mut doc = Document::new("Other", Size::new(size.0, size.1), ColorMode::Rgb, SampleType::U8);
        doc.id = id;
        s.add_document(doc, None);
        assert_eq!(s.active().unwrap().doc.id, id, "the fixture: the stored id is kept");
        assert_eq!(s.is_enabled(AGAIN), repeats, "{size:?}");
    }
}

/// What Again itself ran after a turn keeps to these documents too.
#[test]
fn a_repeated_turn_stays_with_its_document_size() {
    for again in [AGAIN, "edit.transform.againCopy"] {
        let (mut s, _, _) = session();
        s.execute("edit.transform.rotate90Cw", json!({})).unwrap();
        s.execute(again, json!({})).unwrap();
        assert!(s.is_enabled(AGAIN), "{again}: in the same document");
        s.execute("file.new", json!({"width": 500, "height": 700})).unwrap();
        assert!(!s.is_enabled(AGAIN), "{again}: in one of another size");
    }
    // A box has no such point: Again takes it anywhere, as before.
    let (mut s, _, _) = session();
    s.execute("edit.transform", json!({"matrix": [1, 0, 0, 1, 10, 0]})).unwrap();
    s.execute(AGAIN, json!({})).unwrap();
    s.execute("file.new", json!({"width": 500, "height": 700})).unwrap();
    assert!(s.is_enabled(AGAIN));
}

/// An action holds what Again ran, not the turn it repeated: played, it is the newest transform.
#[test]
fn a_played_repeat_can_be_repeated() {
    let (mut s, _, _) = session();
    s.execute("edit.transform.rotate90Cw", json!({})).unwrap();
    s.execute("actions.record", json!({"name": "Turn"})).unwrap();
    s.execute(AGAIN, json!({})).unwrap();
    s.execute("actions.stop", json!({})).unwrap();
    let action = s.actions().list.actions()[0].clone();

    for moved_before in [false, true] {
        let (mut s, a, b) = session();
        s.actions_mut().list.push(action.clone()).unwrap();
        if moved_before {
            s.execute("edit.transform", json!({"layer": b.0, "matrix": [1, 0, 0, 1, 10, 0]})).unwrap();
        }
        s.execute("actions.play", json!({"action": "Turn"})).unwrap();
        assert_eq!(bounds(&s, a), Rect::new(250, 100, 550, 500), "played");
        s.execute(AGAIN, json!({})).unwrap();
        assert_eq!(bounds(&s, a), A, "and repeated, another layer moved before: {moved_before}");
    }
}

#[test]
fn a_turn_of_a_targeted_colour_channel_is_not_repeated() {
    for target in [json!({"color": 0}), json!({"colors": [0]})] {
        let (mut s, _, _) = session();
        s.execute("edit.transform.rotate90Cw", json!({"target": target})).unwrap();
        assert!(!s.is_enabled(AGAIN), "{target}");
    }
    let (mut s, _, _) = session();
    s.execute("channel.target", json!({"channel": {"color": 0}})).unwrap();
    s.execute("edit.transform.rotate90Cw", json!({})).unwrap();
    assert!(!s.is_enabled(AGAIN), "Red picked in the Channels panel");
}

/// A repeat keeps the canvas of the turn, whatever size its document has by then.
#[test]
fn a_repeat_after_a_resize_does_not_spread_to_documents_of_the_new_size() {
    let (mut s, _, _) = session();
    s.execute("edit.transform.rotate90Cw", json!({})).unwrap();
    s.execute("image.canvasSize", json!({"width": 1200, "height": 700})).unwrap();
    s.execute(AGAIN, json!({})).unwrap();
    for (width, repeats) in [(1200, false), (1000, true)] {
        s.execute("file.new", json!({"width": width, "height": 700})).unwrap();
        assert_eq!(s.is_enabled(AGAIN), repeats, "{width}");
    }
}

/// A transform that takes the journal place of a repeat a batch took back out goes anywhere.
#[test]
fn a_dropped_repeat_does_not_pass_for_the_transform_after_it() {
    let (mut s, _, _) = session();
    s.execute("edit.transform.rotate90Cw", json!({})).unwrap();
    let journal = s.journal.len();
    s.execute(AGAIN, json!({})).unwrap();
    let repeat = s.journal.iter().rfind(|(id, _)| id == "edit.transform").unwrap().1.clone();
    s.journal.truncate(journal);
    s.execute("edit.transform", repeat).unwrap();
    s.execute("file.new", json!({"width": 500, "height": 700})).unwrap();
    assert!(s.is_enabled(AGAIN));
}

#[test]
fn a_turn_that_does_not_apply_gives_way_to_an_older_percent_scale() {
    let (mut s, a, _) = session();
    s.execute("edit.transform", json!({"scaleX": 50, "scaleY": 50, "interpolation": "nearest"})).unwrap();
    assert_eq!(bounds(&s, a), Rect::new(300, 225, 500, 375));
    s.execute("edit.transform.rotate90Cw", json!({})).unwrap();
    s.execute("file.new", json!({"width": 500, "height": 700})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("paint", |doc, active| {
        doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(0, 100, 200, 300), &[1.0; 4]);
        Ok(())
    })
    .unwrap();
    let layer = s.active().unwrap().active_layer.unwrap();
    s.execute(AGAIN, json!({})).unwrap();
    assert_eq!(bounds(&s, layer), Rect::new(200, 200, 300, 300), "halved about 400,300");
}
