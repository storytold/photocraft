//! #17548: a Classic gradient on an RGB document's layer mask turns its colours into levels
//! through the gray working space (spec `gradient-tool-mask-values.md` §4.4).

use serde_json::{Value, json};

/// The seven flat stops and what the reference stores for them: Classic, Gradient mode.
const FLAT: [(&str, f32, f32); 7] = [
    ("#404040", 46., 64.),
    ("#636363", 77., 99.),
    ("#808080", 105., 128.),
    ("#c0c0c0", 176., 192.),
    ("#ff0000", 107., 76.),
    ("#00ff00", 211., 150.),
    ("#0000ff", 51., 28.),
];
/// Red → blue, Classic, at x = 100 + 30·i.
const RED_BLUE: [f32; 21] = [107., 106., 104., 102., 99., 97., 94., 91., 89., 86., 83., 80., 77., 74., 71., 67., 64., 60., 57., 54., 51.];

fn mask_doc(depth: u8) -> crate::Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 800, "height": 20, "mode": "rgb", "depth": depth, "background": "white"})).unwrap();
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    s
}

/// Draws (100,10) → (700,10) on the mask, dither off, and reads the levels at x = 100 + 30·i.
fn draw(s: &mut crate::Session, extra: Value) -> Vec<f32> {
    let mut p = json!({"from": [100, 10], "to": [700, 10], "dither": false, "target": "mask"});
    for (k, v) in extra.as_object().unwrap() {
        p[k] = v.clone();
    }
    s.execute("paint.gradient", p.clone()).unwrap();
    let st = s.active().unwrap();
    let surface = crate::channel_cmds::read_target_surface(&st.doc, st.active_layer, &p).unwrap();
    (0..21).map(|i| surface.pixel(100 + 30 * i, 10)[0] * 255.0).collect()
}

fn flat(hex: &str, extra: Value) -> f32 {
    let mut p = json!({"stops": [[0, hex], [1, hex]]});
    for (k, v) in extra.as_object().unwrap() {
        p[k] = v.clone();
    }
    draw(&mut mask_doc(8), p)[10]
}

#[test]
fn classic_flat_stops_store_their_working_gray_and_gradient_mode_their_luma() {
    // The tool's default method, every other method, and a script's straight stops.
    for method in [json!("smooth"), json!("perceptual"), json!("linear"), json!("classic"), Value::Null] {
        for (hex, classic_level, gradient_level) in FLAT {
            let got = flat(hex, json!({"method": method, "classic": true}));
            assert!((got - classic_level).abs() <= 2.0, "{hex} Classic, {method}: {got:.1}, measured {classic_level}");
            let omitted = flat(hex, json!({"method": method}));
            assert!((omitted - got).abs() <= 0.5, "{hex} {method}: `classic` omitted {omitted:.1} vs true {got:.1}");
            let got = flat(hex, json!({"method": method, "classic": false}));
            assert!((got - gradient_level).abs() <= 2.0, "{hex} Gradient mode, {method}: {got:.1}, measured {gradient_level}");
        }
    }
}

#[test]
fn a_classic_red_to_blue_ramp_on_a_mask_stores_the_measured_row() {
    let got = draw(&mut mask_doc(8), json!({"stops": [[0, "#ff0000"], [1, "#0000ff"]], "method": "smooth", "classic": true}));
    for (i, (g, w)) in got.iter().zip(&RED_BLUE).enumerate() {
        assert!((g - w).abs() <= 2.0, "x={}: {g:.1}, measured {w} (row {got:.0?})", 100 + 30 * i);
    }
}

#[test]
fn the_conversion_follows_the_gray_working_space_and_reaches_16_bit_masks() {
    let grey = json!({"stops": [[0, "#808080"], [1, "#808080"]], "method": "classic"});
    let dot_gain = draw(&mut mask_doc(8), grey.clone())[10];
    let mut s = mask_doc(8);
    s.execute("edit.colorSettings", json!({"workingGray": "gray-gamma-2.2"})).unwrap();
    let gamma = draw(&mut s, grey.clone())[10];
    assert!(gamma > dot_gain + 10.0, "Gray Gamma 2.2 {gamma:.1} vs Dot Gain 20 % {dot_gain:.1}");
    let deep = draw(&mut mask_doc(16), grey)[10];
    assert!((deep - dot_gain).abs() <= 1.0, "16-bit {deep:.1} vs 8-bit {dot_gain:.1}");
}
