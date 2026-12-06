//! #18468: Convert to Layers on a scaled, rotated, skewed or distorted smart object takes
//! `retainTransforms`. Without it, or with true, the transform stays on the pixels as before; false
//! unpacks the contents at their own size, unrotated, centred where the smart object sits. A smart
//! object that is only moved converts the same either way.

use photocraft_doc::{Layer, LayerContent, LayerId};
use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::Session;

const CONVERT: &str = "layer.smartObjects.convertToLayers";

/// A 400x300 document whose active layer is a smart object made from a 100x60 red rectangle at
/// 50,40. Returns the smart object's id.
fn smart_object(s: &mut Session) -> u64 {
    s.execute("file.new", json!({"width": 400, "height": 300})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("setup", |doc, _| {
        doc.layers.last_mut().unwrap().surface_mut().unwrap().fill_rect(Rect::new(50, 40, 150, 100), &[1.0, 0.0, 0.0, 1.0]);
        Ok(())
    })
    .unwrap();
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    s.active().unwrap().active_layer.unwrap().0
}

fn layer(s: &Session, id: u64) -> &Layer {
    s.active().unwrap().doc.layer(LayerId(id)).unwrap()
}

/// What the layer shows on the canvas: the smart object's rendering, or the pixel layer's pixels.
fn shown(s: &Session, id: u64) -> Rect {
    match &layer(s, id).content {
        LayerContent::Smart(sm) => sm.cache.as_ref().unwrap().content_bounds(),
        _ => layer(s, id).surface().unwrap().content_bounds(),
    }
}

fn asks(s: &Session, id: u64) -> bool {
    crate::smart_cmds::asks_to_retain_transforms(&s.active().unwrap().doc, layer(s, id))
}

fn centre(r: Rect) -> (f64, f64) {
    (f64::from(r.x0 + r.x1) / 2.0, f64::from(r.y0 + r.y1) / 2.0)
}

fn close(a: (f64, f64), b: (f64, f64)) -> bool {
    (a.0 - b.0).abs() <= 1.0 && (a.1 - b.1).abs() <= 1.0
}

fn convert(s: &mut Session, params: Value) -> u64 {
    s.execute(CONVERT, params).unwrap()["layer"].as_u64().unwrap()
}

#[test]
fn no_unpacks_a_scaled_object_at_its_own_size_on_its_centre() {
    let mut s = crate::session();
    let id = smart_object(&mut s);
    let own = shown(&s, id);
    s.execute("edit.transform", json!({"layer": id, "scaleX": 50, "scaleY": 50})).unwrap();
    s.execute("layer.translate", json!({"dx": 120, "dy": 90})).unwrap();
    let placed = shown(&s, id);
    assert!(placed.width() < own.width(), "the fixture is scaled down");
    let out = convert(&mut s, json!({"retainTransforms": false}));
    let unpacked = shown(&s, out);
    assert_eq!((unpacked.width(), unpacked.height()), (own.width(), own.height()), "the contents keep their own size");
    assert!(close(centre(unpacked), centre(placed)), "centred on the smart object: {unpacked:?} vs {placed:?}");
    assert!(matches!(layer(&s, out).content, LayerContent::Raster(_)), "a plain layer replaces the smart object");
}

#[test]
fn no_takes_the_rotation_off() {
    let mut s = crate::session();
    let id = smart_object(&mut s);
    let own = shown(&s, id);
    s.execute("edit.transform", json!({"layer": id, "rotate": 30})).unwrap();
    let placed = shown(&s, id);
    assert!(placed.height() > own.height(), "the fixture is rotated");
    let out = convert(&mut s, json!({"retainTransforms": false}));
    let unpacked = shown(&s, out);
    assert_eq!((unpacked.width(), unpacked.height()), (own.width(), own.height()), "upright again, at its own size");
    assert!(close(centre(unpacked), centre(placed)));
}

#[test]
fn no_on_a_distorted_object_centres_on_its_corners() {
    let mut s = crate::session();
    let id = smart_object(&mut s);
    let own = shown(&s, id);
    let (x0, y0, x1, y1) = (f64::from(own.x0), f64::from(own.y0), f64::from(own.x1), f64::from(own.y1));
    let quad = [[x0 + 30.0, y0 + 20.0], [x1 + 60.0, y0], [x1 + 40.0, y1 + 50.0], [x0, y1 + 30.0]];
    s.execute("edit.transform", json!({"layer": id, "rect": [x0, y0, x1, y1], "quad": quad})).unwrap();
    let corners = quad.iter().fold((0.0, 0.0), |(x, y), [px, py]| (x + px / 4.0, y + py / 4.0));
    let out = convert(&mut s, json!({"retainTransforms": false}));
    let unpacked = shown(&s, out);
    assert_eq!((unpacked.width(), unpacked.height()), (own.width(), own.height()));
    assert!(close(centre(unpacked), corners), "{unpacked:?} centred on the corners' average {corners:?}");
}

#[test]
fn yes_and_no_answer_keep_todays_result() {
    let unpack = |params: Value| {
        let mut s = crate::session();
        let id = smart_object(&mut s);
        s.execute("edit.transform", json!({"layer": id, "scaleX": 50, "scaleY": 50})).unwrap();
        let placed = shown(&s, id);
        let out = convert(&mut s, params);
        (placed, shown(&s, out))
    };
    let (placed, kept) = unpack(json!({}));
    assert_eq!(kept, placed, "without the parameter the transform stays on the pixels");
    assert_eq!(unpack(json!({"retainTransforms": true})).1, kept);
}

#[test]
fn a_moved_object_converts_the_same_either_way() {
    let unpack = |retain: bool| {
        let mut s = crate::session();
        let id = smart_object(&mut s);
        s.execute("layer.translate", json!({"dx": 37, "dy": 21})).unwrap();
        assert!(!asks(&s, id), "a move alone is no transform");
        let placed = shown(&s, id);
        let out = convert(&mut s, json!({"retainTransforms": retain}));
        (placed, shown(&s, out))
    };
    let (placed, kept) = unpack(true);
    assert_eq!(kept, placed);
    assert_eq!(unpack(false).1, kept);
}

#[test]
fn only_a_transformed_unwarped_smart_object_asks() {
    let mut s = crate::session();
    let id = smart_object(&mut s);
    assert!(!asks(&s, id), "a fresh smart object has no transform");
    s.execute("edit.transform", json!({"layer": id, "scaleX": 150, "scaleY": 150})).unwrap();
    assert!(asks(&s, id));
    s.execute("edit.transform.warp", json!({"style": "arc", "bend": 30})).unwrap();
    assert!(!asks(&s, id), "a warped object is refused, not asked");
    let background = s.active().unwrap().doc.layers[0].id.0;
    assert!(!asks(&s, background));
}

#[test]
fn a_bad_answer_changes_nothing() {
    let mut s = crate::session();
    let id = smart_object(&mut s);
    s.execute("edit.transform", json!({"layer": id, "scaleX": 50, "scaleY": 50})).unwrap();
    let revision = s.active().unwrap().revision;
    assert!(s.execute(CONVERT, json!({"retainTransforms": "no"})).is_err());
    assert_eq!(s.active().unwrap().revision, revision);
    assert!(matches!(layer(&s, id).content, LayerContent::Smart(_)));
}
