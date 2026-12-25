//! #29262: in a Bitmap document `path.fill` keeps every pixel black or white, by Edit > Fill's rule (#17475): opacity is
//! an on/off threshold at 50 % (Dissolve keeps its odds) and the filled pixels are snapped to black below half grey and
//! to white from it. So soft edges, a feather, a partial opacity and a soft selection leave no grey, and a colour gives
//! what Edit > Fill gives (200,30,30 black, 140,140,140 white). Pixels the fill does not reach, and fills in other
//! document modes, are as before.

use serde_json::{Value, json};

use crate::Session;

const W: i32 = 120;
const H: i32 = 90;

/// A white `mode` document (Bitmap or Grayscale) with a saved path "Tri": a closed triangle whose slanted edges give
/// partly covered pixels, and a square "Box" in the top-left corner.
fn session(mode: &str) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": W, "height": H, "mode": mode, "background": "white"})).unwrap();
    let tri = json!({"closed": true, "knots": [[20.3, 15.6], [100.7, 30.2], [45.1, 80.9]]});
    s.execute("path.set", json!({"name": "Tri", "path": {"subpaths": [tri]}})).unwrap();
    let square = json!({"closed": true, "knots": [[0, 0], [12, 0], [12, 12], [0, 12]]});
    s.execute("path.set", json!({"name": "Box", "path": {"subpaths": [square]}})).unwrap();
    s
}

/// The first sample of every pixel of the active layer, row by row.
fn samples(s: &Session) -> Vec<f32> {
    let st = s.active().unwrap();
    let surface = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap();
    (0..H).flat_map(|y| (0..W).map(move |x| (x, y))).map(|(x, y)| surface.pixel(x, y)[0]).collect()
}

fn at(s: &Session, x: i32, y: i32) -> f32 {
    samples(s)[(y * W + x) as usize]
}

fn fill(s: &mut Session, params: Value) {
    s.execute("path.fill", params.clone()).unwrap_or_else(|e| panic!("{params}: {e}"));
}

/// Every pixel is black or white.
fn black_and_white(s: &Session, what: &str) {
    let grey: Vec<f32> = samples(s).into_iter().filter(|v| *v != 0.0 && *v != 1.0).collect();
    assert!(grey.is_empty(), "{what}: {} grey pixels, e.g. {:?}", grey.len(), &grey[..grey.len().min(5)]);
}

#[test]
fn soft_edges_a_feather_a_partial_opacity_and_a_soft_selection_leave_no_grey() {
    let cases = [
        ("anti-aliased", json!({"name": "Tri", "color": "#000000"})),
        ("aliased", json!({"name": "Tri", "color": "#000000", "antiAlias": false})),
        ("feathered", json!({"name": "Tri", "color": "#000000", "feather": 4})),
        ("60 % opacity", json!({"name": "Tri", "color": "#000000", "opacity": 60})),
        ("a mid colour", json!({"name": "Tri", "color": "#7f7f7f"})),
    ];
    for (what, params) in cases {
        let mut s = session("bitmap");
        fill(&mut s, params);
        black_and_white(&s, what);
        assert_eq!(at(&s, 50, 45), 0.0, "{what}: the inside is filled");
    }
    let mut s = session("bitmap");
    s.execute("select.rect", json!({"x": 30, "y": 20, "width": 60, "height": 50, "feather": 6})).unwrap();
    fill(&mut s, json!({"name": "Tri", "color": "#000000"}));
    black_and_white(&s, "soft selection");
    assert_eq!(at(&s, 50, 45), 0.0, "soft selection: the inside is filled");
}

#[test]
fn colours_snap_as_edit_fill_snaps_them() {
    let mut s = session("bitmap");
    fill(&mut s, json!({"name": "Tri", "color": "#c81e1e"}));
    assert_eq!(at(&s, 50, 45), 0.0, "200,30,30 gives black");
    fill(&mut s, json!({"name": "Tri", "color": "#8c8c8c"}));
    assert_eq!(at(&s, 50, 45), 1.0, "140,140,140 gives white");
    fill(&mut s, json!({"name": "Tri", "color": "#646464"}));
    assert_eq!(at(&s, 50, 45), 0.0, "100,100,100 gives black");
}

#[test]
fn opacity_is_an_on_off_threshold_at_half() {
    let mut s = session("bitmap");
    fill(&mut s, json!({"name": "Tri", "color": "#000000"}));
    fill(&mut s, json!({"name": "Tri", "color": "#ffffff", "opacity": 49}));
    assert_eq!(at(&s, 50, 45), 0.0, "white at 49 % over black changes nothing");
    fill(&mut s, json!({"name": "Tri", "color": "#ffffff", "opacity": 50}));
    assert_eq!(at(&s, 50, 45), 1.0, "white at 50 % gives white");
    black_and_white(&s, "after both");
}

#[test]
fn pixels_the_fill_does_not_reach_stay_as_they_were() {
    let mut s = session("bitmap");
    fill(&mut s, json!({"name": "Box", "color": "#000000"}));
    let before = samples(&s);
    fill(&mut s, json!({"name": "Tri", "color": "#000000", "feather": 2}));
    let after = samples(&s);
    for (x, y) in [(5, 5), (110, 85), (2, 80), (115, 5)] {
        let i = (y * W + x) as usize;
        assert_eq!(after[i], before[i], "({x}, {y}) is outside the fill");
    }
}

#[test]
fn other_modes_keep_their_greys() {
    let mut s = session("grayscale");
    fill(&mut s, json!({"name": "Tri", "color": "#7f7f7f"}));
    let mid = at(&s, 50, 45);
    assert!(mid > 0.4 && mid < 0.6, "a Grayscale fill keeps its grey: {mid}");
    let mut s = session("grayscale");
    fill(&mut s, json!({"name": "Tri", "color": "#000000", "opacity": 30}));
    let light = at(&s, 50, 45);
    assert!(light > 0.6 && light < 0.8, "a partial opacity still blends in Grayscale: {light}");
}

#[test]
fn dissolve_keeps_its_odds_per_pixel() {
    let mut s = session("bitmap");
    fill(&mut s, json!({"name": "Tri", "color": "#000000", "opacity": 30, "mode": "dissolve", "antiAlias": false}));
    black_and_white(&s, "dissolve");
    let inside: Vec<f32> = (40..60).flat_map(|y| (40..60).map(move |x| (x, y))).map(|(x, y)| at(&s, x, y)).collect();
    let black = inside.iter().filter(|v| **v == 0.0).count();
    assert!(black > 0 && black < inside.len() / 2, "about 30 % of the pixels are painted: {black} of {}", inside.len());
}
