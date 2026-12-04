//! #18151: after a Move drag a layer that leaves every artboard for the top level lands above every
//! other top-level layer, not just above the board it left. An emptied group stays in its board;
//! layers leaving together keep their order. One "Move" step, undone in one.

use super::*;

fn doc(s: &Session) -> &Document {
    &s.active().unwrap().doc
}

fn add_rect(s: &mut Session, r: Rect) -> LayerId {
    s.edit("rect", |doc, active| {
        let fmt = doc.pixel_format();
        let mut l = Layer::raster(doc.next_layer_name("Layer"), fmt);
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

struct Doc {
    s: Session,
    b1: LayerId,
    b2: LayerId,
    a: LayerId,
    b: LayerId,
    g: LayerId,
    g1: LayerId,
    c: LayerId,
    d: LayerId,
}

/// The issue's test document: Board1 (50,50-450,450) holds A, B and group G with G1; Board2
/// (550,50-950,450) holds C; D is a loose layer. Top level from the top: D, Board2, Board1.
fn setup() -> Doc {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 1000, "height": 700})).unwrap();
    let b1 = board(&mut s, [50, 50, 400, 400], "Board1");
    let b2 = board(&mut s, [550, 50, 400, 400], "Board2");
    let a = add_rect(&mut s, Rect::new(100, 100, 200, 200));
    into(&mut s, a, b1);
    let b = add_rect(&mut s, Rect::new(250, 250, 350, 350));
    into(&mut s, b, b1);
    let g1 = add_rect(&mut s, Rect::new(300, 100, 400, 150));
    into(&mut s, g1, b1);
    let g = LayerId(s.execute("layer.groupLayers", json!({"layer": g1.0, "name": "G"})).unwrap()["layer"].as_u64().unwrap());
    let c = add_rect(&mut s, Rect::new(600, 100, 700, 200));
    into(&mut s, c, b2);
    let d = add_rect(&mut s, Rect::new(100, 550, 200, 630));
    let t = Doc { s, b1, b2, a, b, g, g1, c, d };
    assert_eq!(doc(&t.s).artboard_of(t.g), Some(b1));
    assert_eq!(doc(&t.s).path_of(g1).map(|p| p.len()), Some(3), "G1 sits in G in Board1");
    let top = top_level(&t.s);
    assert!(pos(&top, b1) < pos(&top, b2) && pos(&top, b2) < pos(&top, d), "top level from the top: D, Board2, Board1");
    t
}

/// The top-level ids, bottom to top.
fn top_level(s: &Session) -> Vec<LayerId> {
    doc(s).layers.iter().map(|l| l.id).collect()
}

fn pos(ids: &[LayerId], id: LayerId) -> usize {
    ids.iter().position(|i| *i == id).unwrap()
}

/// Selects `ids` and drags them by `dx`,`dy` as the Move tool does: one "Move" step.
fn move_layers(s: &mut Session, ids: &[LayerId], dx: i32, dy: i32) {
    for (k, id) in ids.iter().enumerate() {
        s.execute("layer.select", json!({"layer": id.0, "mode": if k == 0 { "replace" } else { "add" }})).unwrap();
    }
    let steps = s.active().unwrap().history.past_len();
    s.execute("layer.translate", json!({"dx": dx, "dy": dy, "nest": true})).unwrap();
    let hist = &s.active().unwrap().history;
    assert_eq!((hist.past_len(), hist.undo_label()), (steps + 1, Some("Move")), "one Move step");
}

#[test]
fn a_layer_leaving_its_board_lands_above_every_top_level_layer() {
    let Doc { mut s, b1, g, g1, d, .. } = setup();
    let before = doc(&s).path_of(g1);
    move_layers(&mut s, &[g1], 0, 400);
    assert_eq!(doc(&s).artboard_of(g1), None);
    assert_eq!(top_level(&s).last(), Some(&g1), "above D, the topmost layer before");
    assert!(pos(&top_level(&s), d) < pos(&top_level(&s), g1));
    // The emptied group stays where it was.
    assert_eq!(doc(&s).artboard_of(g), Some(b1));
    assert!(doc(&s).layer(g).unwrap().children().unwrap().is_empty());

    s.undo();
    assert_eq!(doc(&s).path_of(g1), before, "one Undo restores the place and the parent");
}

#[test]
fn layers_leaving_one_board_keep_their_order() {
    let Doc { mut s, a, b, d, .. } = setup();
    move_layers(&mut s, &[a, b], 0, 400);
    let top = top_level(&s);
    assert_eq!(&top[top.len() - 2..], &[a, b], "A below B, as in Board1, both on top");
    assert!(pos(&top, d) < pos(&top, a));
}

#[test]
fn layers_leaving_different_boards_keep_their_order() {
    // Not measured: today A (above Board1) ends below C (above Board2); that order stays.
    let Doc { mut s, b2, a, c, d, .. } = setup();
    move_layers(&mut s, &[a, c], 0, 400);
    let top = top_level(&s);
    assert_eq!(&top[top.len() - 2..], &[a, c], "both on top, A below C");
    assert!(pos(&top, d) < pos(&top, a) && pos(&top, b2) < pos(&top, a));
}
