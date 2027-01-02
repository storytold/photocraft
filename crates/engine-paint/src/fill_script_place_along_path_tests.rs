//! #17430: Edit › Fill › Pattern with the Place Along Path script lays the pattern tile along the selected path
//! (`path`: "work", "layer" or a saved path's name). On a straight path the tiles are centred on the line, the first on
//! the start point, a step of the tile's shorter side apart, the last ending where the path does, every other tile
//! mirrored top to bottom. Without a selected path the fill is refused and nothing changes.

use serde_json::{Value, json};

use crate::Session;

const RED: [u8; 3] = [255, 0, 0];
const BLUE: [u8; 3] = [0, 0, 255];
const GREEN: [u8; 3] = [0, 255, 0];

/// The document's size in pixels.
const W: i32 = 300;
const H: i32 = 120;

/// A W x H white document with an empty pixel layer on top (active) and the 40 x 30 probe pattern defined: left
/// half red, right half blue, the bottom-right 20 x 15 quarter green, so a turn and a mirror show. The saved path
/// "line" runs from (50,60) to (280,60).
fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 30, "background": "white"})).unwrap();
    for (rect, color) in [([0, 0, 20, 30], "#ff0000"), ([20, 0, 20, 15], "#0000ff"), ([20, 15, 20, 15], "#00ff00")] {
        s.execute("select.rect", json!({"x": rect[0], "y": rect[1], "width": rect[2], "height": rect[3]})).unwrap();
        s.execute("edit.fill", json!({"contents": "color", "color": color})).unwrap();
    }
    s.execute("edit.definePattern", json!({"name": "probe", "rect": [0, 0, 40, 30]})).unwrap();
    s.execute("file.new", json!({"width": W, "height": H, "background": "white"})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    set_path(&mut s, "line", json!([[50, 60], [280, 60]]));
    s
}

/// Saves an open path `name` through `knots`.
fn set_path(s: &mut Session, name: &str, knots: Value) {
    s.execute("path.set", json!({"name": name, "path": {"subpaths": [{"closed": false, "knots": knots}]}})).unwrap();
}

/// Place Along Path along "line" with both randomness values at 0 and `extra` values on top.
fn along(extra: Value) -> Value {
    let mut p = json!({"contents": "pattern", "pattern": "probe", "script": "placeAlongPath", "path": "line", "colorRandomness": 0, "brightnessRandomness": 0});
    for (k, v) in extra.as_object().into_iter().flatten() {
        p[k] = v.clone();
    }
    p
}

fn pixel(s: &Session, x: i32, y: i32) -> [f32; 4] {
    let st = s.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().rgba(x, y)
}

fn rgb8(px: [f32; 4]) -> [u8; 3] {
    [0, 1, 2].map(|c| (px[c] * 255.0).round() as u8)
}

/// The painted pixels' bounds, (x0, y0, x1, y1) exclusive, if any.
fn bounds(s: &Session) -> Option<(i32, i32, i32, i32)> {
    let mut b: Option<(i32, i32, i32, i32)> = None;
    for y in 0..H {
        for x in 0..W {
            if pixel(s, x, y)[3] > 0.0 {
                b = Some(b.map_or((x, y, x + 1, y + 1), |(x0, y0, x1, y1)| (x0.min(x), y0.min(y), x1.max(x + 1), y1.max(y + 1))));
            }
        }
    }
    b
}

/// The colour runs along row `y` between `from` and `to`.
fn runs(s: &Session, y: i32, from: i32, to: i32) -> Vec<(i32, [u8; 3])> {
    let mut out: Vec<(i32, [u8; 3])> = Vec::new();
    for x in from..to {
        let c = rgb8(pixel(s, x, y));
        if out.last().is_none_or(|(_, last)| *last != c) {
            out.push((x, c));
        }
    }
    out
}

fn undo_label(s: &Session) -> Option<String> {
    s.active().unwrap().history.undo_label().map(str::to_string)
}

#[test]
fn tiles_step_along_a_straight_path_from_its_start_to_its_end() {
    let mut s = session();
    let r = s.execute("edit.fill", along(json!({}))).unwrap();
    assert_eq!(r["script"], "placeAlongPath");
    // Centred on the line, the first tile on the start point, the last ending at the path's end.
    assert_eq!(bounds(&s), Some((30, 45, 280, 75)));
    // Each tile lies over the one before, 30 px on: 20 px of red, then the 10 px of the earlier tile left showing. The
    // first, third, ... are mirrored, so their upper half shows green where the pattern has blue.
    let top = runs(&s, 50, 30, 130);
    assert_eq!(top, vec![(30, RED), (50, GREEN), (60, RED), (80, BLUE), (90, RED), (110, GREEN), (120, RED)]);
    let bottom = runs(&s, 70, 30, 130);
    assert_eq!(bottom, vec![(30, RED), (50, BLUE), (60, RED), (80, GREEN), (90, RED), (110, BLUE), (120, RED)]);
    assert_eq!(undo_label(&s).as_deref(), Some("Fill"));
}

