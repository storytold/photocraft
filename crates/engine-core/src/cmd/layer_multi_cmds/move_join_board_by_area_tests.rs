//! #18152: after a Move drag a layer that no longer overlaps its own artboard joins another board
//! as soon as more than a tenth of its area lies on it, even with its centre off that board; with a
//! tenth or less it goes to the top level. It joins at the top of the board's stack, in one "Move" step.

use super::*;

fn doc(s: &Session) -> &Document {
    &s.active().unwrap().doc
}

fn add_rect(s: &mut Session, r: Rect) -> LayerId {
    s.edit("rect", |doc, active| {
        let fmt = doc.pixel_format();
        let mut l = Layer::raster(doc.next_layer_name("Layer"), fmt);
        l.surface_mut().unwrap().fill_rect(r, &photocraft_raster::from_rgba(&fmt, [1.0, 0.0, 1.0, 1.0]));
        let id = doc.insert_above(None, l);
        *active = Some(id);
        Ok(id)
    })
    .unwrap()
}

fn board(s: &mut Session, rect: [i32; 4], name: &str) -> LayerId {
    LayerId(s.execute("layer.new.artboard", json!({"rect": rect, "name": name})).unwrap()["layer"].as_u64().unwrap())
}

/// Board1 at 50,50-450,450 and Board2 at 550,50-950,450, C (600,100-700,200) in Board2, and a
/// loose top-level layer at `loose`.
fn two_boards(loose: Rect) -> (Session, LayerId, LayerId, LayerId, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 1000, "height": 700})).unwrap();
    let b1 = board(&mut s, [50, 50, 400, 400], "Board1");
    let b2 = board(&mut s, [550, 50, 400, 400], "Board2");
    let c = add_rect(&mut s, Rect::new(600, 100, 700, 200));
    s.execute("layer.moveTo", json!({"layer": c.0, "target": b2.0, "position": "into"})).unwrap();
    let l = add_rect(&mut s, loose);
    assert_eq!(doc(&s).artboard_of(l), None);
    (s, b1, b2, c, l)
}

fn move_layer(s: &mut Session, id: LayerId, dx: i32, dy: i32) {
    s.execute("layer.select", json!({"layer": id.0, "mode": "replace"})).unwrap();
    let steps = s.active().unwrap().history.past_len();
    s.execute("layer.translate", json!({"dx": dx, "dy": dy, "nest": true})).unwrap();
    let hist = &s.active().unwrap().history;
    assert_eq!((hist.past_len(), hist.undo_label()), (steps + 1, Some("Move")), "one Move step");
}

fn children(s: &Session, board: LayerId) -> Vec<LayerId> {
    doc(s).layer(board).unwrap().children().unwrap().iter().map(|l| l.id).collect()
}

#[test]
fn a_loose_layer_joins_a_board_holding_more_than_a_tenth_of_it() {
    // A 100x100 layer from 100,550: at x 470-570 a fifth is on Board2, at x 490-590 two fifths
    // with its centre (540) still off the board.
    for dx in [370, 390] {
        let (mut s, _, b2, c, a) = two_boards(Rect::new(100, 550, 200, 650));
        move_layer(&mut s, a, dx, -450);
        assert_eq!(doc(&s).artboard_of(a), Some(b2), "dx {dx}");
        assert_eq!(children(&s, b2), vec![c, a], "on top of the board's stack");
        s.undo();
        assert_eq!(doc(&s).artboard_of(a), None, "Undo takes it back");
    }
    // At x 460-560 a tenth is on Board2: not more than a tenth, so it stays loose.
    let (mut s, _, _, _, a) = two_boards(Rect::new(100, 550, 200, 650));
    move_layer(&mut s, a, 360, -450);
    assert_eq!(doc(&s).artboard_of(a), None);
}

#[test]
fn a_wide_layer_joins_by_area_with_its_centre_far_off_the_board() {
    // 200x40 below Board1, moved up: 5 px (an eighth) on the board joins it, 4 px (a tenth) doesn't.
    let (mut s, b1, _, _, d) = two_boards(Rect::new(100, 550, 300, 590));
    move_layer(&mut s, d, 0, -105);
    assert_eq!(doc(&s).artboard_of(d), Some(b1));
    let (mut s, _, _, _, d) = two_boards(Rect::new(100, 550, 300, 590));
    move_layer(&mut s, d, 0, -104);
    assert_eq!(doc(&s).artboard_of(d), None);
}

#[test]
fn a_layer_leaving_its_board_joins_another_by_area() {
    // C leaves Board2 for x 420-520: three tenths on Board1, its centre (470) on no board.
    let (mut s, b1, b2, c, _) = two_boards(Rect::new(100, 550, 200, 650));
    move_layer(&mut s, c, -180, 0);
    assert_eq!(doc(&s).artboard_of(c), Some(b1));
    assert!(children(&s, b2).is_empty());
    // x 440-540: a tenth on Board1, so the top level.
    let (mut s, _, _, c, _) = two_boards(Rect::new(100, 550, 200, 650));
    move_layer(&mut s, c, -160, 0);
    assert_eq!(doc(&s).artboard_of(c), None);
}
