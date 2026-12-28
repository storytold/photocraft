//! #29234: `path.fill` with `preserveTransparency` changes colours only: every pixel keeps its alpha, and the colours
//! are the measured ones.

use serde_json::{Value, json};

use crate::Session;

/// The fill colour, and the layer's three areas: opaque red, half transparent blue, empty.
const FILL: [u8; 3] = [200, 30, 30];
const BEFORE: [[u8; 4]; 3] = [[255, 0, 0, 255], [0, 128, 255, 128], [0, 0, 0, 0]];

/// A 90 x 40 document with one layer of three 30 px wide areas ([`BEFORE`]) and a Work Path from (5, 10) to (85, 30).
fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 90, "height": 40, "background": "transparent"})).unwrap();
    let row: Vec<f32> = (0..90).flat_map(|x| BEFORE[x / 30].map(|v| f32::from(v) / 255.0)).collect();
    s.edit("areas", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        surface.write_region(photocraft_geom::Rect::new(0, 0, 90, 40), &row.repeat(40));
        Ok(())
    })
    .unwrap();
    let bar = json!({"closed": true, "knots": [[5, 10], [85, 10], [85, 30], [5, 30]]});
    s.execute("path.set", json!({"path": {"subpaths": [bar]}})).unwrap();
    s
}

fn at(s: &Session, x: i32, y: i32) -> [u8; 4] {
    let st = s.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().rgba(x, y).map(|v| (v * 255.0).round() as u8)
}

/// The pixel in the middle of each area.
fn areas(s: &Session) -> [[u8; 4]; 3] {
    [15, 45, 75].map(|x| at(s, x, 20))
}

fn fill(s: &mut Session, extra: Value) {
    let [r, g, b] = FILL;
    let mut params = json!({"color": format!("#{r:02x}{g:02x}{b:02x}")});
    params.as_object_mut().unwrap().extend(extra.as_object().cloned().unwrap());
    s.execute("path.fill", params).unwrap();
}

/// Each channel within 1, and the alpha exact. The colour of an empty pixel does not count.
fn assert_close(got: [[u8; 4]; 3], want: [[u8; 4]; 3], case: &str) {
    for (g, w) in got.iter().zip(&want) {
        let close = g[..3].iter().zip(&w[..3]).all(|(g, w)| g.abs_diff(*w) <= 1);
        assert!(g[3] == w[3] && (w[3] == 0 || close), "{case}: {got:?}, expected {want:?}");
    }
}

#[test]
fn the_colours_are_the_measured_ones_and_the_alpha_stays() {
    let [r, g, b] = FILL;
    let mut s = session();
    fill(&mut s, json!({"preserveTransparency": true}));
    assert_close(areas(&s), [[r, g, b, 255], [r, g, b, 128], [0; 4]], "100 %");
    let mut s = session();
    fill(&mut s, json!({"preserveTransparency": true, "opacity": 50}));
    assert_close(areas(&s), [[227, 15, 15, 255], [100, 79, 142, 128], [0; 4]], "50 %");
}

#[test]
fn without_it_the_whole_path_is_painted_as_before() {
    let [r, g, b] = FILL;
    for extra in [json!({}), json!({"preserveTransparency": false}), json!({"preserveTransparency": null})] {
        let mut s = session();
        fill(&mut s, extra.clone());
        assert_close(areas(&s), [[r, g, b, 255]; 3], &extra.to_string());
    }
}

#[test]
fn a_feather_a_selection_and_soft_edges_keep_every_alpha() {
    for extra in [json!({"feather": 6}), json!({"antiAlias": false}), json!({"mode": "multiply", "opacity": 70})] {
        let mut s = session();
        s.execute("select.lasso", json!({"points": [[10, 20], [40, 5], [70, 20], [40, 35]], "feather": 3})).unwrap();
        let mut params = extra.clone();
        params["preserveTransparency"] = json!(true);
        fill(&mut s, params);
        for (y, x) in (0..40).flat_map(|y| (0..90).map(move |x| (y, x))) {
            assert_eq!(at(&s, x, y)[3], BEFORE[x as usize / 30][3], "{extra}: alpha at ({x}, {y})");
        }
        assert_ne!(at(&s, 45, 20), BEFORE[1], "{extra}: the middle is filled");
        assert_eq!(at(&s, 1, 20), BEFORE[0], "{extra}: outside the path and the selection");
    }
}

#[test]
fn it_is_one_step_that_undo_takes_back() {
    let mut s = session();
    let steps = s.active().unwrap().history.past_len();
    fill(&mut s, json!({"preserveTransparency": true}));
    assert_eq!(s.active().unwrap().history.past_len(), steps + 1);
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(areas(&s), BEFORE);
}

#[test]
fn the_background_fills_as_without_it() {
    let filled = |mode: &str, preserve: bool| {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 90, "height": 40, "background": "white", "mode": mode})).unwrap();
        let bar = json!({"closed": true, "knots": [[5.5, 10], [85, 12], [85, 30], [5, 30]]});
        s.execute("path.set", json!({"path": {"subpaths": [bar]}})).unwrap();
        fill(&mut s, json!({"preserveTransparency": preserve, "opacity": 50, "feather": 2}));
        let st = s.active().unwrap();
        st.doc.layer(st.active_layer.unwrap()).unwrap().surface().cloned().unwrap()
    };
    for mode in ["rgb", "bitmap"] {
        assert_eq!(filled(mode, true), filled(mode, false), "{mode}");
    }
}

#[test]
fn a_value_that_is_not_a_boolean_is_refused() {
    let mut s = session();
    let error = s.execute("path.fill", json!({"preserveTransparency": "yes"})).unwrap_err().to_string();
    assert!(error.contains("preserveTransparency"), "{error}");
    assert_eq!(areas(&s), BEFORE);
}

/// Lock Transparent Pixels keeps the alpha by itself: the colour of a half-strength fill there stays as it was.
#[test]
fn a_locked_layer_fills_as_without_it() {
    let filled = |preserve: bool| {
        let mut s = session();
        s.execute("layer.setProps", json!({"locks": {"transparency": true}})).unwrap();
        fill(&mut s, json!({"preserveTransparency": preserve, "opacity": 50}));
        areas(&s)
    };
    assert_eq!(filled(true), filled(false));
    assert_eq!(filled(true).map(|p| p[3]), BEFORE.map(|p| p[3]));
}

/// The moved piece drops before the fill runs, so a refused fill takes the drop back.
#[test]
fn a_refused_fill_leaves_a_floating_piece_floating() {
    let mut s = session();
    s.execute("select.rect", json!({"x": 2, "y": 2, "width": 6, "height": 6})).unwrap();
    s.execute("select.float", json!({"dx": 3})).unwrap();
    let steps = s.active().unwrap().history.past_len();
    assert!(s.execute("path.fill", json!({"preserveTransparency": "yes"})).is_err());
    let st = s.active().unwrap();
    assert!(crate::float_cmds::floating(st).is_some(), "the piece still floats");
    assert_eq!(st.history.past_len(), steps, "no history state");
}