#[test]
fn alternate_patterns_off_leaves_every_tile_as_the_pattern() {
    let mut s = session();
    s.execute("edit.fill", along(json!({"alternatePatterns": false}))).unwrap();
    assert_eq!(runs(&s, 50, 30, 100), vec![(30, RED), (50, BLUE), (60, RED), (80, BLUE), (90, RED)]);
}

#[test]
fn a_selection_cuts_the_layout_without_moving_it() {
    let mut whole = session();
    whole.execute("edit.fill", along(json!({}))).unwrap();
    let mut part = session();
    part.execute("select.rect", json!({"x": 145, "y": 50, "width": 60, "height": 20})).unwrap();
    part.execute("edit.fill", along(json!({}))).unwrap();
    assert_eq!(bounds(&part), Some((145, 50, 205, 70)));
    for (x, y) in (50..70).flat_map(|y| (145..205).map(move |x| (x, y))) {
        assert_eq!(pixel(&part, x, y), pixel(&whole, x, y), "({x}, {y})");
    }
}

#[test]
fn tiles_turn_with_the_path_unless_rotation_is_skipped() {
    // Down the canvas: each tile turns a quarter, so it is 30 px wide across the path.
    let mut s = session();
    set_path(&mut s, "line", json!([[150, 10], [150, 110]]));
    s.execute("edit.fill", along(json!({}))).unwrap();
    let (x0, _, x1, _) = bounds(&s).unwrap();
    assert_eq!((x0, x1), (135, 165));
    // Upright tiles stay 40 px wide.
    let mut s = session();
    set_path(&mut s, "line", json!([[150, 10], [150, 110]]));
    s.execute("edit.fill", along(json!({"skipSymbolRotation": true, "angleFromPath": 45}))).unwrap();
    let (x0, _, x1, _) = bounds(&s).unwrap();
    assert_eq!((x0, x1), (130, 170));
}

#[test]
fn distance_spacing_and_scale_move_the_tiles() {
    let mut plain = session();
    plain.execute("edit.fill", along(json!({}))).unwrap();
    let plain = bounds(&plain).unwrap();
    // Distance lifts the tiles off the path, to the left of its direction (up for a path heading right).
    let mut s = session();
    s.execute("edit.fill", along(json!({"distanceFromPath": 50}))).unwrap();
    let lifted = bounds(&s).unwrap();
    assert!(lifted.1 < plain.1 && lifted.3 < plain.3, "{lifted:?} above {plain:?}");
    // More spacing leaves gaps between the tiles.
    let mut s = session();
    s.execute("edit.fill", along(json!({"spacing": 20}))).unwrap();
    assert!(pixel(&s, 72, 60)[3] == 0.0 && pixel(&s, 85, 60)[3] > 0.99, "a gap after the first tile");
    // A smaller scale makes smaller tiles.
    let mut s = session();
    s.execute("edit.fill", along(json!({"patternScale": 0.5}))).unwrap();
    let small = bounds(&s).unwrap();
    assert!(small.3 - small.1 < plain.3 - plain.1, "{small:?} lower than {plain:?}");
    // A growing scale progression makes later tiles taller.
    let mut s = session();
    s.execute("edit.fill", along(json!({"scaleProgression": 110}))).unwrap();
    let grown = bounds(&s).unwrap();
    assert!(grown.3 - grown.1 > plain.3 - plain.1, "{grown:?} taller than {plain:?}");
}

#[test]
fn adjust_spacing_to_fit_ignores_spacing_and_ends_at_the_path_end() {
    let mut fit = session();
    fit.execute("edit.fill", along(json!({"adjustSpacingToFit": true}))).unwrap();
    let mut wide = session();
    wide.execute("edit.fill", along(json!({"adjustSpacingToFit": true, "spacing": 37}))).unwrap();
    assert_eq!(runs(&fit, 50, 0, W), runs(&wide, 50, 0, W), "Spacing does not apply");
    // A path whose length leaves a remainder: the steps stretch so the last tile still ends at the path end.
    let mut s = session();
    set_path(&mut s, "line", json!([[50, 60], [295, 60]]));
    s.execute("edit.fill", along(json!({"adjustSpacingToFit": true}))).unwrap();
    assert_eq!(bounds(&s).map(|b| (b.0, b.2)), Some((30, 295)));
    let mut s = session();
    set_path(&mut s, "line", json!([[50, 60], [295, 60]]));
    s.execute("edit.fill", along(json!({}))).unwrap();
    assert!(bounds(&s).unwrap().2 < 295, "without it the last tile stops short");
}

