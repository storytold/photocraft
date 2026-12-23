//! New Artboard goes into the stack right above the active layer (#25786): above a top-level
//! layer or artboard, above the artboard holding a nested layer, at the top with none active.

use super::*;

/// 800 x 600 with pixel layers "Red" and "Blue" above it, Red active.
fn session() -> (Session, LayerId, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 800, "height": 600})).unwrap();
    let (red, blue) = s
        .edit("Layers", |doc, active| {
            let fmt = doc.pixel_format();
            let red = doc.insert_above(None, Layer::raster("Red", fmt));
            let blue = doc.insert_above(None, Layer::raster("Blue", fmt));
            *active = Some(red);
            Ok((red, blue))
        })
        .unwrap();
    (s, red, blue)
}

fn new_board(s: &mut Session) -> (LayerId, Value) {
    let r = s.execute("layer.new.artboard", json!({})).unwrap();
    (LayerId(r["layer"].as_u64().unwrap()), r["rect"].clone())
}

fn set_active(s: &mut Session, id: Option<LayerId>) {
    s.edit("Select", |_, active| {
        *active = id;
        Ok(())
    })
    .unwrap();
}

/// Top-level stack, bottom to top.
fn stack(s: &Session) -> Vec<LayerId> {
    s.active().unwrap().doc.layers.iter().map(|l| l.id).collect()
}

fn index(s: &Session, id: LayerId) -> usize {
    stack(s).iter().position(|&l| l == id).unwrap()
}

#[test]
fn a_new_board_goes_right_above_the_active_top_level_layer() {
    let (mut s, red, blue) = session();
    let (board, _) = new_board(&mut s);
    assert_eq!(index(&s, board), index(&s, red) + 1);
    assert!(index(&s, board) < index(&s, blue), "the board stays below the layer above Red");
}

#[test]
fn a_new_board_goes_right_above_the_active_artboard() {
    let (mut s, red, _) = session();
    let (first, _) = new_board(&mut s);
    let (second, _) = new_board(&mut s);
    set_active(&mut s, Some(first));
    let (third, _) = new_board(&mut s);
    assert_eq!(index(&s, third), index(&s, first) + 1);
    assert!(index(&s, third) < index(&s, second));
    assert!(index(&s, red) < index(&s, first));
}

#[test]
fn a_layer_inside_an_artboard_puts_the_new_board_above_that_artboard() {
    let (mut s, red, blue) = session();
    let (board, _) = new_board(&mut s);
    let inner = s
        .edit("Inner", |doc, _| {
            let fmt = doc.pixel_format();
            let l = Layer::raster("Inner", fmt);
            let id = l.id;
            doc.layer_mut(board).unwrap().children_mut().unwrap().push(l);
            Ok(id)
        })
        .unwrap();
    set_active(&mut s, Some(inner));
    let (next, _) = new_board(&mut s);
    assert!(s.active().unwrap().doc.path_of(next).unwrap().len() == 1, "artboards stay top-level");
    assert_eq!(index(&s, next), index(&s, board) + 1);
    assert!(index(&s, red) < index(&s, next) && index(&s, next) < index(&s, blue));
}

#[test]
fn with_no_active_layer_the_new_board_goes_on_top() {
    let (mut s, _, _) = session();
    set_active(&mut s, None);
    let (board, _) = new_board(&mut s);
    assert_eq!(stack(&s).last(), Some(&board));
}

#[test]
fn the_active_layer_moves_the_board_in_the_stack_but_not_on_the_canvas() {
    let (mut low, _, _) = session();
    let (mut high, _, blue) = session();
    set_active(&mut high, Some(blue));
    let (_, low_rect) = new_board(&mut low);
    let (_, high_rect) = new_board(&mut high);
    assert_eq!(low_rect, high_rect);
}

#[test]
fn a_new_board_above_a_clipping_base_goes_past_its_clipped_layers() {
    let (mut s, red, blue) = session();
    s.edit("Clip", |doc, _| {
        doc.layer_mut(blue).unwrap().clipped = true;
        Ok(())
    })
    .unwrap();
    let (board, _) = new_board(&mut s);
    assert!(index(&s, board) > index(&s, blue), "the board does not split Blue from its base");
    let d = &s.active().unwrap().doc;
    assert!(d.layer(blue).unwrap().clipped, "Blue still clips to Red");
    assert_eq!(index(&s, blue), index(&s, red) + 1);
    assert!(!d.layer(board).unwrap().clipped);
}
