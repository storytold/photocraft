//! #17604: in Indexed Color, Multiply / Darken / Behind paint as Threshold; in Bitmap, Multiply does.

use serde_json::json;

use photocraft_color::ColorMode;

use super::*;

fn rgba(s: &Session, x: i32, y: i32) -> [f32; 4] {
    let st = s.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().rgba(x, y)
}

/// A mostly-blue Indexed document whose Exact table also holds red (and white).
fn indexed_blue_with_red() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 20, "background": "white"})).unwrap();
    s.execute("edit.fill", json!({"color": "#0000ff"})).unwrap();
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 2, "height": 2, "antiAlias": false})).unwrap();
    s.execute("edit.fill", json!({"color": "#ff0000"})).unwrap();
    s.execute("select.deselect", json!({})).unwrap();
    s.execute("image.mode.indexedColor", json!({"palette": "exact", "dither": "none", "transparency": false})).unwrap();
    assert_eq!(s.active().unwrap().doc.mode, ColorMode::Indexed);
    s
}

fn bitmap_black() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 20, "mode": "bitmap", "depth": 1, "background": "black"})).unwrap();
    assert_eq!(s.active().unwrap().doc.mode, ColorMode::Bitmap);
    s
}

fn stroke_hard(s: &mut Session, color: &str, mode: &str) {
    s.execute(
        "paint.stroke",
        json!({"points": [[4, 10], [36, 10]], "size": 8, "color": color, "mode": mode, "brush": {"hardness": 1.0, "smoothing": {"amount": 0.0}}}),
    )
    .unwrap_or_else(|e| panic!("paint.stroke mode={mode}: {e}"));
}

#[test]
fn indexed_multiply_darken_and_behind_paint_as_threshold() {
    for mode in ["multiply", "darken", "behind"] {
        let mut s = indexed_blue_with_red();
        stroke_hard(&mut s, "#ff0000", mode);
        let c = rgba(&s, 20, 10);
        assert!(c[0] > 0.9 && c[1] < 0.1 && c[2] < 0.1 && c[3] > 0.9, "{mode}: red over blue as Threshold, got {c:?}");
    }
}

#[test]
fn bitmap_multiply_paints_as_threshold() {
    let mut s = bitmap_black();
    stroke_hard(&mut s, "#ffffff", "multiply");
    let c = rgba(&s, 20, 10);
    assert!(c[0] > 0.9 && c[1] > 0.9 && c[2] > 0.9, "white multiply over black as Threshold, got {c:?}");
}

#[test]
fn indexed_clear_still_clears() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 20, "background": "white"})).unwrap();
    s.execute("edit.fill", json!({"color": "#0000ff"})).unwrap();
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 2, "height": 2, "antiAlias": false})).unwrap();
    s.execute("edit.fill", json!({"color": "#ff0000"})).unwrap();
    s.execute("select.deselect", json!({})).unwrap();
    s.execute("image.mode.indexedColor", json!({"palette": "exact", "dither": "none", "transparency": true})).unwrap();
    // Promote off the Background so Clear can write transparency.
    s.execute("layer.new.layerFromBackground", json!({})).unwrap();
    let before = rgba(&s, 20, 10);
    assert!(before[2] > 0.9, "setup is blue: {before:?}");
    s.execute(
        "paint.stroke",
        json!({"points": [[4, 10], [36, 10]], "size": 8, "mode": "clear", "brush": {"hardness": 1.0, "smoothing": {"amount": 0.0}}}),
    )
    .unwrap();
    let after = rgba(&s, 20, 10);
    assert!(after[3] < 0.1, "Clear clears to transparent: {after:?}");
}

