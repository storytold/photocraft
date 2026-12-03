//! A Pattern fill layer made with a selection tiles from the document origin, not from the
//! selection's corner (#19912).

use photocraft_engine::Session;
use serde_json::json;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Quad {
    White,
    Red,
    Green,
    Blue,
    Black,
}

/// Defines a 20x20 tile whose quadrants are red / green (top) and blue / black (bottom), with a
/// white pixel at the tile's (0, 0), and returns its id.
fn quad_pattern(s: &mut Session) -> String {
    s.execute("file.new", json!({"width": 20, "height": 20, "mode": "rgb", "depth": 8, "background": "white"})).unwrap();
    for (x, y, colour) in [(0, 0, "#ff0000"), (10, 0, "#00ff00"), (0, 10, "#0000ff"), (10, 10, "#000000")] {
        s.execute("select.rect", json!({"x": x, "y": y, "width": 10, "height": 10})).unwrap();
        s.execute("edit.fill", json!({"contents": "color", "color": colour})).unwrap();
    }
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 1, "height": 1})).unwrap();
    s.execute("edit.fill", json!({"contents": "color", "color": "#ffffff"})).unwrap();
    s.execute("select.deselect", json!({})).unwrap();
    let r = s.execute("edit.definePattern", json!({"name": "quad 20"})).unwrap();
    r["pattern"].as_str().unwrap().to_string()
}

fn quad(s: &mut Session, x: i32, y: i32) -> Quad {
    let v = s.execute("document.pixel", json!({"x": x, "y": y})).unwrap();
    let c: Vec<f64> = v.as_array().unwrap().iter().map(|c| c.as_f64().unwrap()).collect();
    assert!(c[3] > 0.99, "({x}, {y}) is painted: {c:?}");
    let on = |i: usize| c[i] > 0.5;
    match (on(0), on(1), on(2)) {
        (true, true, true) => Quad::White,
        (true, false, false) => Quad::Red,
        (false, true, false) => Quad::Green,
        (false, false, true) => Quad::Blue,
        (false, false, false) => Quad::Black,
        _ => panic!("({x}, {y}) is none of the tile's colours: {c:?}"),
    }
}

/// A 300x200 transparent document with a Pattern fill layer of `pat`, made with `selection`
/// (x, y, width, height) active when given, and `extra` params.
fn fill_layer(s: &mut Session, pat: &str, selection: Option<(i32, i32, i32, i32)>, extra: serde_json::Value) {
    s.execute("file.new", json!({"width": 300, "height": 200, "mode": "rgb", "depth": 8, "background": "transparent"})).unwrap();
    if let Some((x, y, width, height)) = selection {
        s.execute("select.rect", json!({"x": x, "y": y, "width": width, "height": height})).unwrap();
    }
    let mut p = json!({"pattern": pat});
    p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    s.execute("layer.newFillLayer.pattern", p).unwrap();
}

#[test]
fn a_fill_layer_made_with_a_selection_tiles_from_the_document_origin() {
    let mut s = Session::new();
    let pat = quad_pattern(&mut s);
    fill_layer(&mut s, &pat, Some((150, 0, 150, 200)), json!({}));
    assert_eq!(quad(&mut s, 160, 10), Quad::Blue, "(160,10) is in the tile's bottom-left quadrant");
    assert_eq!(quad(&mut s, 160, 0), Quad::White, "a tile starts at (160,0)");
    assert_ne!(quad(&mut s, 150, 0), Quad::White, "no tile starts at the selection's corner");

    fill_layer(&mut s, &pat, Some((7, 3, 100, 100)), json!({}));
    assert_eq!(quad(&mut s, 20, 20), Quad::White, "a tile starts at (20,20)");
    assert_ne!(quad(&mut s, 7, 3), Quad::White, "no tile starts at the selection's corner");
    assert_eq!(quad(&mut s, 20, 30), Quad::Blue);
}

#[test]
fn the_phase_still_moves_the_origin_of_a_fill_layer_made_with_a_selection() {
    let mut s = Session::new();
    let pat = quad_pattern(&mut s);
    fill_layer(&mut s, &pat, None, json!({"phase": [5, 5]}));
    assert_eq!(quad(&mut s, 5, 5), Quad::White, "without a selection");
    fill_layer(&mut s, &pat, Some((150, 0, 150, 200)), json!({"phase": [5, 5]}));
    assert_eq!(quad(&mut s, 165, 5), Quad::White, "with a selection: origin (5,5) plus whole tiles");
    assert_eq!(quad(&mut s, 165, 15), Quad::Blue);
}

#[test]
fn a_fill_layer_made_without_a_selection_keeps_its_tiling() {
    let mut s = Session::new();
    let pat = quad_pattern(&mut s);
    fill_layer(&mut s, &pat, None, json!({}));
    assert_eq!(quad(&mut s, 0, 0), Quad::White);
    assert_eq!(quad(&mut s, 160, 0), Quad::White);
    assert_eq!(quad(&mut s, 160, 10), Quad::Blue);
    assert_eq!(quad(&mut s, 155, 15), Quad::Black);
}

#[test]
fn editing_the_phase_of_a_fill_layer_made_with_a_selection_measures_from_the_document_origin() {
    let mut s = Session::new();
    let pat = quad_pattern(&mut s);
    fill_layer(&mut s, &pat, Some((150, 0, 150, 200)), json!({"phase": [5, 5]}));
    // Snap to Origin puts a tile at the document origin, not at the selection's corner.
    let r = s.execute("layer.fill.pattern.set", json!({"phase": [0, 0]})).unwrap();
    assert_eq!(r["phase"], json!([0.0, 0.0]), "the phase is reported from the document origin");
    assert_eq!(quad(&mut s, 160, 0), Quad::White, "a tile starts at (160,0)");
    assert_ne!(quad(&mut s, 150, 0), Quad::White, "no tile starts at the selection's corner");
    // A phase given to the edit moves the origin as the same phase does when the layer is made.
    s.execute("layer.fill.pattern.set", json!({"phase": [5, 5]})).unwrap();
    assert_eq!(quad(&mut s, 165, 5), Quad::White);
    assert_eq!(quad(&mut s, 165, 15), Quad::Blue);
}
