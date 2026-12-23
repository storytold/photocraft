//! #12313: area type (text typed into a closed path or shape) has a Type Path, as type on a path
//! does (#9114): Direct Selection's `path.*` commands with `"name": "layer"` reshape it and the
//! text wraps again inside the new shape.

use photocraft_doc::text::TextShape;
use photocraft_doc::vector::{Path, Subpath};
use photocraft_doc::{LayerContent, LayerId, TextLayer};
use photocraft_engine::Session;
use serde_json::json;

const WORDS: &str = "Well, that went better than expected. Now where did the cat hide the keys? Under the mat, as always.";

/// The work path area type is made from: a 200 x 150 rectangle at (50, 50), corners clockwise from
/// the top left.
const RECT: [(f64, f64); 4] = [(50.0, 50.0), (250.0, 50.0), (250.0, 200.0), (50.0, 200.0)];

/// A document with area type filling [`RECT`], and the type layer's id.
fn area_type() -> (Session, LayerId) {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 400, "height": 300, "depth": 8, "background": "white"})).unwrap();
    let r = s.execute("type.create", json!({"x": 100, "y": 100, "text": WORDS, "size": 14, "color": "#000000"})).unwrap();
    let id = LayerId(r["layer"].as_u64().unwrap());
    s.edit("path", |doc, _| {
        doc.work_path = Some(Path::new(vec![Subpath::polygon(&RECT)]));
        Ok(())
    })
    .unwrap();
    s.execute("type.fillPath", json!({})).unwrap();
    (s, id)
}

fn text(s: &Session, id: LayerId) -> &TextLayer {
    match &s.active().unwrap().doc.layer(id).unwrap().content {
        LayerContent::Text(t) => t,
        c => panic!("not text: {}", c.kind_name()),
    }
}

fn ink(s: &Session, id: LayerId) -> photocraft_geom::Rect {
    s.active().unwrap().doc.layer(id).unwrap().surface().unwrap().content_bounds()
}

fn steps(s: &Session) -> usize {
    s.active().unwrap().history.entries().len()
}

/// Narrowing area type's path with Direct Selection's anchor move rewraps the text inside the
/// narrower shape, in one undo step, and leaves the work path it was made from alone.
#[test]
fn moving_anchors_of_area_type_rewraps_the_text_inside_the_new_shape() {
    let (mut s, id) = area_type();
    // The Type Path is listed and sits where the work path was, in document space.
    let listed = s.execute("path.list", json!({})).unwrap();
    assert_eq!(listed["typePath"]["kind"], "typePath", "{listed}");
    let path = photocraft_engine::type_extra_cmds::type_path(text(&s, id)).expect("area type has a Type Path");
    let corners: Vec<(f64, f64)> = path.subpaths[0].knots.iter().map(|k| (k.anchor.x, k.anchor.y)).collect();
    assert!(corners.iter().zip(RECT).all(|(a, b)| (a.0 - b.0).abs() < 1e-6 && (a.1 - b.1).abs() < 1e-6), "{corners:?}");
    let before = ink(&s, id);
    assert!(before.x1 > 160, "the text runs past where the right edge moves to: {before:?}");
    let n = steps(&s);
    // Pull the right edge in by 100 px: both right corners move left.
    let r = s.execute("path.moveAnchors", json!({"name": "layer", "layer": id.0, "anchors": [[0, 1], [0, 2]], "move": [-100, 0]})).unwrap();
    assert_eq!(r["name"], "layer");
    assert_eq!(steps(&s), n + 1, "one history step");
    assert!(matches!(text(&s, id).shape, TextShape::Area { .. }), "still area type");
    let after = ink(&s, id);
    assert!(after.x1 <= 152 && after.x0 >= 49, "the text wraps inside the narrower shape: {before:?} -> {after:?}");
    let work = s.active().unwrap().doc.work_path.as_ref().unwrap().subpaths[0].knots[1].anchor;
    assert_eq!((work.x, work.y), RECT[1], "the work path stays");
    assert!(s.undo());
    assert_eq!(ink(&s, id), before, "Undo puts the shape and the text back");
}

/// An edit that leaves area type nothing to wrap inside is refused and changes nothing.
#[test]
fn an_edit_that_flattens_area_type_is_refused() {
    let (mut s, id) = area_type();
    let (before, shape, n) = (ink(&s, id), text(&s, id).shape.clone(), steps(&s));
    // Drag the top corners onto the bottom edge: the path has no height left.
    assert!(s.execute("path.moveAnchors", json!({"name": "layer", "layer": id.0, "anchors": [[0, 0], [0, 1]], "move": [0, 150]})).is_err());
    assert_eq!(text(&s, id).shape, shape);
    assert_eq!(ink(&s, id), before);
    assert_eq!(steps(&s), n, "no history step");
}

/// A path folded back on itself still reaches as far as before, but encloses nothing.
#[test]
fn an_edit_that_folds_area_type_shut_is_refused() {
    let (mut s, id) = area_type();
    let (before, shape, n) = (ink(&s, id), text(&s, id).shape.clone(), steps(&s));
    // Drag the top left corner onto the opposite one.
    let e = s.execute("path.moveAnchors", json!({"name": "layer", "layer": id.0, "anchors": [[0, 0]], "move": [200, 150]})).unwrap_err();
    assert!(e.to_string().contains("encloses an area"), "{e}");
    assert_eq!(text(&s, id).shape, shape);
    assert_eq!(ink(&s, id), before);
    assert_eq!(steps(&s), n, "no history step");
}

/// The refusal for a point beyond the coordinate limit names that cause, not a missing area.
#[test]
fn an_edit_beyond_the_coordinate_limit_says_so() {
    let (s, id) = area_type();
    let mut t = text(&s, id).clone();
    let path = Path::new(vec![Subpath::polygon(&[(50.0, 50.0), (2e7, 50.0), (250.0, 200.0)])]);
    t.transform = Default::default();
    let e = photocraft_engine::type_extra_cmds::set_type_path(&mut t, &path).unwrap_err();
    assert!(e.to_string().contains("largest coordinate"), "{e}");
    assert!(!e.to_string().contains("encloses"), "{e}");
}
