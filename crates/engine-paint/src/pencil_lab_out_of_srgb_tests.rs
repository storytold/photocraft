//! #28551: in a Lab document the Pencil writes a colour picked as Lab as it was picked, also outside sRGB, and Auto
//! Erase compares with it. The expected pixels are measured in the reference application; written as L byte, a, b.

use serde_json::{Value, json};

use crate::Session;
use crate::brush_cmds::LiveStroke;

const PINK: [f64; 3] = [50.0, 120.4, 0.0];
const GREEN: [f64; 3] = [50.0, -100.3, 0.0];

/// A Lab document with an empty active layer, its foreground picked as `lab` and the background white.
fn session(depth: u32, lab: [f64; 3]) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 24, "height": 24, "mode": "lab", "depth": depth, "background": "white"})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("tools.setColors", json!({"foreground": "#ff007a", "foregroundLab": lab, "background": "#ffffff"})).unwrap();
    s
}

fn click(extra: Value) -> Value {
    let mut p = json!({"points": [[12, 12]], "size": 5, "smoothing": 0.0});
    p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    p
}

/// L (0..100), a and b of the active layer's centre pixel in `doc`.
fn lab(doc: &photocraft_doc::Document, id: photocraft_doc::LayerId) -> [f64; 3] {
    let px = doc.layer(id).unwrap().surface().unwrap().pixel(12, 12);
    [f64::from(px[0]) * 100.0, f64::from(px[1]) * 255.0 - 128.0, f64::from(px[2]) * 255.0 - 128.0]
}

/// The pixel a stroke leaves; the live preview must show the same one.
fn painted(s: &mut Session, cmd: &str, p: Value) -> [f64; 3] {
    let id = s.active().unwrap().active_layer.unwrap();
    let preview = lab(&LiveStroke::begin_with(s, cmd, &p).unwrap().doc, id);
    s.execute(cmd, p).unwrap();
    let committed = lab(&s.active().unwrap().doc, id);
    assert_eq!(preview, committed, "the live preview agrees");
    committed
}

fn near(got: [f64; 3], want: [f64; 3], tolerance: f64) -> bool {
    got.iter().zip(want).all(|(g, w)| (g - w).abs() <= tolerance)
}

#[test]
fn an_8_bit_click_stores_the_picked_lab_colour() {
    for (picked, stored) in [(PINK, [128.0, 120.0, 0.0]), (GREEN, [128.0, -100.0, 0.0]), ([50.0, -79.27, 0.0], [128.0, -79.0, 0.0])] {
        let [l, a, b] = painted(&mut session(8, picked), "paint.pencil", click(json!({})));
        assert!(near([l * 2.55, a, b], stored, 1.01), "{picked:?}: {:?}", [l * 2.55, a, b]);
    }
}

#[test]
fn a_16_bit_click_stores_the_picked_lab_colour_exactly() {
    for picked in [[50.0, -100.0, 0.0], [50.0, 127.0, 0.0]] {
        let got = painted(&mut session(16, picked), "paint.pencil", click(json!({})));
        assert!(near(got, picked, 1.0 / 128.0), "{picked:?}: {got:?}");
    }
}

/// In 16 bit the pixel's a and b are scaled a little differently from the foreground's (#32220): PINK's own pixel reads
/// as a 247 against 248 and misses, GREEN's matches.
#[test]
fn auto_erase_compares_with_and_paints_the_picked_lab_colours() {
    for depth in [8, 16] {
        let mut s = session(depth, PINK);
        let p = || click(json!({"autoErase": true}));
        let first = painted(&mut s, "paint.pencil", p());
        assert!(near(first, PINK, 1.0), "{depth} bit, first click: {first:?}");
        let second = painted(&mut s, "paint.pencil", p());
        let (want, tolerance) = if depth == 8 { ([100.0, 0.0, 0.0], 0.1) } else { (PINK, 1.0) };
        assert!(near(second, want, tolerance), "{depth} bit, second click: {second:?}");

        // A background picked as Lab is painted as picked too.
        let mut s = session(depth, PINK);
        s.execute("tools.setColors", json!({"background": "#009f7a", "backgroundLab": GREEN})).unwrap();
        painted(&mut s, "paint.pencil", p());
        let second = painted(&mut s, "paint.pencil", p());
        let want = if depth == 8 { GREEN } else { PINK };
        assert!(near(second, want, 1.0), "{depth} bit, picked background: {second:?}");
    }

    // A picked foreground whose own 16-bit pixel matches, with a background picked as Lab.
    let mut s = session(16, GREEN);
    s.execute("tools.setColors", json!({"background": "#ff007a", "backgroundLab": PINK})).unwrap();
    let p = || click(json!({"autoErase": true}));
    let first = painted(&mut s, "paint.pencil", p());
    assert!(near(first, GREEN, 1.0), "16 bit, first click: {first:?}");
    let second = painted(&mut s, "paint.pencil", p());
    assert!(near(second, PINK, 1.0), "16 bit, second click: {second:?}");
}

