use photocraft_doc::{Document, LayerId};
use serde_json::{Value, json};

use crate::Session;

fn add(s: &mut Session, command: &str, params: Value) -> LayerId {
    LayerId(s.execute(command, params).unwrap()["layer"].as_u64().unwrap())
}

fn select(s: &mut Session, id: LayerId) {
    s.execute("layer.select", json!({"layer": id.0})).unwrap();
}

fn board_scene(width: u32, expanded: bool) -> (Session, LayerId, [LayerId; 2]) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 96, "height": 64})).unwrap();
    let board = add(&mut s, "layer.new.artboard", json!({"rect": [0, 0, width, 64]}));
    let bottom = add(&mut s, "layer.new.layer", json!({"name": "Lower"}));
    let top = add(&mut s, "layer.new.layer", json!({"name": "Upper"}));
    select(&mut s, board);
    s.execute("layer.setExpanded", json!({"layer": board.0, "expanded": expanded})).unwrap();
    (s, board, [bottom, top])
}

fn doc(s: &Session) -> &Document {
    &s.active().unwrap().doc
}

fn children(s: &Session, board: LayerId) -> Vec<LayerId> {
    doc(s).layer(board).unwrap().children().unwrap().iter().map(|l| l.id).collect()
}

fn gradient(s: &mut Session) -> LayerId {
    add(s, super::CREATE, json!({"from": [16, 32], "to": [48, 32]}))
}

#[test]
fn gradient_is_placed_above_the_selected_collapsed_canvas_artboard() {
    let (mut s, board, original_children) = board_scene(96, false);
    let before = s.active().unwrap().history.past_len();
    let fill = gradient(&mut s);

    let board_at = doc(&s).path_of(board).unwrap()[0];
    assert_eq!(doc(&s).path_of(fill), Some(vec![board_at + 1]));
    assert_eq!(children(&s, board), original_children);
    assert_eq!(s.active().unwrap().history.past_len(), before + 1);
    s.execute("edit.undo", json!({})).unwrap();
    assert!(doc(&s).layer(fill).is_none());
    assert_eq!(children(&s, board), original_children);
    s.execute("edit.redo", json!({})).unwrap();
    assert_eq!(doc(&s).path_of(fill), Some(vec![board_at + 1]));
}

#[test]
fn gradient_placement_still_nests_for_other_layer_targets() {
    let (mut expanded, board, [bottom, top]) = board_scene(96, true);
    let fill = gradient(&mut expanded);
    assert_eq!(children(&expanded, board), [bottom, top, fill]);

    let (mut child_selected, board, [bottom, top]) = board_scene(96, false);
    select(&mut child_selected, bottom);
    // One selected empty pixel layer becomes the fill in place (#12015): give it pixels, so the fill nests above it.
    child_selected
        .edit("pixels", |doc, _| {
            let fmt = doc.pixel_format();
            let surface = doc.layer_mut(bottom).and_then(|l| l.surface_mut()).expect("a raster layer");
            surface.fill_rect(photocraft_geom::Rect::new(0, 0, 4, 4), &photocraft_raster::from_rgba(&fmt, [0.5, 0.5, 0.5, 1.0]));
            Ok(())
        })
        .unwrap();
    let fill = gradient(&mut child_selected);
    assert_eq!(children(&child_selected, board), [bottom, fill, top]);

    let (mut short_board, board, [bottom, top]) = board_scene(72, false);
    let fill = gradient(&mut short_board);
    assert_eq!(children(&short_board, board), [bottom, top, fill]);

    let (mut several_selected, board, [bottom, top]) = board_scene(96, false);
    let other = add(&mut several_selected, "layer.new.artboard", json!({"rect": [0, 0, 32, 64]}));
    several_selected.execute("layer.select", json!({"layers": [other.0, board.0]})).unwrap();
    let fill = gradient(&mut several_selected);
    assert_eq!(children(&several_selected, board), [bottom, top, fill]);
}

#[test]
fn outside_canvas_drags_and_other_new_layers_keep_existing_placement() {
    let (mut s, board, [bottom, top]) = board_scene(96, false);
    let fill = add(&mut s, super::CREATE, json!({"from": [-40, 32], "to": [-12, 32]}));
    select(&mut s, board);
    let solid = add(&mut s, "layer.newFillLayer.solidColor", json!({"color": "#008000"}));
    assert_eq!(children(&s, board), [bottom, top, fill, solid]);
}
