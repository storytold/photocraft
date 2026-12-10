//! The document background colour still applies when the source mask owns the toolbox swatches.

use photocraft_doc::{Document, LayerId};
use photocraft_engine::Session;
use serde_json::json;

const GREEN: [u8; 4] = [0, 200, 0, 255];
const RED: [u8; 4] = [255, 0, 0, 255];

fn document(s: &Session) -> &Document {
    &s.active().unwrap().doc
}

fn source() -> (Session, LayerId) {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 200, "height": 150, "background": "transparent", "mode": "rgb", "depth": 8})).unwrap();
    let id = LayerId(s.execute("layer.new.layer", json!({"name": "Red"})).unwrap()["layer"].as_u64().unwrap());
    s.execute("edit.fill", json!({"contents": "color", "color": "#ff0000"})).unwrap();
    s.execute("tools.setColors", json!({"background": "#00c800"})).unwrap();
    (s, id)
}

fn target_mask(s: &mut Session) {
    s.execute("channel.target", json!({"channel": "mask"})).unwrap();
    assert!(s.tools.mask_targeted);
    assert_eq!(s.tools.background, [0.0, 0.0, 0.0, 1.0], "the mask has its own swatches");
}

fn check_conversion(s: &mut Session, id: LayerId, samples: &[((i32, i32), [u8; 4])]) {
    let mask = document(s).layer(id).unwrap().mask.clone();
    let vector = document(s).layer(id).unwrap().vector_mask.clone();
    let steps = s.active().unwrap().history.past_len();

    assert_eq!(s.execute("layer.new.backgroundFromLayer", json!({})).unwrap()["layer"], id.0);
    let background = document(s).background().unwrap();
    assert_eq!(background.id, id);
    assert!(background.mask.is_none() && background.vector_mask.is_none());
    let surface = background.surface().unwrap();
    for &((x, y), pixel) in samples {
        assert_eq!(surface.rgba(x, y).map(|value| (value * 255.0).round() as u8), pixel, "pixel ({x}, {y})");
    }
    let history = &s.active().unwrap().history;
    assert_eq!(history.past_len(), steps + 1);
    assert_eq!(history.undo_label(), Some("Convert to Background"));

    assert!(s.undo());
    let original = document(s).layer(id).unwrap();
    assert_eq!(original.mask, mask);
    assert_eq!(original.vector_mask, vector);
}

#[test]
fn reveal_selection_uses_the_pixel_swatch_with_or_without_a_vector_mask() {
    for vector in [false, true] {
        let (mut s, id) = source();
        s.execute("select.rect", json!({"x": 100, "y": 0, "width": 100, "height": 150})).unwrap();
        s.execute("layer.layerMask.revealSelection", json!({})).unwrap();
        if vector {
            let path = json!({"subpaths": [{"knots": [[50, 40], [150, 40], [150, 110], [50, 110]]}]});
            s.execute("layer.vectorMask.add", json!({"layer": id.0, "path": path})).unwrap();
        }
        target_mask(&mut s);
        let common = [((50, 75), GREEN), ((60, 75), GREEN), ((99, 75), GREEN), ((100, 75), RED), ((125, 75), RED)];
        let edge = if vector { GREEN } else { RED };
        check_conversion(&mut s, id, &[&common[..], &[((150, 75), edge), ((100, 110), edge)]].concat());
    }
}

#[test]
fn a_small_reveal_selection_keeps_the_same_matte_when_the_pixel_thumbnail_is_targeted() {
    for mask_target in [false, true] {
        let (mut s, id) = source();
        s.execute("select.rect", json!({"x": 20, "y": 20, "width": 50, "height": 50})).unwrap();
        s.execute("layer.layerMask.revealSelection", json!({})).unwrap();
        if mask_target {
            target_mask(&mut s);
        }
        check_conversion(&mut s, id, &[((0, 0), GREEN), ((19, 30), GREEN), ((30, 30), RED), ((70, 30), GREEN), ((199, 149), GREEN)]);
    }
}

