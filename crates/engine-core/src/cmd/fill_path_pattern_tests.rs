//! #29287: Fill Path's Pattern, plain or laid out by a pattern script. The pattern changes only pixels inside the
//! path (and inside the selection), with the opacity, feather and Anti-alias of a colour, as one "Fill Path" state.

use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::Session;

const RED: [u8; 4] = [255, 0, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];
const EMPTY: [u8; 4] = [0; 4];

/// Paints `rects` (x0, y0, x1, y1, straight RGBA) into the active layer.
fn paint(s: &mut Session, rects: &[([i32; 4], [f32; 4])]) {
    s.edit("pixels", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let format = surface.format();
        for ([x0, y0, x1, y1], rgba) in rects {
            surface.fill_rect(Rect::new(*x0, *y0, *x1, *y1), &photocraft_raster::from_rgba(&format, *rgba));
        }
        Ok(())
    })
    .unwrap();
}

/// The issue's test document, with the 40 x 30 pattern "probe" defined: its left half red, its right half blue.
/// 400 x 300, transparent: opaque red at 0,0-200,150, blue (0,128,255) at 50 % at 200,0-400,150, the lower half
/// empty. The Work Path has two rectangles, 100,50-300,250 and 320,20-380,80.
fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 30, "background": "transparent"})).unwrap();
    paint(&mut s, &[([0, 0, 20, 30], [1.0, 0.0, 0.0, 1.0]), ([20, 0, 40, 30], [0.0, 0.0, 1.0, 1.0])]);
    s.execute("edit.definePattern", json!({"name": "probe", "rect": [0, 0, 40, 30]})).unwrap();
    s.execute("file.new", json!({"width": 400, "height": 300, "background": "transparent"})).unwrap();
    paint(&mut s, &[([0, 0, 200, 150], [1.0, 0.0, 0.0, 1.0]), ([200, 0, 400, 150], [0.0, 128.0 / 255.0, 1.0, 0.5])]);
    let rect = |x0: i32, y0: i32, x1: i32, y1: i32| json!({"closed": true, "knots": [[x0, y0], [x1, y0], [x1, y1], [x0, y1]]});
    s.execute("path.set", json!({"name": "work", "path": {"subpaths": [rect(100, 50, 300, 250), rect(320, 20, 380, 80)]}})).unwrap();
    s
}

/// A hard-edged pattern fill with `extra` on top.
fn pattern(extra: Value) -> Value {
    let mut p = json!({"contents": "pattern", "pattern": "probe", "antiAlias": false});
    for (k, v) in extra.as_object().into_iter().flatten() {
        p[k] = v.clone();
    }
    p
}

/// A hard-edged Brick Fill without its randomness, with `extra` on top.
fn brick(extra: Value) -> Value {
    let mut p = pattern(json!({"script": "brickFill", "colorRandomness": 0, "brightnessRandomness": 0}));
    for (k, v) in extra.as_object().into_iter().flatten() {
        p[k] = v.clone();
    }
    p
}

fn pixel(s: &Session, x: i32, y: i32) -> [u8; 4] {
    let st = s.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().rgba(x, y).map(|v| (v * 255.0).round() as u8)
}

/// Every pixel of the layer.
fn image(s: &Session) -> Vec<[u8; 4]> {
    (0..300).flat_map(|y| (0..400).map(move |x| (x, y))).map(|(x, y)| pixel(s, x, y)).collect()
}

fn in_path(x: i32, y: i32) -> bool {
    ((100..300).contains(&x) && (50..250).contains(&y)) || ((320..380).contains(&x) && (20..80).contains(&y))
}

/// The probe's colour at a canvas position, tiled from the canvas origin.
fn tile_at(x: i32, _y: i32) -> [u8; 4] {
    if x.rem_euclid(40) < 20 { RED } else { BLUE }
}

fn steps(s: &Session) -> Vec<String> {
    s.active().unwrap().history.entries().to_vec()
}

#[test]
fn a_pattern_fills_the_path_from_the_canvas_origin_and_nothing_else() {
    let mut s = session();
    let (before, history) = (image(&s), steps(&s));
    s.execute("path.fill", pattern(json!({}))).unwrap();
    let after = image(&s);
    for y in 0..300 {
        for x in 0..400 {
            let i = (y * 400 + x) as usize;
            let want = if in_path(x, y) { tile_at(x, y) } else { before[i] };
            assert_eq!(after[i], want, "at {x},{y}");
        }
    }
    let now = steps(&s);
    assert_eq!(now.len(), history.len() + 1, "one history state");
    assert_eq!(now.last().map(String::as_str), Some("Fill Path"));
}

