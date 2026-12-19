//! #12621 and #17804: Layer from Background makes a different layer for the History Brush, and
//! Background from Layer gives the old Background's identity back to the layer it converts, so a
//! source from before both paints that Background from the old Background's pixels.

use super::*;

const GREY: [u8; 3] = [128, 128, 128];
const RED: [u8; 3] = [255, 0, 0];

fn active(s: &Session) -> photocraft_doc::LayerId {
    s.active().unwrap().active_layer.unwrap()
}

fn fill_rect(s: &mut Session, [x, y, width, height]: [u32; 4], color: &str) {
    s.execute("select.rect", json!({"x": x, "y": y, "width": width, "height": height})).unwrap();
    s.execute("edit.fill", json!({"contents": "color", "color": color})).unwrap();
    s.execute("select.deselect", json!({})).unwrap();
}

fn pixel(s: &Session, layer: photocraft_doc::LayerId, x: i32, y: i32) -> [u8; 3] {
    let p = s.active().unwrap().doc.layer(layer).unwrap().surface().unwrap().rgba(x, y);
    [0, 1, 2].map(|c| (p[c].clamp(0.0, 1.0) * 255.0).round() as u8)
}

/// A 100 x 100 document: a grey Background, layers "A" and "Top", snapshot 1 of that (two layers
/// above a Background), then every layer filled red.
fn document() -> (Session, photocraft_doc::LayerId, photocraft_doc::LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 100, "height": 100, "mode": "rgb"})).unwrap();
    let background = active(&s);
    fill_rect(&mut s, [0, 0, 100, 100], "#808080");
    s.execute("layer.new.layer", json!({"name": "A"})).unwrap();
    let a = active(&s);
    fill_rect(&mut s, [10, 10, 30, 30], "#ffff00");
    s.execute("layer.new.layer", json!({"name": "Top"})).unwrap();
    s.execute("history.newSnapshot", json!({"name": "Setup"})).unwrap();
    for layer in [background, a] {
        s.execute("layer.select", json!({"layer": layer.0})).unwrap();
        s.execute("edit.fill", json!({"contents": "color", "color": "#ff0000"})).unwrap();
    }
    (s, background, a)
}

fn click(s: &mut Session, layer: photocraft_doc::LayerId, x: i32, y: i32) -> crate::Result<Value> {
    s.execute("paint.historyBrush", json!({"layer": layer.0, "points": [[x, y]], "size": 20, "hardness": 100, "opacity": 100, "snapshot": 1}))
}

#[test]
fn a_layer_made_from_the_background_is_refused_against_a_source_from_before() {
    let (mut s, background, _) = document();
    s.execute("layer.new.layerFromBackground", json!({})).unwrap();
    let layer = active(&s);
    assert_ne!(layer, background, "the converted layer is a different layer");
    let steps = s.active().unwrap().history.past_len();
    assert!(click(&mut s, layer, 70, 70).is_err(), "the source's layers do not include it");
    assert_eq!(s.active().unwrap().history.past_len(), steps, "no state is added");
    assert_eq!(pixel(&s, layer, 70, 70), RED);
}

/// The Art History Brush wasn't measured: a source from before still finds the converted layer.
#[test]
fn the_art_history_brush_still_finds_the_layer_made_from_the_background() {
    let (mut s, _, _) = document();
    s.execute("layer.new.layerFromBackground", json!({})).unwrap();
    let layer = active(&s);
    let steps = s.active().unwrap().history.past_len();
    s.execute(
        "paint.artHistoryBrush",
        json!({"layer": layer.0, "points": [[60, 70], [80, 70]], "size": 20, "hardness": 100, "style": "tightMedium", "snapshot": 1}),
    )
    .unwrap();
    assert_eq!(s.active().unwrap().history.past_len(), steps + 1, "the stroke paints");
}

#[test]
fn convert_undo_convert_again_keeps_the_selection_on_the_layer() {
    let (mut s, background, _) = document();
    s.execute("layer.new.layerFromBackground", json!({})).unwrap();
    let first = active(&s);
    assert_eq!(s.active().unwrap().selected_layers(), &[first]);
    s.execute("edit.undo", json!({})).unwrap();
    assert!(s.active().unwrap().doc.is_background(background), "undo brings the Background back with its id");
    s.execute("layer.new.layerFromBackground", json!({})).unwrap();
    let second = active(&s);
    assert_ne!(second, background);
    assert_eq!(s.active().unwrap().selected_layers(), &[second]);
    assert!(s.active().unwrap().doc.layer(second).is_some());
}

#[test]
fn the_new_background_paints_from_the_old_backgrounds_source() {
    let (mut s, background, a) = document();
    s.execute("layer.new.layerFromBackground", json!({})).unwrap();
    let former = active(&s);
    s.execute("layer.select", json!({"layer": a.0})).unwrap();
    s.execute("layer.new.backgroundFromLayer", json!({})).unwrap();
    let new_background = active(&s);
    assert_eq!(new_background, background, "it takes over the old Background's identity");
    click(&mut s, new_background, 70, 70).unwrap();
    assert_eq!(pixel(&s, new_background, 70, 70), GREY, "painted from the old Background's source");
    assert!(click(&mut s, former, 70, 70).is_err(), "the former Background stays refused");
}

/// Undoing Background from Layer and running it again takes the old Background's identity again.
#[test]
fn background_from_layer_after_its_undo_takes_the_old_identity_again() {
    let (mut s, background, a) = document();
    s.execute("layer.new.layerFromBackground", json!({})).unwrap();
    s.execute("layer.select", json!({"layer": a.0})).unwrap();
    s.execute("layer.new.backgroundFromLayer", json!({})).unwrap();
    assert_eq!(active(&s), background);
    s.execute("edit.undo", json!({})).unwrap();
    assert!(s.active().unwrap().doc.layer(background).is_none(), "undo frees the old Background's id");
    s.execute("layer.select", json!({"layer": a.0})).unwrap();
    s.execute("layer.new.backgroundFromLayer", json!({})).unwrap();
    let again = active(&s);
    assert_eq!(again, background, "the repeated conversion takes over the old Background's identity");
    click(&mut s, again, 70, 70).unwrap();
    assert_eq!(pixel(&s, again, 70, 70), GREY, "painted from the old Background's source, not A's");
}

#[test]
fn a_document_that_never_had_a_background_keeps_the_layers_own_id() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 20, "height": 20, "mode": "rgb", "background": "transparent"})).unwrap();
    s.execute("layer.new.layer", json!({"name": "B"})).unwrap();
    let b = active(&s);
    s.execute("layer.new.backgroundFromLayer", json!({})).unwrap();
    assert!(s.active().unwrap().doc.is_background(b), "the layer keeps its id");
}
