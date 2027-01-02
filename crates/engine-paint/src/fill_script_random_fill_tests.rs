//! #17431: the Random Fill script of Edit › Fill › Pattern scatters the pattern tile at random places, sizes (between
//! the two scale factors, in either order) and, with Rotate pattern on, angles. Without a path the tiles spread over the
//! whole area (about 73 % covered at the factory values); with a selected path (`path`) they stay within Max distance
//! from path of it. Like every script it fills the active layer inside the selection with Fill's Mode and Opacity, as
//! one history state.

use photocraft_geom::Rect;
use photocraft_raster::Surface;
use serde_json::{Value, json};

use crate::Session;

/// The document size. The work grows with its pixels and with Density, so it is only a few tiles across.
const WIDTH: i32 = 120;
const HEIGHT: i32 = 80;

/// The probe tile: 20 x 15, left half red, right half blue, the bottom-right 10 x 7 green.
fn define_probe(s: &mut Session, mode: &str, depth: u32) {
    s.execute("file.new", json!({"width": 20, "height": 15, "mode": mode, "depth": depth, "background": "white"})).unwrap();
    for (rect, color) in [([0, 0, 10, 15], "#ff0000"), ([10, 0, 10, 8], "#0000ff"), ([10, 8, 10, 7], "#00ff00")] {
        s.execute("select.rect", json!({"x": rect[0], "y": rect[1], "width": rect[2], "height": rect[3]})).unwrap();
        s.execute("edit.fill", json!({"contents": "color", "color": color})).unwrap();
    }
    s.execute("edit.definePattern", json!({"name": "probe", "rect": [0, 0, 20, 15]})).unwrap();
}