#[test]
fn a_selection_limits_the_pattern_too() {
    let mut s = session();
    s.execute("select.rect", json!({"x": 120, "y": 60, "width": 160, "height": 180})).unwrap();
    let before = image(&s);
    s.execute("path.fill", pattern(json!({}))).unwrap();
    let after = image(&s);
    for y in 0..300 {
        for x in 0..400 {
            let i = (y * 400 + x) as usize;
            let selected = (120..280).contains(&x) && (60..240).contains(&y);
            let want = if selected && in_path(x, y) { tile_at(x, y) } else { before[i] };
            assert_eq!(after[i], want, "at {x},{y}");
        }
    }
}

/// Opacity, Feather Radius and Anti-alias give a pattern the coverage they give a colour: on the empty lower half
/// the alpha of both fills is the same everywhere.
#[test]
fn opacity_feather_and_anti_alias_apply_as_for_a_colour() {
    let lower = |s: &Session| (150..300).flat_map(|y| (0..400).map(move |x| pixel(s, x, y)[3])).collect::<Vec<_>>();
    for options in [json!({"opacity": 50}), json!({"feather": 5}), json!({"feather": 5, "opacity": 30, "antiAlias": true}), json!({"antiAlias": true})] {
        let mut colour = session();
        let mut params = json!({"contents": "black", "antiAlias": false});
        for (k, v) in options.as_object().unwrap() {
            params[k] = v.clone();
        }
        colour.execute("path.fill", params).unwrap();
        let mut patterned = session();
        patterned.execute("path.fill", pattern(options.clone())).unwrap();
        // The two blends round a level apart in places.
        let apart = lower(&patterned).iter().zip(lower(&colour)).map(|(a, b)| a.abs_diff(b)).max();
        assert!(apart <= Some(1), "{options}: {apart:?} levels apart");
        assert!(lower(&patterned).iter().any(|a| *a > 0), "{options}: something was filled");
    }
    let mut s = session();
    s.execute("path.fill", pattern(json!({"feather": 5}))).unwrap();
    assert!((1..255).contains(&pixel(&s, 97, 200)[3]), "the feather reaches past the path's edge: {:?}", pixel(&s, 97, 200));
    assert_eq!(pixel(&s, 80, 200), EMPTY, "and ends");
}

/// The measured case: Brick Fill with Feather Radius 5, Preserve Transparency on and Anti-alias off fills both
/// rectangles with soft edges, and the empty area inside the path stays empty.
#[test]
fn a_script_fills_only_inside_the_path_with_the_feather() {
    let mut s = session();
    let (before, history) = (image(&s), steps(&s));
    s.execute("path.fill", brick(json!({"feather": 5, "preserveTransparency": true}))).unwrap();
    let after = image(&s);
    for y in 0..300 {
        for x in 0..400 {
            let i = (y * 400 + x) as usize;
            assert_eq!(after[i][3], before[i][3], "alpha is kept at {x},{y}");
            // The feather's kernel ends within 16 px of the path.
            let near = ((84..316).contains(&x) && (34..266).contains(&y)) || ((304..396).contains(&x) && (4..96).contains(&y));
            if !near {
                assert_eq!(after[i], before[i], "far from the path at {x},{y}");
            }
        }
    }
    assert_eq!(pixel(&s, 200, 200)[3], 0, "the empty area inside the path stays empty");
    let inside: Vec<[u8; 4]> = (60..140).flat_map(|y| (110..190).map(move |x| (x, y))).map(|(x, y)| pixel(&s, x, y)).collect();
    assert!(inside.contains(&RED) && inside.contains(&BLUE), "both halves of the tile show on the red area");
    let edge = pixel(&s, 100, 100);
    assert!(edge[2] > 0 || edge == RED, "{edge:?}");
    let soft = (90..110).map(|x| pixel(&s, x, 65)).any(|p| p[2] > 0 && p[2] < 255);
    assert!(soft, "the edge is soft: a blue tile fades into the red around the path");
    let now = steps(&s);
    assert_eq!(now.len(), history.len() + 1, "one history state");
    assert_eq!(now.last().map(String::as_str), Some("Fill Path"));
}

