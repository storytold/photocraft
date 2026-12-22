//! #17531: in an RGB 32-bit document the Gradient tool refuses the 12 blend modes the reference
//! cannot draw there (its dropdown greys them), with an error naming the mode and the depth, and
//! leaves the document and its history unchanged. The other modes still draw, and Lab, Grayscale,
//! RGB 8/16 and CMYK draw every mode (the reference draws there even the modes it greys).

use serde_json::json;

use crate::Session;

/// The modes the reference refuses in RGB 32-bit, as `paint.gradient`'s `mode` names them.
const REFUSED: [&str; 12] =
    ["colorBurn", "linearBurn", "screen", "colorDodge", "overlay", "softLight", "hardLight", "vividLight", "linearLight", "pinLight", "hardMix", "exclusion"];

/// The modes it draws in RGB 32-bit. Clear is measured too, but `paint.gradient` has no Clear.
const DRAWN: [&str; 16] = [
    "normal",
    "dissolve",
    "behind",
    "darken",
    "multiply",
    "darkerColor",
    "lighten",
    "linearDodge",
    "lighterColor",
    "difference",
    "subtract",
    "divide",
    "hue",
    "saturation",
    "color",
    "luminosity",
];

/// A mid-grey document of `mode` at `depth` bits, with a pixel layer to draw on.
fn session(mode: &str, depth: u32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 32, "height": 8, "mode": mode, "depth": depth, "background": "backgroundColor", "backgroundColor": [0.5, 0.5, 0.5]}))
        .unwrap();
    s
}

fn steps(s: &Session) -> usize {
    s.active().unwrap().history.past_len()
}

fn row(s: &Session) -> Vec<Vec<f32>> {
    let d = s.active().unwrap();
    let l = d.doc.layer(d.active_layer.unwrap()).unwrap();
    let photocraft_doc::LayerContent::Raster(surface) = &l.content else { panic!("a pixel layer") };
    (0..32).map(|x| surface.pixel(x, 4)).collect()
}

fn gradient(s: &mut Session, mode: &str) -> crate::Result<serde_json::Value> {
    s.execute("paint.gradient", json!({"from": [0, 4], "to": [32, 4], "colors": ["#1e78dc", "#f0c828"], "mode": mode, "dither": false}))
}

#[test]
fn rgb_32_bit_refuses_the_greyed_modes_and_changes_nothing() {
    let mut s = session("rgb", 32);
    let (before, h) = (row(&s), steps(&s));
    for mode in REFUSED {
        let err = gradient(&mut s, mode).expect_err(mode).to_string();
        let label = crate::commands::parse_blend(mode).unwrap().label();
        assert!(err.contains(label), "{mode}: the error names the mode: {err}");
        assert!(err.contains("32-bit"), "{mode}: the error names the depth: {err}");
        assert_eq!(steps(&s), h, "{mode}: no history step");
        assert_eq!(row(&s), before, "{mode}: no pixel changes");
    }
}

#[test]
fn rgb_32_bit_still_draws_the_other_modes() {
    for mode in DRAWN {
        let mut s = session("rgb", 32);
        let h = steps(&s);
        gradient(&mut s, mode).unwrap_or_else(|e| panic!("{mode}: {e}"));
        assert_eq!(steps(&s), h + 1, "{mode}: one Gradient step");
    }
}

#[test]
fn other_modes_and_depths_draw_every_mode() {
    for (mode, depth) in [("rgb", 8), ("rgb", 16), ("lab", 8), ("lab", 16), ("gray", 8), ("gray", 16), ("cmyk", 8), ("cmyk", 16)] {
        for blend in REFUSED.iter().chain(&DRAWN) {
            let mut s = session(mode, depth);
            let h = steps(&s);
            gradient(&mut s, blend).unwrap_or_else(|e| panic!("{mode} {depth}-bit {blend}: {e}"));
            assert_eq!(steps(&s), h + 1, "{mode} {depth}-bit {blend}: one Gradient step");
        }
    }
}

/// Not measured: 32-bit Grayscale keeps today's behaviour (every mode draws).
#[test]
fn gray_32_bit_keeps_drawing_every_mode() {
    for blend in REFUSED {
        let mut s = session("gray", 32);
        gradient(&mut s, blend).unwrap_or_else(|e| panic!("{blend}: {e}"));
    }
}

/// A refused mode leaves a floating selection floating: the check runs as the command is
/// admitted, before the piece drops, so no Move step is added.
#[test]
fn a_refused_mode_leaves_a_floating_selection_floating() {
    let mut s = session("rgb", 32);
    s.execute("select.rect", json!({"x": 4, "y": 2, "width": 8, "height": 4})).unwrap();
    s.execute("select.float", json!({"dx": 2, "dy": 0})).unwrap();
    let (before, h) = (row(&s), steps(&s));
    let err = gradient(&mut s, "screen").expect_err("screen is refused");
    assert!(err.to_string().contains("32-bit"), "{err}");
    assert!(s.active().unwrap().floating.is_some(), "the piece still floats");
    assert_eq!(steps(&s), h, "no History step");
    assert_eq!(row(&s), before, "nothing dropped");
}