/// Fill and the Brush store the RGB colour's Lab, not the picked values; both are still the foreground. In 16 bit that
/// colour's own pixel misses by the scaling of #32220, as PINK's does.
#[test]
fn auto_erase_knows_the_foreground_that_fill_and_the_brush_painted() {
    let cases = [
        (8, "edit.fill", json!({"contents": "foreground"})),
        (16, "edit.fill", json!({"contents": "foreground"})),
        (16, "paint.stroke", click(json!({"hardness": 1.0}))),
    ];
    for (depth, cmd, p) in cases {
        let mut s = session(depth, PINK);
        s.execute(cmd, p).unwrap();
        let got = painted(&mut s, "paint.pencil", click(json!({"autoErase": true})));
        let (want, tolerance) = if depth == 8 { ([100.0, 0.0, 0.0], 0.1) } else { (PINK, 1.0) };
        assert!(near(got, want, tolerance), "{depth} bit, {cmd}: {got:?}");
    }
}

/// Outside sRGB two Lab colours can have the same RGB (both of these are 255,0,255), which must not count as a match.
#[test]
fn auto_erase_tells_apart_lab_colours_that_clip_to_the_same_rgb() {
    let (drawn, picked) = ([60.0, 127.0, -90.0], [60.0, 120.0, -90.0]);
    let mut s = session(8, drawn);
    painted(&mut s, "paint.pencil", click(json!({})));
    s.execute("tools.setColors", json!({"foregroundLab": picked})).unwrap();
    let got = painted(&mut s, "paint.pencil", click(json!({"autoErase": true})));
    assert!(near(got, picked, 1.0), "{got:?}");
}

/// The cases that keep the colour's RGB: each paints the same with and without a picked Lab value.
#[test]
fn rgb_colours_32_bit_and_the_other_tools_paint_as_before() {
    let cases = [
        ("a colour picked as RGB", 8, "paint.pencil", json!({"color": "#ff007a"})),
        ("Lab 32-bit", 32, "paint.pencil", json!({})),
        ("the Brush", 8, "paint.stroke", json!({"hardness": 1.0})),
        ("the Brush in 16 bit", 16, "paint.stroke", json!({"hardness": 1.0})),
    ];
    for (what, depth, cmd, extra) in cases {
        let with_lab = painted(&mut session(depth, PINK), cmd, click(extra.clone()));
        let mut s = session(depth, PINK);
        s.execute("tools.setColors", json!({"foreground": "#ff007a"})).unwrap();
        let rgb_only = painted(&mut s, cmd, click(extra));
        assert_eq!(with_lab, rgb_only, "{what}");
        assert!(with_lab[1] < 100.0, "{what} stays inside sRGB: {with_lab:?}");
    }
}

/// The Eraser's Pencil mode paints the background colour on the Background layer, by its RGB.
#[test]
fn the_erasers_pencil_mode_keeps_the_background_rgb() {
    let erased = |colors: Value| {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 24, "height": 24, "mode": "lab", "depth": 8, "background": "white"})).unwrap();
        s.execute("tools.setColors", colors).unwrap();
        painted(&mut s, "paint.pencil", click(json!({"erase": true})))
    };
    let picked = erased(json!({"foreground": "#ff007a", "foregroundLab": PINK, "background": "#ff007a", "backgroundLab": PINK}));
    assert_eq!(picked, erased(json!({"foreground": "#ff007a", "background": "#ff007a"})));
}