/// A script lays its tiles out as Edit › Fill would (over the canvas, or the selection's bounds), and the path
/// shows its part: the bricks differ from the plain repeat, and stay inside the path.
#[test]
fn a_script_lays_the_tiles_out_differently_from_the_plain_pattern() {
    let mut plain = session();
    plain.execute("path.fill", pattern(json!({}))).unwrap();
    let mut s = session();
    let before = image(&s);
    let reply = s.execute("path.fill", brick(json!({}))).unwrap();
    assert!(reply.is_null(), "{reply}");
    let (after, repeated) = (image(&s), image(&plain));
    let mut differs = 0;
    for y in 0..300 {
        for x in 0..400 {
            let i = (y * 400 + x) as usize;
            if in_path(x, y) {
                assert_eq!(after[i][3], 255, "filled at {x},{y}");
                differs += usize::from(after[i] != repeated[i]);
            } else {
                assert_eq!(after[i], before[i], "outside the path at {x},{y}");
            }
        }
    }
    assert!(differs > 1000, "rows of bricks are offset: {differs} pixels differ from the plain repeat");
    // The layout does not move with the path: a smaller path shows the same bricks where both paths cover.
    let mut small = session();
    let knots = json!([[140, 90], [260, 90], [260, 210], [140, 210]]);
    small.execute("path.set", json!({"name": "work", "path": {"subpaths": [{"closed": true, "knots": knots}]}})).unwrap();
    small.execute("path.fill", brick(json!({}))).unwrap();
    for (x, y) in [(140, 90), (200, 150), (259, 209), (171, 123)] {
        assert_eq!(pixel(&small, x, y), pixel(&s, x, y), "at {x},{y}");
    }
}

#[test]
fn an_unknown_pattern_or_script_is_refused_and_nothing_is_filled() {
    let cases = [
        (pattern(json!({"pattern": "no such pattern"})), "no such pattern"),
        (brick(json!({"script": "noSuchScript"})), "unknown script `noSuchScript`"),
        (brick(json!({"script": 7})), "`script` must be a script name"),
        (brick(json!({"offsetBetweenRows": "half"})), "`offsetBetweenRows` must be a number"),
        (brick(json!({"seed": -1})), "`seed` must be a whole number"),
        (pattern(json!({"script": "placeAlongPath"})), "No path selected"),
        (pattern(json!({"script": "randomFill", "path": "no such path"})), "no path named `no such path`"),
        (pattern(json!({"noSuchKey": 1})), "noSuchKey"),
    ];
    for (params, why) in cases {
        let mut s = session();
        let (before, history) = (image(&s), steps(&s));
        let error = s.execute("path.fill", params.clone()).unwrap_err().to_string();
        assert!(error.contains(why), "{params}: {error}");
        assert_eq!(image(&s), before, "{params}");
        assert_eq!(steps(&s), history, "{params}");
    }
    let mut s = session();
    let error = s.execute("path.fill", brick(json!({"script": "noSuchScript"}))).unwrap_err().to_string();
    assert!(error.contains("path.fill"), "the error names the command: {error}");
}

/// The scripts that keep to a path follow `path`, as in `edit.fill`, and are still limited to the filled path.
#[test]
fn a_path_script_follows_the_named_path_inside_the_filled_one() {
    let mut s = session();
    s.execute("path.set", json!({"name": "line", "path": {"subpaths": [{"closed": false, "knots": [[20, 200], [380, 200]]}]}})).unwrap();
    let before = image(&s);
    let params = pattern(json!({"script": "placeAlongPath", "path": "line", "colorRandomness": 0, "brightnessRandomness": 0}));
    s.execute("path.fill", params).unwrap();
    let after = image(&s);
    assert_ne!(pixel(&s, 200, 200), EMPTY, "tiles along the line, inside the path");
    assert_eq!(pixel(&s, 200, 240), EMPTY, "none away from the line");
    for y in 0..300 {
        for x in 0..400 {
            let i = (y * 400 + x) as usize;
            if !in_path(x, y) {
                assert_eq!(after[i], before[i], "outside the path at {x},{y}");
            }
        }
    }
}

/// Unchanged behaviour (passes without the change): a colour fills as before.
#[test]
fn a_colour_fills_as_before() {
    let mut s = session();
    s.execute("path.fill", json!({"color": "#33cc66", "antiAlias": false})).unwrap();
    assert_eq!(pixel(&s, 200, 200), [51, 204, 102, 255]);
    assert_eq!(pixel(&s, 350, 50), [51, 204, 102, 255]);
    assert_eq!(pixel(&s, 50, 50), RED);
    assert_eq!(pixel(&s, 50, 200), EMPTY);
    assert_eq!(steps(&s).last().map(String::as_str), Some("Fill Path"));
}
