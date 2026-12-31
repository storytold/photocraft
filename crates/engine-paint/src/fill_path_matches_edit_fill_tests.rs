//! #29287, #29213: Fill Path's Pattern and Content-Aware paint what Edit › Fill paints, limited to the path. With a
//! hard-edged path, every pixel inside both the path and the selection is the pixel `edit.fill` gives it with the
//! same values, and every other pixel stays.

use serde_json::{Value, json};

use crate::Session;

const SIZE: (i32, i32) = (200, 120);
/// The Work Path's rectangle.
const PATH: [i32; 4] = [50, 20, 150, 100];
/// A selection that reaches outside the path on two sides.
const SELECTION: [i32; 4] = [30, 40, 130, 110];

/// A 200 x 120 layer with the 40 x 30 pattern "probe" (left half red, right half blue) defined: opaque green left
/// of x = 100, empty right of it. The Work Path is [`PATH`] and the saved path "line" crosses it.
fn session(selected: bool, convert: &[&str]) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 30, "background": "white"})).unwrap();
    for (x, color) in [(0, "#ff0000"), (20, "#0000ff")] {
        s.execute("select.rect", json!({"x": x, "y": 0, "width": 20, "height": 30})).unwrap();
        s.execute("edit.fill", json!({"contents": "color", "color": color})).unwrap();
    }
    s.execute("edit.definePattern", json!({"name": "probe", "rect": [0, 0, 40, 30]})).unwrap();
    s.execute("file.new", json!({"width": SIZE.0, "height": SIZE.1, "background": "transparent"})).unwrap();
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 100, "height": SIZE.1})).unwrap();
    s.execute("edit.fill", json!({"contents": "color", "color": "#00c040"})).unwrap();
    s.execute("select.deselect", json!({})).unwrap();
    for command in convert {
        s.execute(command, json!({})).unwrap_or_else(|e| panic!("{command}: {e}"));
    }
    let [x0, y0, x1, y1] = PATH;
    let knots = json!([[x0, y0], [x1, y0], [x1, y1], [x0, y1]]);
    s.execute("path.set", json!({"name": "work", "path": {"subpaths": [{"closed": true, "knots": knots}]}})).unwrap();
    s.execute("path.set", json!({"name": "line", "path": {"subpaths": [{"closed": false, "knots": [[10, 60], [190, 60]]}]}})).unwrap();
    if selected {
        let [x0, y0, x1, y1] = SELECTION;
        s.execute("select.rect", json!({"x": x0, "y": y0, "width": x1 - x0, "height": y1 - y0})).unwrap();
    }
    s
}

fn image(s: &Session) -> Vec<[u8; 4]> {
    let st = s.active().unwrap();
    let surface = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap();
    (0..SIZE.1).flat_map(|y| (0..SIZE.0).map(move |x| (x, y))).map(|(x, y)| surface.rgba(x, y).map(|v| (v * 255.0).round() as u8)).collect()
}

fn inside([x0, y0, x1, y1]: [i32; 4], x: i32, y: i32) -> bool {
    (x0..x1).contains(&x) && (y0..y1).contains(&y)
}

/// Fills with `contents` through both commands and compares, with and without a selection.
fn assert_same_inside_the_path(contents: Value, needs_selection: bool) {
    assert_same_in(&[], contents, needs_selection);
}

/// [`assert_same_inside_the_path`] in a document converted by the commands `convert`.
fn assert_same_in(convert: &[&str], contents: Value, needs_selection: bool) {
    for selected in [true, false] {
        if needs_selection && !selected {
            continue;
        }
        let mut edit = session(selected, convert);
        let before = image(&edit);
        edit.execute("edit.fill", contents.clone()).unwrap();
        let mut path = session(selected, convert);
        let mut params = contents.clone();
        params["antiAlias"] = json!(false);
        path.execute("path.fill", params).unwrap();
        let (filled, in_path) = (image(&edit), image(&path));
        let mut changed = 0;
        for y in 0..SIZE.1 {
            for x in 0..SIZE.0 {
                let i = (y * SIZE.0 + x) as usize;
                let painted = inside(PATH, x, y) && (!selected || inside(SELECTION, x, y));
                let want = if painted { filled[i] } else { before[i] };
                assert_eq!(in_path[i], want, "{convert:?} {contents}, selection {selected}: at {x},{y}");
                changed += usize::from(painted && in_path[i] != before[i]);
            }
        }
        assert!(changed > 500, "{convert:?} {contents}, selection {selected}: the fill shows ({changed} pixels)");
        assert_eq!(path.active().unwrap().history.undo_label(), Some("Fill Path"));
    }
}

#[test]
fn a_plain_pattern_is_edit_fills_inside_the_path() {
    assert_same_inside_the_path(json!({"contents": "pattern", "pattern": "probe"}), false);
    assert_same_inside_the_path(json!({"contents": "pattern", "pattern": "probe", "scale": 50, "angle": 30, "opacity": 60, "mode": "multiply"}), false);
    assert_same_inside_the_path(json!({"contents": "pattern", "pattern": "probe", "preserveTransparency": true}), false);
}

#[test]
fn every_script_is_edit_fills_inside_the_path() {
    let exact = json!({"colorRandomness": 0, "brightnessRandomness": 0});
    for (script, extra) in [
        ("brickFill", json!({})),
        ("brickFill", json!({"offsetBetweenRows": 25, "spacing": 4, "patternRotateAngle": 20, "seed": 7, "colorRandomness": 0.4})),
        ("crossWeave", json!({})),
        ("spiral", json!({})),
        ("symmetryFill", json!({})),
        ("randomFill", json!({})),
        ("randomFill", json!({"path": "line"})),
        ("placeAlongPath", json!({"path": "line"})),
    ] {
        let mut params = json!({"contents": "pattern", "pattern": "probe", "script": script});
        for (k, v) in exact.as_object().into_iter().chain(extra.as_object()).flatten() {
            params[k] = v.clone();
        }
        assert_same_inside_the_path(params, false);
    }
}

#[test]
fn content_aware_is_edit_fills_inside_the_path() {
    assert_same_inside_the_path(json!({"contents": "contentAware"}), true);
    assert_same_inside_the_path(json!({"contents": "contentAware", "colorAdaptation": false, "opacity": 70}), true);
}

/// Bit depth and colour mode are the document's: the same holds at 16 and 32 bits and in Grayscale, CMYK and Lab.
#[test]
fn the_same_holds_in_other_depths_and_colour_modes() {
    let brick = json!({"contents": "pattern", "pattern": "probe", "script": "brickFill", "colorRandomness": 0, "brightnessRandomness": 0});
    for convert in [&["image.mode.bits16"][..], &["image.mode.bits32"], &["image.mode.grayscale"], &["image.mode.cmyk"], &["image.mode.lab"]] {
        assert_same_in(convert, json!({"contents": "pattern", "pattern": "probe"}), false);
        assert_same_in(convert, brick.clone(), false);
        assert_same_in(convert, json!({"contents": "contentAware"}), true);
    }
}
