//! #19674 (engine half): `layer.fillBehind` adds a Solid Color fill layer below a layer, the
//! "fill the background" step of the task bar that follows Remove Background. It works without
//! the window, takes a colour, and is one history state.

use photocraft_doc::{Fill, LayerContent};
use serde_json::{Value, json};

use crate::Session;

const FILL: &str = "layer.fillBehind";

/// A document with its Background and a pixel layer "Cutout" on top, the active layer.
fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 16, "background": "white"})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Cutout"})).unwrap();
    s
}

/// Layer names from the bottom of the stack up.
fn names(s: &Session) -> Vec<String> {
    s.active().unwrap().doc.layers.iter().map(|layer| layer.name.clone()).collect()
}

fn steps(s: &Session) -> usize {
    s.active().unwrap().history.past_len()
}

fn solid(s: &Session, id: u64) -> photocraft_color::Color {
    match s.active().unwrap().doc.layer(photocraft_doc::LayerId(id)).unwrap().content {
        LayerContent::Fill(Fill::Solid(color)) => color,
        _ => panic!("not a solid fill"),
    }
}

#[test]
fn the_fill_sits_directly_below_the_layer_and_becomes_active() {
    let mut s = session();
    let id = s.execute(FILL, json!({"color": "#336699"})).unwrap()["layer"].as_u64().unwrap();
    let names = names(&s);
    let below = names.iter().position(|n| n == "Background 1").expect("the fill is named after the background");
    assert_eq!(names.get(below + 1).map(String::as_str), Some("Cutout"), "directly under the layer: {names:?}");
    assert!(below > 0, "above the Background layer: {names:?}");
    assert_eq!(s.active().unwrap().active_layer, Some(photocraft_doc::LayerId(id)), "the new layer is the active one");
    let reference = s.execute("layer.newFillLayer.solidColor", json!({"color": "#336699"})).unwrap()["layer"].as_u64().unwrap();
    assert_eq!(solid(&s, id), solid(&s, reference), "the colour parameter is used");
}

#[test]
fn one_history_step_that_undo_takes_back() {
    let mut s = session();
    let (before, layers) = (steps(&s), names(&s));
    s.execute(FILL, json!({"color": "#ff0000"})).unwrap();
    assert_eq!(steps(&s), before + 1);
    assert_eq!(s.active().unwrap().history.entries().last().map(String::as_str), Some("Background Solid Fill"));
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(names(&s), layers, "undo removes the fill layer");
}

#[test]
fn the_colour_defaults_to_the_foreground() {
    let mut s = session();
    s.execute("tools.setColors", json!({"foreground": "#336699"})).unwrap();
    let id = s.execute(FILL, json!({})).unwrap()["layer"].as_u64().unwrap();
    let explicit = s.execute(FILL, json!({"color": "#336699"})).unwrap()["layer"].as_u64().unwrap();
    assert_eq!(solid(&s, id), solid(&s, explicit));
}

#[test]
fn a_named_layer_gets_the_fill_below_it_and_the_layer_stays_as_it_was() {
    let mut s = session();
    s.execute("layer.new.layer", json!({"name": "Top"})).unwrap();
    s.execute(FILL, json!({"layer": "Cutout", "color": "#00ff00"})).unwrap();
    let names = names(&s);
    let at = |name: &str| names.iter().position(|n| n == name).unwrap();
    assert_eq!(at("Background 1") + 1, at("Cutout"), "{names:?}");
    assert!(at("Cutout") < at("Top"), "{names:?}");
}

#[test]
fn a_fill_never_goes_under_the_background() {
    let mut s = session();
    s.execute(FILL, json!({"layer": "Background", "color": "#00ff00"})).unwrap();
    let names = names(&s);
    assert_eq!(names.first().map(String::as_str), Some("Background"), "{names:?}");
}

#[test]
fn bad_input_is_refused_and_changes_nothing() {
    let mut s = session();
    let (before, layers) = (steps(&s), names(&s));
    for params in [json!({"layer": "No such layer"}), Value::Null, json!([1])] {
        assert!(s.execute(FILL, params.clone()).is_err(), "{params}");
    }
    assert_eq!((steps(&s), names(&s)), (before, layers));
}

/// The image of a clipped frame places beside the frame: the fill goes below the frame's clipping
/// base, unclipped, as for the frame itself.
#[test]
fn the_image_of_a_clipped_frame_gets_the_fill_below_the_clipping_base() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 16, "background": "white"})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Base"})).unwrap();
    let cutout = s.execute("layer.new.layer", json!({"name": "Cutout"})).unwrap()["layer"].as_u64().unwrap();
    let frame = s.execute("layer.new.frameFromLayers", json!({"layer": cutout})).unwrap()["layer"].as_u64().unwrap();
    s.execute("layer.createClippingMask", json!({"layer": frame})).unwrap();
    let doc = &s.active().unwrap().doc;
    assert!(doc.layer(photocraft_doc::LayerId(frame)).unwrap().clipped, "the frame is clipped to Base");
    let image = doc.layer(photocraft_doc::LayerId(frame)).unwrap().children().unwrap()[0].id;

    let id = s.execute(FILL, json!({"layer": image.0, "color": "#336699"})).unwrap()["layer"].as_u64().unwrap();
    let names = names(&s);
    let at = names.iter().position(|n| n == "Background 1").expect("the fill");
    assert_eq!(names.get(at + 1).map(String::as_str), Some("Base"), "below the clipping base: {names:?}");
    let doc = &s.active().unwrap().doc;
    assert!(!doc.layer(photocraft_doc::LayerId(id)).unwrap().clipped, "a background fill is not clipped");
    assert_eq!(doc.layer(photocraft_doc::LayerId(frame)).unwrap().children().unwrap().len(), 1, "the frame keeps only its image");
}

#[test]
fn a_clipped_anchor_gets_the_fill_below_its_clipping_base_unclipped() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 16, "background": "white"})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Base"})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Cutout"})).unwrap();
    s.execute("layer.createClippingMask", json!({})).unwrap();
    assert!(s.active().unwrap().doc.layers.iter().any(|l| l.name == "Cutout" && l.clipped), "the cutout is clipped to Base");
    let id = s.execute(FILL, json!({"color": "#336699"})).unwrap()["layer"].as_u64().unwrap();
    let names = names(&s);
    let at = names.iter().position(|n| n == "Background 1").expect("the fill");
    assert_eq!(&names[at + 1..], ["Base", "Cutout"], "below the clipping base, not inside the clip group: {names:?}");
    let doc = &s.active().unwrap().doc;
    assert!(!doc.layer(photocraft_doc::LayerId(id)).unwrap().clipped, "a background fill is not clipped");
    assert!(doc.layers.iter().any(|l| l.name == "Cutout" && l.clipped), "the cutout stays clipped to Base");
}
