//! #29287 moved the pattern case of `edit.fill` and its script helpers into the engine core, where `path.fill`
//! shares them. Edit › Fill is unchanged by that: its replies, the exact text of its refusals and the pixels of a plain
//! and a scripted pattern are pinned here (the test passes before the move too).

use serde_json::{Value, json};

use crate::Session;

const RED: [u8; 4] = [255, 0, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];

/// A 200 x 120 document with an empty pixel layer and the 40 x 30 pattern "probe": left half red, right half blue.
fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 30, "background": "white"})).unwrap();
    for (x, color) in [(0, "#ff0000"), (20, "#0000ff")] {
        s.execute("select.rect", json!({"x": x, "y": 0, "width": 20, "height": 30})).unwrap();
        s.execute("edit.fill", json!({"contents": "color", "color": color})).unwrap();
    }
    s.execute("edit.definePattern", json!({"name": "probe", "rect": [0, 0, 40, 30]})).unwrap();
    s.execute("file.new", json!({"width": 200, "height": 120, "background": "white"})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s
}

fn pattern(extra: Value) -> Value {
    let mut p = json!({"contents": "pattern", "pattern": "probe"});
    for (k, v) in extra.as_object().into_iter().flatten() {
        p[k] = v.clone();
    }
    p
}

fn pixel(s: &Session, x: i32, y: i32) -> [u8; 4] {
    let st = s.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().rgba(x, y).map(|v| (v * 255.0).round() as u8)
}

#[test]
fn a_plain_pattern_fills_from_the_canvas_origin_and_names_its_pattern() {
    let mut s = session();
    s.execute("select.rect", json!({"x": 50, "y": 40, "width": 100, "height": 60})).unwrap();
    let reply = s.execute("edit.fill", pattern(json!({"phase": [7, 9]}))).unwrap();
    assert_eq!(reply["contents"], "pattern");
    assert!(reply["pattern"].is_string(), "{reply}");
    assert!(reply.get("script").is_none(), "{reply}");
    for (x, y, want) in [(50, 40, RED), (59, 99, RED), (60, 40, BLUE), (79, 70, BLUE), (80, 70, RED), (149, 99, BLUE), (49, 40, [0; 4]), (150, 60, [0; 4])] {
        assert_eq!(pixel(&s, x, y), want, "at {x},{y}");
    }
    assert_eq!(s.active().unwrap().history.undo_label(), Some("Fill"));
}

#[test]
fn a_script_fills_over_the_selection_and_names_itself() {
    let mut s = session();
    s.execute("select.rect", json!({"x": 40, "y": 30, "width": 120, "height": 60})).unwrap();
    let reply = s.execute("edit.fill", pattern(json!({"script": "BrickFill", "colorRandomness": 0, "brightnessRandomness": 0}))).unwrap();
    assert_eq!((&reply["contents"], &reply["script"]), (&json!("pattern"), &json!("brickFill")));
    // The rows count from the canvas origin: y 33 is in the second row, shifted by half a tile, y 63 in the third.
    for (x, y, want) in [(45, 33, BLUE), (65, 33, RED), (85, 33, BLUE), (45, 63, RED), (65, 63, BLUE), (39, 33, [0; 4]), (45, 90, [0; 4])] {
        assert_eq!(pixel(&s, x, y), want, "at {x},{y}");
    }
}

#[test]
fn the_refusals_keep_their_text() {
    let cases = [
        (
            pattern(json!({"script": "noSuchScript"})),
            "invalid parameters for `edit.fill`: unknown script `noSuchScript` (brickFill|crossWeave|placeAlongPath|randomFill|spiral|symmetryFill)",
        ),
        (pattern(json!({"script": 3})), "invalid parameters for `edit.fill`: `script` must be a script name, not 3"),
        (
            pattern(json!({"script": "brickFill", "offsetBetweenRows": "half"})),
            "invalid parameters for `edit.fill`: `offsetBetweenRows` must be a number -100..100, not \"half\"",
        ),
        (pattern(json!({"script": "spiral", "keepUpright": 1})), "invalid parameters for `edit.fill`: `keepUpright` must be true or false, not 1"),
        (pattern(json!({"script": "brickFill", "seed": -1})), "invalid parameters for `edit.fill`: `seed` must be a whole number, not -1"),
        (pattern(json!({"script": "placeAlongPath"})), "No path selected. Please select at least one path"),
        (pattern(json!({"script": "placeAlongPath", "path": 4})), "invalid parameters for `edit.fill`: `path` must be a path name, not 4"),
        (pattern(json!({"script": "placeAlongPath", "path": "none"})), "No path selected. Please select at least one path"),
        (pattern(json!({"script": "randomFill", "path": "none"})), "invalid parameters for `edit.fill`: no path named `none`"),
        (pattern(json!({"script": "randomFill", "path": 4})), "invalid parameters for `edit.fill`: `path` must be a path name, not 4"),
    ];
    for (params, text) in cases {
        let mut s = session();
        let error = s.execute("edit.fill", params.clone()).unwrap_err().to_string();
        assert!(error.ends_with(text), "{params}: {error}");
        assert_eq!(pixel(&s, 5, 5), [0; 4], "{params}: nothing was filled");
    }
}

#[test]
fn a_pattern_of_another_colour_mode_is_refused_in_an_indexed_document() {
    let mut s = session();
    s.execute("layer.flattenImage", json!({})).unwrap();
    s.execute("image.mode.indexedColor", json!({})).unwrap();
    let error = s.execute("edit.fill", pattern(json!({}))).unwrap_err().to_string();
    assert_eq!(error, crate::fill_cmds::PATTERN_MODE_REFUSAL);
    assert_eq!(error, "Fill can't use this pattern: it was made in another color mode than this image.");
}
