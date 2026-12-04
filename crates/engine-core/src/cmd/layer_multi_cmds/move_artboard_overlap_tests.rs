//! #18140: after a Move drag a layer that still overlaps its own artboard stays in it, even with
//! its centre off the board; a layer that no longer overlaps it joins the board under its centre,
//! else the top level. Each moved layer is decided on its own, in one "Move" step.

use super::*;

fn doc(s: &Session) -> &Document {
    &s.active().unwrap().doc
}

fn add_square(s: &mut Session, r: Rect) -> LayerId {
    s.edit("sq", |doc, active| {
        let fmt = doc.pixel_format();
        let mut l = Layer::raster(doc.next_layer_name("Layer"), fmt);
        l.surface_mut().unwrap().fill_rect(r, &photocraft_raster::from_rgba(&fmt, [1.0, 0.0, 0.0, 1.0]));
        let id = doc.insert_above(None, l);
        *active = Some(id);
        Ok(id)
    })
    .unwrap()
}

fn board(s: &mut Session, rect: [i32; 4], name: &str) -> LayerId {
    LayerId(s.execute("layer.new.artboard", json!({"rect": rect, "name": name})).unwrap()["layer"].as_u64().unwrap())
}

fn bounds(s: &Session, id: LayerId) -> Rect {
    doc(s).layer(id).unwrap().surface().unwrap().content_bounds()
}

/// Board1 at 50,50-450,450 and Board2 at 550,50-950,450; A (100,100-200,200) and B
/// (260,200-360,300) in Board1.
fn two_boards() -> (Session, LayerId, LayerId, LayerId, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 1000, "height": 700})).unwrap();
    let b1 = board(&mut s, [50, 50, 400, 400], "Board1");
    let b2 = board(&mut s, [550, 50, 400, 400], "Board2");
    let a = add_square(&mut s, Rect::new(100, 100, 200, 200));
    let b = add_square(&mut s, Rect::new(260, 200, 360, 300));
    for id in [a, b] {
        s.execute("layer.moveTo", json!({"layer": id.0, "target": b1.0, "position": "into"})).unwrap();
        assert_eq!(doc(&s).artboard_of(id), Some(b1));
    }
    assert_eq!(bounds(&s, a), Rect::new(100, 100, 200, 200), "joining from the top level doesn't shift");
    (s, b1, b2, a, b)
}

fn move_together(s: &mut Session, ids: &[LayerId], dx: i32, dy: i32) {
    for (i, id) in ids.iter().enumerate() {
        let mode = if i == 0 { "replace" } else { "add" };
        s.execute("layer.select", json!({"layer": id.0, "mode": mode})).unwrap();
    }
    let steps = s.active().unwrap().history.past_len();
    s.execute("layer.translate", json!({"dx": dx, "dy": dy, "nest": true})).unwrap();
    let hist = &s.active().unwrap().history;
    assert_eq!((hist.past_len(), hist.undo_label()), (steps + 1, Some("Move")), "one Move step");
}

#[test]
fn a_layer_still_overlapping_its_board_stays_in_it() {
    // 10 px over Board1's right edge, its centre (490) on no board.
    let (mut s, b1, _, a, _) = two_boards();
    move_together(&mut s, &[a], 340, 0);
    assert_eq!(bounds(&s, a), Rect::new(440, 100, 540, 200));
    assert_eq!(doc(&s).artboard_of(a), Some(b1));
}

#[test]
fn layers_moved_together_are_decided_each_on_its_own() {
    // +300,0: A (400-500) still overlaps Board1, B (560-660) is centred on Board2.
    let (mut s, b1, b2, a, b) = two_boards();
    move_together(&mut s, &[a, b], 300, 0);
    assert_eq!((doc(&s).artboard_of(a), doc(&s).artboard_of(b)), (Some(b1), Some(b2)));
    s.undo();
    assert_eq!((doc(&s).artboard_of(a), doc(&s).artboard_of(b)), (Some(b1), Some(b1)), "Undo takes both back");

    // 0,+300: A (y 400-500) still overlaps Board1, B (y 500-600) is off every board.
    let (mut s, b1, _, a, b) = two_boards();
    move_together(&mut s, &[a, b], 0, 300);
    assert_eq!((doc(&s).artboard_of(a), doc(&s).artboard_of(b)), (Some(b1), None));
    assert!(doc(&s).layers.iter().any(|l| l.id == b), "B goes to the top level");
}

#[test]
fn a_layer_off_its_board_joins_the_board_under_its_centre_or_the_top_level() {
    // x 460-560: off Board1, centre 510 between the boards.
    let (mut s, _, _, a, _) = two_boards();
    move_together(&mut s, &[a], 360, 0);
    assert_eq!(doc(&s).artboard_of(a), None);
    // x 500-600 and 540-640: centred on Board2.
    for dx in [400, 440] {
        let (mut s, _, b2, a, _) = two_boards();
        move_together(&mut s, &[a], dx, 0);
        assert_eq!(doc(&s).artboard_of(a), Some(b2), "dx {dx}");
    }
}