#[test]
fn without_a_selected_path_nothing_is_filled() {
    let mut s = session();
    let before = undo_label(&s);
    let mut p = along(json!({}));
    p.as_object_mut().unwrap().remove("path");
    for p in [p, along(json!({"path": "no such path"})), along(json!({"path": "work"})), along(json!({"path": "layer"}))] {
        let err = s.execute("edit.fill", p.clone()).unwrap_err().to_string();
        assert!(err.contains("No path selected"), "{p}: {err}");
    }
    assert_eq!(undo_label(&s), before, "no history state");
    assert_eq!(bounds(&s), None, "no pixels");
}

#[test]
fn the_work_path_and_the_layer_path_can_be_followed() {
    let mut s = session();
    s.execute("path.set", json!({"name": "work", "path": {"subpaths": [{"closed": false, "knots": [[50, 100], [200, 100]]}]}})).unwrap();
    s.execute("edit.fill", along(json!({"path": "work"}))).unwrap();
    assert_eq!(bounds(&s).map(|b| (b.1, b.3)), Some((85, 115)));
}

#[test]
fn a_path_that_is_no_name_is_an_error() {
    let mut s = session();
    let err = s.execute("edit.fill", along(json!({"path": 3}))).unwrap_err().to_string();
    assert!(err.contains("must be a path name"), "{err}");
}

#[test]
fn never_panics_on_odd_paths_or_values() {
    let paths = [
        json!([[150, 60]]),
        json!([[150, 60], [150, 60]]),
        json!([[150, 60], [150, 60], [200, 60]]),
        json!([[-1e12, 60], [1e12, 60]]),
        json!([[1e15, 1e15], [-1e15, -1e15]]),
        json!([[0, 0], [W, H], [0, H], [W, 0]]),
    ];
    let values = [
        json!({}),
        json!({"patternScale": 1e9, "spacing": -1e12, "scaleProgression": 1e9}),
        json!({"patternScale": 0, "scaleProgression": 0, "distanceFromPath": 1e12, "angleFromPath": -1e9}),
        json!({"adjustSpacingToFit": true, "colorRandomness": 1, "brightnessRandomness": 1, "seed": 7}),
    ];
    let mut s = session();
    for knots in &paths {
        for v in &values {
            set_path(&mut s, "line", knots.clone());
            s.execute("edit.fill", along(v.clone())).unwrap_or_else(|e| panic!("{knots} {v}: {e}"));
        }
    }
    // A closed curved path and an empty one.
    let mut s = session();
    let curve = json!({"subpaths": [{"closed": true, "knots": [
        {"anchor": [150, 20], "in": [100, 20], "out": [200, 20]},
        {"anchor": [150, 100], "in": [200, 100], "out": [100, 100]}
    ]}]});
    s.execute("path.set", json!({"name": "line", "path": curve})).unwrap();
    s.execute("edit.fill", along(json!({}))).unwrap();
    assert!(bounds(&s).is_some());
    s.execute("path.set", json!({"name": "line", "path": {"subpaths": []}})).unwrap();
    s.execute("edit.fill", along(json!({}))).unwrap();
}

#[test]
fn fit_lets_upright_tiles_end_at_the_path_end() {
    // Down the canvas an upright 40 x 30 tile reaches 15 px along the path, not half its width.
    let mut s = session();
    set_path(&mut s, "line", json!([[150, 10], [150, 115]]));
    s.execute("edit.fill", along(json!({"adjustSpacingToFit": true, "skipSymbolRotation": true}))).unwrap();
    assert_eq!(bounds(&s).map(|b| b.3), Some(115));
}

#[test]
fn a_path_starting_far_off_the_canvas_still_lays_its_tiles_on_it() {
    // 200,000 tiles before the canvas: the ones on it are laid as on a path starting at its left edge, every 30 px with
    // every other one mirrored.
    let mut near = session();
    set_path(&mut near, "line", json!([[0, 60], [300, 60]]));
    near.execute("edit.fill", along(json!({}))).unwrap();
    let mut far = session();
    set_path(&mut far, "line", json!([[-6_000_000, 60], [300, 60]]));
    far.execute("edit.fill", along(json!({}))).unwrap();
    assert!(bounds(&near).is_some());
    for y in [50, 70] {
        assert_eq!(runs(&far, y, 0, W), runs(&near, y, 0, W), "row {y}");
    }
}

#[test]
fn a_path_needing_too_many_tiles_on_the_canvas_is_refused() {
    // Up and down the canvas 1000 times with the smallest tile a pixel apart: far more tiles than one fill lays.
    let mut s = session();
    let knots: Vec<Value> = (0..1000).map(|i| json!([f64::from(i) * 0.3, if i % 2 == 0 { 0 } else { H }])).collect();
    set_path(&mut s, "line", Value::Array(knots));
    let before = undo_label(&s);
    let err = s.execute("edit.fill", along(json!({"patternScale": 0.1, "spacing": -50}))).unwrap_err().to_string();
    assert!(err.contains("tiles"), "{err}");
    assert_eq!(undo_label(&s), before, "no history state");
    assert_eq!(bounds(&s), None, "nothing painted rather than part of the path");
}