#[test]
fn painted_reveal_all_and_hide_all_controls_keep_the_same_pixels() {
    for (command, x, colour) in [("layer.layerMask.revealAll", 0, "#000000"), ("layer.layerMask.hideAll", 100, "#ffffff")] {
        let (mut s, id) = source();
        s.execute(command, json!({})).unwrap();
        target_mask(&mut s);
        s.execute("select.rect", json!({"x": x, "y": 0, "width": 100, "height": 150})).unwrap();
        s.execute("edit.fill", json!({"target": "mask", "contents": "color", "color": colour})).unwrap();
        s.execute("select.deselect", json!({})).unwrap();
        s.execute("channel.target", json!({"channel": "composite"})).unwrap();
        check_conversion(&mut s, id, &[((50, 75), GREEN), ((99, 75), GREEN), ((100, 75), RED), ((199, 149), RED)]);
    }
}

/// The hidden area of the new Background, in the document's own channels, after a reveal-selection
/// mask on a red layer; `mask_target` converts while the mask (and its black swatch) is targeted.
/// A `duotone` type converts the document to that Duotone mode first.
fn hidden_area(mode: &str, depth: u32, duotone: Option<&str>, mask_target: bool) -> Vec<f32> {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 40, "height": 30, "background": "transparent", "mode": mode, "depth": depth})).unwrap();
    if let Some(kind) = duotone {
        s.execute("image.mode.duotone", json!({"type": kind})).unwrap();
    }
    let id = LayerId(s.execute("layer.new.layer", json!({"name": "Red"})).unwrap()["layer"].as_u64().unwrap());
    s.execute("edit.fill", json!({"contents": "color", "color": "#ff0000"})).unwrap();
    s.execute("tools.setColors", json!({"background": "#00c800"})).unwrap();
    s.execute("select.rect", json!({"x": 20, "y": 0, "width": 20, "height": 30})).unwrap();
    s.execute("layer.layerMask.revealSelection", json!({})).unwrap();
    if mask_target {
        target_mask(&mut s);
    } else {
        s.execute("channel.target", json!({"channel": "composite"})).unwrap();
        assert!(!s.tools.mask_targeted);
    }
    s.execute("layer.new.backgroundFromLayer", json!({})).unwrap();
    let background = document(&s).background().unwrap();
    assert_eq!(background.id, id);
    background.surface().unwrap().read_region(photocraft_geom::Rect::new(5, 15, 6, 16))
}

#[test]
fn every_mode_and_depth_mattes_with_the_pixel_background_while_the_mask_is_targeted() {
    let docs = [("rgb", 16), ("rgb", 32), ("grayscale", 8), ("grayscale", 16), ("grayscale", 32), ("cmyk", 8), ("cmyk", 16), ("lab", 8), ("lab", 16)];
    for kind in ["monotone", "duotone"] {
        let hidden = |mask_target| hidden_area("grayscale", 8, Some(kind), mask_target);
        assert_eq!(hidden(true), hidden(false), "{kind}: the hidden area takes the same colour as with the pixels targeted");
    }
    for (mode, depth) in docs {
        let pixels = hidden_area(mode, depth, None, false);
        let mask = hidden_area(mode, depth, None, true);
        assert_eq!(mask, pixels, "{mode}/{depth}: the hidden area takes the same colour as with the pixels targeted");
        let mut black = Session::new();
        black.execute("file.new", json!({"width": 4, "height": 4, "background": "transparent", "mode": mode, "depth": depth})).unwrap();
        let layer = LayerId(black.execute("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap());
        black.execute("edit.fill", json!({"contents": "color", "color": "#000000"})).unwrap();
        let black = document(&black).layer(layer).unwrap().surface().unwrap().read_region(photocraft_geom::Rect::new(1, 1, 2, 2));
        assert_ne!(mask, black, "{mode}/{depth}: the hidden area is not the mask's black");
    }
}