/// A [`WIDTH`] x [`HEIGHT`] white document of `mode` / `depth` with an empty pixel layer on top (active), the probe defined and the
/// saved path "Line", an open straight segment from (10, 40) to (110, 40).
fn session_in(mode: &str, depth: u32) -> Session {
    let mut s = crate::session();
    define_probe(&mut s, mode, depth);
    s.execute("file.new", json!({"width": WIDTH, "height": HEIGHT, "mode": mode, "depth": depth, "background": "white"})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("path.set", json!({"name": "Line", "path": {"subpaths": [{"closed": false, "knots": [[10, 40], [110, 40]]}]}})).unwrap();
    s
}

fn session() -> Session {
    session_in("rgb", 8)
}

/// Random Fill with the factory values and `extra` on top.
fn random(extra: Value) -> Value {
    let mut p = json!({"contents": "pattern", "pattern": "probe", "script": "randomFill"});
    for (k, v) in extra.as_object().into_iter().flatten() {
        p[k] = v.clone();
    }
    p
}

fn target_surface(s: &Session) -> &Surface {
    let st = s.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap()
}

fn pixel(s: &Session, x: i32, y: i32) -> [f32; 4] {
    target_surface(s).rgba(x, y)
}

/// Every painted pixel in row order. Read the native alpha samples in one pass, with the same
/// opaque default as an RGBA read for surfaces without alpha.
fn painted_positions(s: &Session) -> impl Iterator<Item = (i32, i32)> + use<> {
    let surface = target_surface(s);
    let format = surface.format();
    let channels = format.channels();
    let alpha = if format.alpha { format.mode.color_channels() } else { 0 };
    surface
        .read_region(Rect::new(0, 0, WIDTH, HEIGHT))
        .into_iter()
        .skip(alpha)
        .step_by(channels)
        .enumerate()
        .filter_map(move |(index, sample)| (!format.alpha || sample > 0.0).then_some((index as i32 % WIDTH, index as i32 / WIDTH)))
}

fn painted(s: &Session) -> Vec<(i32, i32)> {
    painted_positions(s).collect()
}

/// The share of the canvas that is painted.
fn coverage(s: &Session) -> f64 {
    painted_positions(s).count() as f64 / f64::from(WIDTH * HEIGHT)
}

/// How far the centre of pixel (x, y) lies from the segment from (10, `line`) to (110, `line`).
fn from_line((x, y): (i32, i32), line: f64) -> f64 {
    let (px, py) = (f64::from(x) + 0.5, f64::from(y) + 0.5);
    let nx = px.clamp(10.0, 110.0);
    (px - nx).hypot(py - line)
}

fn undo_label(s: &Session) -> Option<String> {
    s.active().unwrap().history.undo_label().map(str::to_string)
}

#[test]
fn without_a_path_the_tiles_cover_about_three_quarters_of_the_canvas() {
    for seed in [1, 2, 3, 17, 4242] {
        let mut s = session();
        let r = s.execute("edit.fill", random(json!({"seed": seed}))).unwrap();
        assert_eq!(r["script"], "randomFill");
        let c = coverage(&s);
        assert!((0.60..=0.85).contains(&c), "seed {seed}: {:.1} % covered", c * 100.0);
        // Spread over the whole canvas, edges included.
        for corner in [(2, 2), (117, 2), (2, 77), (117, 77)] {
            let near = (corner.0 - 20..corner.0 + 20)
                .any(|x| (corner.1 - 20..corner.1 + 20).any(|y| (0..WIDTH).contains(&x) && (0..HEIGHT).contains(&y) && pixel(&s, x, y)[3] > 0.0));
            assert!(near, "seed {seed}: tiles near {corner:?}");
        }
    }
}

#[test]
fn density_sets_how_thickly_the_tiles_lie() {
    let cover = |density: f64| {
        let mut s = session();
        s.execute("edit.fill", random(json!({"density": density}))).unwrap();
        coverage(&s)
    };
    let (thin, factory, thick) = (cover(0.1), cover(2.0), cover(10.0));
    assert!(thin < factory && factory < thick, "{thin} < {factory} < {thick}");
    assert!(thin > 0.0, "the thinnest density still places tiles on a canvas a few tiles across");
}

#[test]
fn with_a_selected_path_every_tile_stays_within_max_distance_of_it() {
    // A tile reaches at most half its diagonal (at the largest scale) past its centre.
    let half_diagonal = 0.5 * 20f64.hypot(15.0);
    let mut reached = Vec::new();
    // Lines across the middle show both sides, one along the top edge how far down a large distance reaches (50 px, and 100 px, past what 50 px can).
    for (line, distance, seed) in [(40, 0.0, 1), (40, 5.0, 1), (40, 5.0, 9), (2, 50.0, 5), (2, 100.0, 5)] {
        let mut s = session();
        s.execute("path.set", json!({"name": "Across", "path": {"subpaths": [{"closed": false, "knots": [[10, line], [110, line]]}]}})).unwrap();
        // Density 10, so no gap along the line comes from chance.
        s.execute("edit.fill", random(json!({"path": "Across", "maxDistanceFromPath": distance, "density": 10, "seed": seed}))).unwrap();
        let px = painted(&s);
        let far = px.iter().map(|&p| from_line(p, f64::from(line))).fold(0.0, f64::max);
        assert!(far <= distance + half_diagonal + 1.0, "d {distance} seed {seed}: a pixel {far:.1} px from the path");
        // Tiles along the whole path, start to end.
        assert!((10..110).all(|x| px.iter().any(|p| p.0 == x)), "d {distance} seed {seed}: along the whole path");
        reached.push(far);
    }
    // A larger Max distance spreads the tiles further from the path.
    assert!(reached[3] > reached[1] + 35.0, "{reached:?}");
    // 100 px reaches past anything a distance of 50 px (or a cap at 50 px) can: the canvas reaches 75 px below the line at y 2.
    assert!(reached[4] > 50.0 + half_diagonal + 1.0, "{reached:?}");
}

#[test]
fn the_work_path_and_a_shape_path_can_be_the_selected_path() {
    let mut s = session();
    s.execute("path.set", json!({"path": {"subpaths": [{"closed": false, "knots": [[60, 4], [60, 76]]}]}})).unwrap();
    s.execute("edit.fill", random(json!({"path": "work", "maxDistanceFromPath": 0}))).unwrap();
    let px = painted(&s);
    assert!(!px.is_empty());
    assert!(px.iter().all(|p| (f64::from(p.0) + 0.5 - 60.0).abs() <= 13.5), "the tiles follow the vertical work path");
}

#[test]
fn rotate_pattern_off_keeps_the_tiles_upright() {
    // Centred on the line at y 40, an upright 20 x 15 tile reaches 7.5 px up and down; a turned one up to 12.5.
    let reach = |rotate: bool| {
        let mut s = session();
        let p = json!({"path": "Line", "maxDistanceFromPath": 0, "minimumScaleFactor": 1, "maximumScaleFactor": 1, "rotatePattern": rotate});
        s.execute("edit.fill", random(p)).unwrap();
        painted(&s).iter().map(|&(_, y)| (f64::from(y) + 0.5 - 40.0).abs()).fold(0.0, f64::max)
    };
    assert!(reach(false) <= 8.0, "upright: {}", reach(false));
    assert!(reach(true) > 9.0, "turned: {}", reach(true));
}

#[test]
fn the_scale_factors_size_the_tiles_and_work_in_either_order() {
    // Upright tiles on the line: their height shows their scale.
    let reach = |min: f64, max: f64| {
        let mut s = session();
        let p = json!({"path": "Line", "maxDistanceFromPath": 0, "minimumScaleFactor": min, "maximumScaleFactor": max, "rotatePattern": false});
        s.execute("edit.fill", random(p)).unwrap();
        painted(&s).iter().map(|&(_, y)| (f64::from(y) + 0.5 - 40.0).abs()).fold(0.0, f64::max)
    };
    assert!(reach(0.5, 0.5) <= 4.0, "half size: {}", reach(0.5, 0.5));
    assert!(reach(2.0, 2.0) > 12.5, "double size: {}", reach(2.0, 2.0));
    // A minimum above the maximum is the same range the other way round.
    let fill = |min: f64, max: f64| {
        let mut s = session();
        s.execute("edit.fill", random(json!({"minimumScaleFactor": min, "maximumScaleFactor": max, "seed": 7}))).unwrap();
        painted(&s)
    };
    assert_eq!(fill(1.0, 0.5), fill(0.5, 1.0));
}

#[test]
fn the_fill_stays_in_the_selection_with_mode_and_opacity_as_one_history_state() {
    let mut s = session();
    s.execute("select.rect", json!({"x": 20, "y": 20, "width": 40, "height": 30})).unwrap();
    s.execute("edit.fill", random(json!({"opacity": 50, "density": 10}))).unwrap();
    let px = painted(&s);
    assert!(!px.is_empty());
    assert!(px.iter().all(|&(x, y)| (20..60).contains(&x) && (20..50).contains(&y)), "inside the selection");
    assert!(px.iter().all(|&(x, y)| pixel(&s, x, y)[3] <= 0.51), "at half opacity");
    assert_eq!(undo_label(&s).as_deref(), Some("Fill"));
    s.execute("edit.undo", json!({})).unwrap();
    assert!(painted(&s).is_empty(), "one history state");
    // The Mode applies too: Difference over white turns the red half of a tile cyan.
    let mut s = session();
    s.execute("edit.fill", json!({"contents": "color", "color": "#ffffff"})).unwrap();
    s.execute("edit.fill", random(json!({"mode": "difference", "colorRandomness": 0, "brightnessRandomness": 0}))).unwrap();
    let cyan = painted(&s).into_iter().any(|(x, y)| {
        let p = pixel(&s, x, y);
        p[0] < 0.05 && p[1] > 0.95 && p[2] > 0.95
    });
    assert!(cyan, "Difference over white");
}

#[test]
fn bad_values_are_errors_and_extreme_ones_never_panic() {
    let mut s = session();
    let before = undo_label(&s);
    for bad in [
        json!({"rotatePattern": 1}),
        json!({"rotatePattern": "yes"}),
        json!({"density": "thick"}),
        json!({"path": 3}),
        json!({"path": "No such path"}),
        json!({"maximumScaleFactor": [2]}),
    ] {
        assert!(s.execute("edit.fill", random(bad.clone())).is_err(), "{bad}");
    }
    assert_eq!(undo_label(&s), before, "nothing was filled");
    // Limits and past them: clamped, never a panic or a hang. On a small selection, as the densest fills cost the most.
    let select = json!({"x": 10, "y": 30, "width": 30, "height": 20});
    s.execute("select.rect", select.clone()).unwrap();
    for extreme in [
        json!({"density": 0.1}),
        json!({"density": 10, "minimumScaleFactor": 0.1, "maximumScaleFactor": 0.1}),
        json!({"density": 1e12, "minimumScaleFactor": -5, "maximumScaleFactor": 1e9}),
        json!({"density": -3}),
        json!({"minimumScaleFactor": 3, "maximumScaleFactor": 0.1}),
        json!({"path": "Line", "maxDistanceFromPath": 1e9, "seed": u64::MAX}),
        json!({"path": "Line", "maxDistanceFromPath": -1}),
    ] {
        s.execute("edit.fill", random(extreme.clone())).unwrap_or_else(|e| panic!("{extreme}: {e}"));
    }
    // A huge density is the 10 limit.
    let fill = |density: f64| {
        let mut s = session();
        s.execute("select.rect", select.clone()).unwrap();
        s.execute("edit.fill", random(json!({"density": density}))).unwrap();
        target_surface(&s).read_region(Rect::new(0, 0, WIDTH, HEIGHT))
    };
    // By colour: from Density 10 on every pixel may be painted, so the positions alone could not tell them apart.
    let most = fill(10.0);
    assert!(most.iter().any(|v| *v > 0.0), "painted");
    assert!(fill(1e12) == most, "the same pixels");
    // A path without length (one point, or none) places no tiles but still fills without error.
    let mut s = session();
    s.execute("path.set", json!({"name": "Dot", "path": {"subpaths": [{"closed": false, "knots": [[60, 40]]}]}})).unwrap();
    s.execute("path.set", json!({"name": "Empty", "path": {"subpaths": []}})).unwrap();
    for name in ["Dot", "Empty"] {
        s.execute("edit.fill", random(json!({"path": name}))).unwrap_or_else(|e| panic!("{name}: {e}"));
    }
    assert!(painted(&s).is_empty());
}

#[test]
fn random_fill_runs_in_every_mode_and_depth() {
    for (mode, depth) in [("rgb", 8), ("rgb", 16), ("rgb", 32), ("cmyk", 8), ("lab", 8), ("gray", 8), ("gray", 16)] {
        let mut s = session_in(mode, depth);
        s.execute("edit.fill", random(json!({}))).unwrap_or_else(|e| panic!("{mode}/{depth}: {e}"));
        let c = coverage(&s);
        assert!((0.5..0.95).contains(&c), "{mode}/{depth}: {c}");
        assert_eq!(undo_label(&s).as_deref(), Some("Fill"), "{mode}/{depth}");
    }
}

#[test]
fn a_long_subpath_off_the_canvas_takes_no_tiles_from_the_one_on_it() {
    let mut alone = session();
    alone.execute("edit.fill", random(json!({"path": "Line", "seed": 9}))).unwrap();
    // The same line after a subpath a billion pixels long, far left of the canvas.
    let mut s = session();
    let far = json!({"closed": false, "knots": [[-2e9, 40], [-1e9, 40]]});
    let line = json!({"closed": false, "knots": [[10, 40], [110, 40]]});
    s.execute("path.set", json!({"name": "Line", "path": {"subpaths": [far, line]}})).unwrap();
    s.execute("edit.fill", random(json!({"path": "Line", "seed": 9}))).unwrap();
    assert!(!painted(&alone).is_empty());
    assert_eq!(painted(&s), painted(&alone), "the line is filled as thickly as on its own");
}
