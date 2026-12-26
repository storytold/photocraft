//! Edit › Fill below full coverage in a Lab document mixes L, a and b, as a layer does (#27909).

use super::*;
use serde_json::json;

const YELLOW: [f32; 4] = [1.0, 1.0, 0.0, 1.0];
const LEFT: (i32, i32) = (4, 4);
const RIGHT: (i32, i32) = (12, 4);

fn fill_rect(s: &mut Session, x: i32, color: &str, opacity: u32) {
    s.execute("select.rect", json!({"x": x, "y": 0, "width": 8, "height": 8})).unwrap();
    s.execute(CMD, json!({"contents": "color", "color": color, "opacity": opacity})).unwrap();
}

/// A Lab document converted from RGB: 0,128,255 on the left half and red on the right, each at `opacity`, with a
/// yellow foreground.
fn document(depth: u32, background: &str, opacity: u32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 8, "mode": "rgb", "depth": depth, "background": background})).unwrap();
    fill_rect(&mut s, 0, "#0080ff", opacity);
    fill_rect(&mut s, 8, "#ff0000", opacity);
    s.execute("select.deselect", json!({})).unwrap();
    s.execute("image.mode.lab", json!({})).unwrap();
    s.tools.foreground = YELLOW;
    s
}

/// The active layer's pixel as L (0..100), a, b and alpha (0..1).
fn lab(s: &Session, (x, y): (i32, i32)) -> [f32; 4] {
    let st = s.active().unwrap();
    let surf = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap();
    let p = surf.pixel(x, y);
    [p[0] * 100.0, p[1] * 255.0 - 128.0, p[2] * 255.0 - 128.0, if surf.format().alpha { p[3] } else { 1.0 }]
}

fn assert_near(got: [f32; 4], want: [f32; 4], what: &str) {
    assert!(got.iter().zip(want).take(3).all(|(g, w)| (g - w).abs() <= 1.5) && (got[3] - want[3]).abs() < 0.01, "{what}: {got:?}, want {want:?}");
}

/// `a` moved towards `b` by `t`, with `alpha`.
fn mix(a: [f32; 4], b: [f32; 4], t: f32, alpha: f32) -> [f32; 4] {
    let ch = |i: usize| a[i] + (b[i] - a[i]) * t;
    [ch(0), ch(1), ch(2), alpha]
}

fn yellow() -> [f32; 4] {
    let l = photocraft_color::convert::srgb_to_lab([1.0, 1.0, 0.0]);
    [l[0], l[1], l[2], 1.0]
}

#[test]
fn half_opacity_gives_the_measured_colours_and_those_of_a_layer_at_half_opacity() {
    for depth in [8, 16] {
        let mut filled = document(depth, "white", 100);
        filled.execute(CMD, json!({"contents": "foreground", "opacity": 50})).unwrap();
        assert_near(lab(&filled, LEFT), [75.7, -4.0, 11.0, 1.0], "left");
        assert_near(lab(&filled, RIGHT), [76.1, 32.0, 82.0, 1.0], "right");

        let mut layered = document(depth, "white", 100);
        layered.execute("layer.new.layer", json!({})).unwrap();
        layered.execute(CMD, json!({"contents": "foreground"})).unwrap();
        layered.execute("layer.setProps", json!({"opacity": 0.5})).unwrap();
        let area = Rect::new(0, 0, 16, 8);
        let (a, b) = (photocraft_compose::render(&filled.active().unwrap().doc, area), photocraft_compose::render(&layered.active().unwrap().doc, area));
        for (i, (p, q)) in a.px.iter().zip(&b.px).enumerate() {
            assert!(p.iter().zip(q).all(|(p, q)| (p - q).abs() * 255.0 <= 3.0), "{depth}-bit pixel {i}: fill {p:?}, layer {q:?}");
        }
    }
}

#[test]
fn a_half_transparent_layer_mixes_by_alpha_with_and_without_preserve_transparency() {
    for (preserve, share, alpha) in [(false, 2.0 / 3.0, 0.75), (true, 0.5, 0.5)] {
        let mut s = document(16, "transparent", 50);
        let before = [lab(&s, LEFT), lab(&s, RIGHT)];
        s.execute(CMD, json!({"contents": "foreground", "opacity": 50, "preserveTransparency": preserve})).unwrap();
        for (at, d) in [LEFT, RIGHT].into_iter().zip(before) {
            assert_near(lab(&s, at), mix(d, yellow(), share, alpha), &format!("preserve {preserve} at {at:?}"));
        }
    }
}

#[test]
fn an_empty_layer_takes_the_source_colour_at_the_opacity() {
    let mut s = document(16, "transparent", 100);
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute(CMD, json!({"contents": "foreground", "opacity": 50})).unwrap();
    assert_near(lab(&s, LEFT), [yellow()[0], yellow()[1], yellow()[2], 0.5], "empty");
}

#[test]
fn a_transparent_history_source_under_a_kept_alpha_gives_black_as_in_rgb() {
    for mode in ["lab", "rgb"] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 16, "height": 8, "mode": mode, "background": "white"})).unwrap();
        // The history source is the opening state, which has no such layer: a transparent source.
        s.execute("layer.new.layer", json!({})).unwrap();
        s.execute(CMD, json!({"contents": "white"})).unwrap();
        s.execute(CMD, json!({"contents": "history", "preserveTransparency": true})).unwrap();
        let st = s.active().unwrap();
        let px = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().rgba(LEFT.0, LEFT.1);
        assert!(px[..3].iter().all(|v| *v < 0.01) && px[3] > 0.99, "{mode}: {px:?}");
    }
}
