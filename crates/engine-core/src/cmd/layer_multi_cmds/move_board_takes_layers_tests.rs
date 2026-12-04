//! #18154: a board moved with the Move tool (a drag or an Alt-drag copy) takes in each loose layer
//! that now has more than a tenth of its area on it, on top of its stack, in the same "Move" step.
//! A lock against auto-nesting on the board or on the layer keeps the layer loose, and layers of
//! other boards are never taken.

use super::*;

fn doc(s: &Session) -> &Document {
    &s.active().unwrap().doc
}

fn add_rect(s: &mut Session, r: Rect, name: &str) -> LayerId {
    s.edit("rect", |doc, active| {
        let fmt = doc.pixel_format();
        let mut l = Layer::raster(name.to_string(), fmt);
        l.surface_mut().unwrap().fill_rect(r, &photocraft_raster::from_rgba(&fmt, [0.5, 0.5, 0.5, 1.0]));
        let id = doc.insert_above(None, l);
        *active = Some(id);
        Ok(id)
    })
    .unwrap()
}

fn board(s: &mut Session, rect: [i32; 4], name: &str) -> LayerId {
    LayerId(s.execute("layer.new.artboard", json!({"rect": rect, "name": name})).unwrap()["layer"].as_u64().unwrap())
}

fn into(s: &mut Session, id: LayerId, parent: LayerId) {
    s.execute("layer.moveTo", json!({"layer": id.0, "target": parent.0, "position": "into"})).unwrap();
}

fn select(s: &mut Session, id: LayerId) {
    s.execute("layer.select", json!({"layer": id.0, "mode": "replace"})).unwrap();
}

struct Doc {
    s: Session,
    b1: LayerId,
    b2: LayerId,
    c: LayerId,
    d: LayerId,
}

/// The issue's test document: Board1 (50,50-450,450) holds A, B and group G with G1; Board2
/// (550,50-950,450) holds C; D (100,550-200,630) is a loose top-level layer.
fn setup() -> Doc {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 1000, "height": 700})).unwrap();
    let b1 = board(&mut s, [50, 50, 400, 400], "Board1");
    let b2 = board(&mut s, [550, 50, 400, 400], "Board2");
    let a = add_rect(&mut s, Rect::new(100, 100, 200, 200), "A");
    into(&mut s, a, b1);
    let b = add_rect(&mut s, Rect::new(250, 250, 350, 350), "B");
    into(&mut s, b, b1);
    let g = s
        .edit("group", |doc, _| {
            let fmt = doc.pixel_format();
            let mut g1 = Layer::raster("G1".to_string(), fmt);
            g1.surface_mut().unwrap().fill_rect(Rect::new(300, 100, 400, 150), &photocraft_raster::from_rgba(&fmt, [0.5, 0.5, 0.5, 1.0]));
            Ok(doc.insert_above(None, Layer::group("G", vec![g1])))
        })
        .unwrap();
    into(&mut s, g, b1);
    let c = add_rect(&mut s, Rect::new(600, 100, 700, 200), "C");
    into(&mut s, c, b2);
    let d = add_rect(&mut s, Rect::new(100, 550, 200, 630), "D");
    Doc { s, b1, b2, c, d }
}

/// Drags the selected layers by `dx`,`dy` with the Move tool, auto-nesting on.
fn drag(s: &mut Session, dx: i32, dy: i32) {
    s.execute("layer.translate", json!({"dx": dx, "dy": dy, "nest": true})).unwrap();
}

fn children(s: &Session, board: LayerId) -> Vec<LayerId> {
    doc(s).layer(board).unwrap().children().unwrap().iter().map(|l| l.id).collect()
}

#[test]
fn a_board_dragged_over_a_loose_layer_takes_it_in_on_top() {
    let Doc { mut s, b1, d, .. } = setup();
    select(&mut s, b1);
    let steps = s.active().unwrap().history.past_len();
    drag(&mut s, 0, 150);
    assert_eq!(doc(&s).artboard_of(d), Some(b1), "Board1 covering 50 of D's 80 rows takes D in");
    assert_eq!(children(&s, b1).last(), Some(&d), "D lands on top of Board1's stack");
    assert_eq!(s.active().unwrap().history.past_len(), steps + 1, "the move and the nesting are one step");

    s.undo();
    assert_eq!(doc(&s).artboard_of(d), None, "one Undo leaves D loose again");
    assert!(doc(&s).layers.iter().any(|l| l.id == d));
}

#[test]
fn more_than_a_tenth_of_the_layer_on_the_board_decides() {
    // Board1's bottom edge at 450 + dy: 4 of D's 80 rows (5 %) at dy 104, 12 rows (15 %) at dy 112.
    for (dy, taken) in [(104, false), (112, true)] {
        let Doc { mut s, b1, d, .. } = setup();
        select(&mut s, b1);
        drag(&mut s, 0, dy);
        assert_eq!(doc(&s).artboard_of(d) == Some(b1), taken, "Board1 moved by {dy}");
    }
}

#[test]
fn an_alt_drag_copy_takes_the_layer_into_the_copy() {
    let Doc { mut s, b1, d, .. } = setup();
    let kept = children(&s, b1);
    select(&mut s, b1);
    // The Move tool's Alt-drag: an in-place copy, then the move of the copy.
    s.execute("layer.duplicate", json!({"inPlace": true, "withLinks": true})).unwrap();
    let copy = s.active().unwrap().active_layer.unwrap();
    assert_ne!(copy, b1);
    drag(&mut s, 0, 150);
    assert_eq!(doc(&s).artboard_of(d), Some(copy), "D joins the copy");
    assert_eq!(children(&s, copy).last(), Some(&d));
    assert_eq!(children(&s, b1), kept, "the original board keeps just its own children");
    assert_eq!(doc(&s).walk().iter().filter(|(_, _, l)| l.name == "D").count(), 1, "D is not copied");
}

#[test]
fn a_lock_against_auto_nesting_keeps_the_layer_loose() {
    for locked in ["board", "layer"] {
        let Doc { mut s, b1, d, .. } = setup();
        select(&mut s, if locked == "board" { b1 } else { d });
        s.execute("layer.lockLayers", json!({"artboard": true})).unwrap();
        select(&mut s, b1);
        drag(&mut s, 0, 150);
        assert_eq!(doc(&s).artboard_of(d), None, "lock on the {locked}: D stays loose");
    }
}

#[test]
fn layers_of_other_boards_are_never_taken() {
    let Doc { mut s, b1, b2, c, .. } = setup();
    select(&mut s, b1);
    drag(&mut s, 500, 0);
    assert_eq!(doc(&s).artboard_of(c), Some(b2), "C stays in Board2 under the moved Board1");
}

#[test]
fn lock_all_keeps_the_layer_loose() {
    let Doc { mut s, b1, d, .. } = setup();
    select(&mut s, d);
    s.execute("layer.lockLayers", json!({"all": true})).unwrap();
    select(&mut s, b1);
    drag(&mut s, 0, 150);
    assert_eq!(doc(&s).artboard_of(d), None, "Lock All on D: D stays loose");
}
