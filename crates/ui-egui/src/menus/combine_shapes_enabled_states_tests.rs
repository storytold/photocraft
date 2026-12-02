//! #18450: Layer › Combine Shapes is enabled exactly when two or more layers are selected and
//! every one is a shape layer (a fill layer with a vector mask), whichever of them is active.
//! Greyed, a call without an explicit `layer`/`subpath` fails with a clear error and adds no
//! history state; an explicit `layer`/`subpath` still acts on that layer's components.

use photocraft_doc::vector::PathOp;
use photocraft_doc::{LayerContent, LayerId};
use serde_json::json;

const ENTRIES: [&str; 5] = [
    "layer.combineShapes.unite",
    "layer.combineShapes.subtractFrontShape",
    "layer.combineShapes.intersectShapeAreas",
    "layer.combineShapes.excludeOverlappingShapes",
    "layer.combineShapes.mergeShapeComponents",
];

fn session() -> photocraft_engine::Session {
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": 100, "height": 100})).unwrap();
    s
}

fn shape(s: &mut photocraft_engine::Session, rect: [f64; 4]) -> LayerId {
    LayerId(s.execute("shape.create", json!({"rect": rect})).unwrap()["layer"].as_u64().unwrap())
}

fn select(s: &mut photocraft_engine::Session, ids: &[LayerId]) {
    for (i, id) in ids.iter().enumerate() {
        let mut p = json!({"layer": id.0});
        if i > 0 {
            p["mode"] = json!("add");
        }
        s.execute("layer.select", p).unwrap();
    }
}

fn app(s: photocraft_engine::Session) -> crate::PhotocraftApp {
    *crate::PhotocraftApp::new(s, crate::Services::default())
}

/// All the entries are `want`.
fn entries(app: &crate::PhotocraftApp, want: bool) {
    for id in ENTRIES {
        assert_eq!(crate::menus::is_enabled(app, id), want, "{id}");
    }
}

/// A session with the layers `build` creates selected in the order it returns them.
fn world(build: impl FnOnce(&mut photocraft_engine::Session) -> Vec<LayerId>) -> (photocraft_engine::Session, Vec<LayerId>) {
    let mut s = session();
    let ids = build(&mut s);
    select(&mut s, &ids);
    (s, ids)
}

/// Two overlapping rectangle shape layers, both selected: the bottom one and the top one.
fn two_shapes() -> (photocraft_engine::Session, LayerId, LayerId) {
    let (s, ids) = world(|s| {
        let a = shape(s, [10.0, 10.0, 30.0, 30.0]);
        let b = shape(s, [25.0, 25.0, 30.0, 30.0]);
        vec![a, b]
    });
    (s, ids[0], ids[1])
}

/// Runs `operation` on the selection and checks it merged `bottom` into `top` as today: one
/// history step, the bottom layer gone, and one Undo restores the document.
fn merged(s: &mut photocraft_engine::Session, bottom: LayerId, top: LayerId, operation: &str) {
    let before = (*s.active().unwrap().doc).clone();
    let history = s.active().unwrap().history.past_len();
    s.execute(operation, json!({})).unwrap_or_else(|e| panic!("{operation}: {e}"));
    let d = &s.active().unwrap().doc;
    assert!(d.layer(bottom).is_none(), "{operation}: the bottom layer is merged away");
    assert!(d.layer(top).is_some(), "{operation}: the top layer is the result");
    assert_eq!(s.active().unwrap().history.past_len(), history + 1, "{operation}: one history step");
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(*s.active().unwrap().doc, before, "{operation}: one Undo restores the document");
}

/// No document: the submenu does not open.
#[test]
fn no_document_greys_the_entries() {
    entries(&app(photocraft_engine::Session::new()), false);
}

/// (a) One shape layer selected: greyed.
#[test]
fn one_shape_layer_greys_the_entries() {
    let (s, _) = world(|s| vec![shape(s, [10.0, 10.0, 30.0, 30.0])]);
    entries(&app(s), false);
}

