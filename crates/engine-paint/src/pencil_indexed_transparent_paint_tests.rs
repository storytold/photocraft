//! #28573: in an Indexed document with transparency the Pencil paints transparent pixels too,
//! though the Index layer locks them.

use serde_json::json;

use crate::Session;
use crate::brush_cmds::{LiveStroke, LiveStrokeExt};

/// Points on a transparent, two red and one black area.
const SPOTS: [[i32; 2]; 4] = [[50, 10], [6, 10], [14, 10], [30, 10]];

/// A transparent document with a red and a black area, converted with the Exact palette, whose
/// layer locks its transparent pixels. The foreground colour is black.
fn indexed() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 60, "height": 20, "background": "transparent"})).unwrap();
    for (x, color) in [(0, "#ff0000"), (24, "#000000")] {
        s.execute("select.rect", json!({"x": x, "y": 0, "width": 20, "height": 20, "antiAlias": false})).unwrap();
        s.execute("edit.fill", json!({"contents": "color", "color": color})).unwrap();
    }
    s.execute("select.deselect", json!({})).unwrap();
    s.execute("image.mode.indexedColor", json!({"palette": "exact", "forced": "none", "dither": "none", "transparency": true})).unwrap();
    s.tools.foreground = [0.0, 0.0, 0.0, 1.0];
    assert!(locked(&s), "the Index layer locks its transparent pixels");
    s
}

fn locked(s: &Session) -> bool {
    let st = s.active().unwrap();
    st.doc.effective_locks(st.active_layer.unwrap()).transparency
}

fn pixels(s: &Session) -> [[f32; 4]; 4] {
    let st = s.active().unwrap();
    let surface = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap();
    SPOTS.map(|[x, y]| surface.rgba(x, y))
}

/// One click of `command` on every spot.
fn click(s: &mut Session, command: &str, mode: &str, opacity: f64, live: bool) {
    for [x, y] in SPOTS {
        let p = json!({"points": [[x, y]], "size": 5, "hardness": 1, "mode": mode, "opacity": opacity, "seed": 3});
        if live {
            let stroke = LiveStroke::begin_with(s, command, &p).unwrap();
            s.offer_live_stroke(stroke).unwrap();
        }
        s.execute(command, p).unwrap();
    }
}

#[test]
fn the_pencil_paints_every_pixel_in_normal_behind_and_clear() {
    for mode in ["normal", "behind", "clear"] {
        for opacity in [1.0, 0.5] {
            for live in [false, true] {
                let mut s = indexed();
                click(&mut s, "paint.pencil", mode, opacity, live);
                assert_eq!(pixels(&s), [[0.0, 0.0, 0.0, 1.0]; 4], "{mode}, opacity {opacity}, live {live}");
                assert!(locked(&s), "the layer keeps its lock");
            }
        }
    }
    let mut s = indexed();
    let before = pixels(&s);
    click(&mut s, "paint.pencil", "normal", 0.4, false);
    assert_eq!(pixels(&s), before, "nothing below 50 %");
}

#[test]
fn the_brush_the_eraser_and_other_modes_respect_the_lock() {
    let mut s = indexed();
    click(&mut s, "paint.stroke", "normal", 1.0, false);
    assert_eq!(pixels(&s)[0][3], 0.0, "the Brush");
    let mut s = indexed();
    s.execute("paint.pencil", json!({"points": [SPOTS[0]], "size": 5, "hardness": 1, "erase": true})).unwrap();
    assert_eq!(pixels(&s)[0][3], 0.0, "the Eraser in Pencil mode");

    let mut s = crate::session();
    s.execute("file.new", json!({"width": 60, "height": 20, "background": "transparent"})).unwrap();
    s.execute("layer.setProps", json!({"locks": {"transparency": true}})).unwrap();
    click(&mut s, "paint.pencil", "normal", 1.0, false);
    assert_eq!(pixels(&s)[0][3], 0.0, "a locked RGB layer");
}
