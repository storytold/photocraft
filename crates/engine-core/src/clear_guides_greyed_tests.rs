//! #31240: the commands that clear guides are greyed in a document without any. Run directly there, by a script or a
//! recorded action, they still pass.

use serde_json::json;

use crate::Session;

const CLEARING: [&str; 3] = ["view.clearGuides", "view.clearCanvasGuides", "view.clearSelectedArtboardGuides"];

/// A document with an artboard, selected, in its left half.
fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 200, "height": 100})).unwrap();
    s.execute("layer.new.artboard", json!({"rect": [0, 0, 100, 100]})).unwrap();
    s
}

fn guide(s: &mut Session, x: i32) {
    s.execute("view.newGuide", json!({"orientation": "vertical", "position": x})).unwrap();
}

fn enabled(s: &Session) -> [bool; 3] {
    CLEARING.map(|id| s.is_enabled(id))
}

#[test]
fn they_are_greyed_until_there_is_a_guide() {
    let mut s = session();
    assert_eq!(enabled(&s), [false; 3]);
    for id in CLEARING {
        assert!(s.disabled_reason(id).is_some_and(|why| why.contains("guide")), "{id}: {:?}", s.disabled_reason(id));
    }
    guide(&mut s, 150);
    assert_eq!(enabled(&s)[..2], [true; 2], "with a canvas guide");
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(enabled(&s), [false; 3], "after Undo of the guide");
    guide(&mut s, 50);
    assert!(s.is_enabled("view.clearSelectedArtboardGuides"), "with a guide on the artboard");
    s.execute("view.clearGuides", json!({})).unwrap();
    assert_eq!(enabled(&s), [false; 3], "after Clear Guides");
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(enabled(&s), [true; 3], "after its Undo");
}

#[test]
fn precheck_agrees_with_a_direct_run_without_guides() {
    for id in CLEARING {
        for params in [json!({}), serde_json::Value::Null] {
            let mut s = session();
            s.precheck(id, &params).unwrap_or_else(|e| panic!("{id} {params}: {e}"));
        }
    }
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 200, "height": 100})).unwrap();
    assert!(s.precheck(CLEARING[2], &serde_json::Value::Null).is_err(), "without an artboard");
}

#[test]
fn a_direct_run_without_guides_passes() {
    for id in CLEARING {
        for params in [json!({}), serde_json::Value::Null] {
            let mut s = session();
            s.execute(id, params).unwrap_or_else(|e| panic!("{id}: {e}"));
            assert!(s.active().unwrap().doc.guides.vertical.is_empty());
        }
    }
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 200, "height": 100})).unwrap();
    let why = s.disabled_reason_with(CLEARING[2], &json!({})).unwrap_or_default();
    assert!(why.contains("artboard") && s.execute(CLEARING[2], json!({})).is_err(), "without an artboard: {why}");
}