/// (b) A shape layer with any other layer: greyed, whichever of them is active.
#[test]
fn a_shape_with_any_other_layer_greys_the_entries() {
    for other in ["raster", "type", "group", "bg", "fill"] {
        for first_shape in [false, true] {
            let (s, _) = world(|s| {
                let sh = shape(s, [10.0, 10.0, 30.0, 30.0]);
                let other = match other {
                    "raster" => LayerId(s.execute("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap()),
                    "type" => LayerId(s.execute("type.create", json!({"text": "Hi", "size": 12, "x": 2, "y": 12})).unwrap()["layer"].as_u64().unwrap()),
                    "group" => LayerId(s.execute("layer.new.group", json!({})).unwrap()["layer"].as_u64().unwrap()),
                    "bg" => s.active().unwrap().doc.layers[0].id,
                    _ => LayerId(s.execute("layer.newFillLayer.solidColor", json!({"color": "#ff0000"})).unwrap()["layer"].as_u64().unwrap()),
                };
                if first_shape { vec![sh, other] } else { vec![other, sh] }
            });
            entries(&app(s), false);
        }
    }
}

/// (b, continued) Two shapes with a non-shape among them: greyed.
#[test]
fn two_shapes_with_a_non_shape_grey_the_entries() {
    for other in ["raster", "bg"] {
        let (s, _) = world(|s| {
            let a = shape(s, [10.0, 10.0, 30.0, 30.0]);
            let b = shape(s, [25.0, 25.0, 30.0, 30.0]);
            let other = if other == "raster" {
                LayerId(s.execute("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap())
            } else {
                s.active().unwrap().doc.layers[0].id
            };
            vec![a, b, other]
        });
        entries(&app(s), false);
    }
}

/// (c) Two adjacent shape layers: enabled, and the merge works as today.
#[test]
fn two_shape_layers_enable_and_merge() {
    let (s, _, _) = two_shapes();
    entries(&app(s), true);
    let (mut s, a, b) = two_shapes();
    merged(&mut s, a, b, "layer.combineShapes.unite");
}

/// (c) Three shape layers: enabled, and the merge works as today.
#[test]
fn three_shape_layers_enable_and_merge() {
    let (s, _) = world(|s| {
        let a = shape(s, [10.0, 10.0, 30.0, 30.0]);
        let b = shape(s, [20.0, 20.0, 30.0, 30.0]);
        let c = shape(s, [30.0, 30.0, 30.0, 30.0]);
        vec![a, b, c]
    });
    entries(&app(s), true);
    let (mut s, ids) = world(|s| {
        let a = shape(s, [10.0, 10.0, 30.0, 30.0]);
        let b = shape(s, [20.0, 20.0, 30.0, 30.0]);
        let c = shape(s, [30.0, 30.0, 30.0, 30.0]);
        vec![a, b, c]
    });
    merged(&mut s, ids[0], ids[2], "layer.combineShapes.unite");
}

/// (c) Non-adjacent shape layers (an unselected layer between them): enabled, and the merge
/// works as today.
#[test]
fn non_adjacent_shape_layers_enable_and_merge() {
    let (s, _) = world(|s| {
        let a = shape(s, [10.0, 10.0, 30.0, 30.0]);
        s.execute("layer.new.layer", json!({})).unwrap();
        let b = shape(s, [25.0, 25.0, 30.0, 30.0]);
        vec![a, b]
    });
    entries(&app(s), true);
    let (mut s, ids) = world(|s| {
        let a = shape(s, [10.0, 10.0, 30.0, 30.0]);
        s.execute("layer.new.layer", json!({})).unwrap();
        let b = shape(s, [25.0, 25.0, 30.0, 30.0]);
        vec![a, b]
    });
    merged(&mut s, ids[0], ids[1], "layer.combineShapes.unite");
}

/// (c) Shape layers in different parents (one at top level, one in a group): enabled, and the
/// merge works as today.
#[test]
fn shape_layers_in_different_parents_enable_and_merge() {
    let (s, _) = world(|s| {
        let g = LayerId(s.execute("layer.new.group", json!({})).unwrap()["layer"].as_u64().unwrap());
        let a = shape(s, [10.0, 10.0, 30.0, 30.0]);
        let b = shape(s, [25.0, 25.0, 30.0, 30.0]);
        s.execute("layer.moveTo", json!({"layer": b.0, "target": g.0, "position": "into"})).unwrap();
        vec![b, a]
    });
    entries(&app(s), true);
    let (mut s, ids) = world(|s| {
        let g = LayerId(s.execute("layer.new.group", json!({})).unwrap()["layer"].as_u64().unwrap());
        let a = shape(s, [10.0, 10.0, 30.0, 30.0]);
        let b = shape(s, [25.0, 25.0, 30.0, 30.0]);
        s.execute("layer.moveTo", json!({"layer": b.0, "target": g.0, "position": "into"})).unwrap();
        vec![b, a]
    });
    // b was created last, so it is the topmost of the two and the one the merge keeps.
    merged(&mut s, ids[1], ids[0], "layer.combineShapes.unite");
}

/// (c) Locked selected shape layers (Lock All, Lock Position): enabled, and the merge works
/// as today (#18452).
#[test]
fn locked_shape_layers_enable_and_merge() {
    let (s, _) = world(|s| {
        let a = shape(s, [10.0, 10.0, 30.0, 30.0]);
        let b = shape(s, [25.0, 25.0, 30.0, 30.0]);
        s.execute("layer.lockLayers", json!({"layer": a.0, "all": true})).unwrap();
        s.execute("layer.lockLayers", json!({"layer": b.0, "position": true})).unwrap();
        vec![a, b]
    });
    entries(&app(s), true);
    let (mut s, ids) = world(|s| {
        let a = shape(s, [10.0, 10.0, 30.0, 30.0]);
        let b = shape(s, [25.0, 25.0, 30.0, 30.0]);
        s.execute("layer.lockLayers", json!({"layer": a.0, "all": true})).unwrap();
        s.execute("layer.lockLayers", json!({"layer": b.0, "position": true})).unwrap();
        vec![a, b]
    });
    merged(&mut s, ids[0], ids[1], "layer.combineShapes.unite");
}

/// (c) A hidden selected shape layer: enabled, and the merge works as today.
#[test]
fn a_hidden_shape_layer_enables_and_merges() {
    let (s, _) = world(|s| {
        let a = shape(s, [10.0, 10.0, 30.0, 30.0]);
        let b = shape(s, [25.0, 25.0, 30.0, 30.0]);
        s.execute("layer.setProps", json!({"layer": a.0, "visible": false})).unwrap();
        vec![a, b]
    });
    entries(&app(s), true);
    let (mut s, ids) = world(|s| {
        let a = shape(s, [10.0, 10.0, 30.0, 30.0]);
        let b = shape(s, [25.0, 25.0, 30.0, 30.0]);
        s.execute("layer.setProps", json!({"layer": a.0, "visible": false})).unwrap();
        vec![a, b]
    });
    merged(&mut s, ids[0], ids[1], "layer.combineShapes.unite");
}

/// (d) An explicit `layer`/`subpath` keeps working, also in a greyed state.
#[test]
fn an_explicit_layer_or_subpath_still_works() {
    let (mut s, a, b) = two_shapes();
    s.execute("layer.select", json!({"layer": b})).unwrap();
    s.execute("shape.create", json!({"addTo": b, "rect": [50, 50, 10, 10]})).unwrap();
    // An explicit layer sets that layer's own components, with one layer selected.
    s.execute("layer.combineShapes.subtractFrontShape", json!({"layer": b})).unwrap();
    assert!(s.active().unwrap().doc.layer(a).is_some(), "the other layer is left alone");
    match &s.active().unwrap().doc.layer(b).unwrap().content {
        LayerContent::Shape(sh) => assert_eq!(sh.path.subpaths[1].op, PathOp::Subtract),
        _ => panic!("not a shape layer"),
    }
    // An explicit subpath narrows it further.
    s.execute("layer.combineShapes.intersectShapeAreas", json!({"layer": b, "subpath": 1})).unwrap();
    match &s.active().unwrap().doc.layer(b).unwrap().content {
        LayerContent::Shape(sh) => assert_eq!(sh.path.subpaths[1].op, PathOp::Intersect),
        _ => panic!("not a shape layer"),
    }
}

/// (e) A call without an explicit `layer`/`subpath` in a greyed state fails with a clear
/// error and adds no history state.
#[test]
fn a_call_in_a_greyed_state_fails_clearly() {
    // One shape layer.
    let (mut s, _) = world(|s| vec![shape(s, [10.0, 10.0, 30.0, 30.0])]);
    let before = (*s.active().unwrap().doc).clone();
    let history = s.active().unwrap().history.past_len();
    let e = s.execute("layer.combineShapes.unite", json!({})).unwrap_err();
    assert!(e.to_string().contains("two or more"), "{e}");
    assert_eq!(*s.active().unwrap().doc, before, "nothing changed");
    assert_eq!(s.active().unwrap().history.past_len(), history, "no history state");

    // A shape layer with a raster layer, the shape active.
    let (mut s, _) = world(|s| {
        let r = LayerId(s.execute("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap());
        let sh = shape(s, [10.0, 10.0, 30.0, 30.0]);
        vec![r, sh]
    });
    let before = (*s.active().unwrap().doc).clone();
    let history = s.active().unwrap().history.past_len();
    let e = s.execute("layer.combineShapes.unite", json!({})).unwrap_err();
    assert!(e.to_string().contains("shape layer"), "{e}");
    assert_eq!(*s.active().unwrap().doc, before, "nothing changed");
    assert_eq!(s.active().unwrap().history.past_len(), history, "no history state");
}
