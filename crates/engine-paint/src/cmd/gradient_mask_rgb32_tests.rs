//! #18671: a Gradient on a 32-bit RGB layer mask stores reference grey levels.

use serde_json::{Value, json};

const TOL: f32 = 0.002;

fn mask_doc(mode: &str, depth: u32) -> crate::Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 800, "height": 16, "mode": mode, "depth": depth, "background": "transparent"})).unwrap();
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    s
}

fn paint(s: &mut crate::Session, extra: Value) -> Value {
    let mut p = json!({
        "from": [100.0, 8.0],
        "to": [700.0, 8.0],
        "dither": false,
        "target": "mask",
    });
    if let Some(obj) = extra.as_object() {
        for (k, v) in obj {
            p[k] = v.clone();
        }
    }
    s.execute("paint.gradient", p.clone()).unwrap();
    p
}

fn sample_x(s: &crate::Session, p: &Value, x: i32) -> f32 {
    let st = s.active().unwrap();
    crate::channel_cmds::read_target_surface(&st.doc, st.active_layer, p).unwrap().pixel(x, 8)[0]
}

fn flat(s: &mut crate::Session, hex: &str, classic: bool) -> f32 {
    let p = paint(s, json!({"colors": [hex, hex], "classic": classic}));
    sample_x(s, &p, 400)
}

#[test]
fn classic_flat_greys_and_colours_match_oracles() {
    let cases = [("#808080", 0.6725), ("#404040", 0.4512), ("#ff0000", 0.4210), ("#0000ff", 0.1991)];
    for (hex, want) in cases {
        let mut s = mask_doc("rgb", 32);
        let got = flat(&mut s, hex, true);
        assert!((got - want).abs() <= TOL, "{hex} classic: got {got}, want {want}");
        assert!((0.0..=1.0).contains(&got), "{hex} out of 0..1: {got}");
    }
}

#[test]
fn gradient_mode_flat_grey_and_red_match_oracles() {
    let mut grey = mask_doc("rgb", 32);
    let g = flat(&mut grey, "#808080", false);
    assert!((g - 0.6725).abs() <= TOL, "grey Gradient mode: {g}");

    let mut red = mask_doc("rgb", 32);
    let r = flat(&mut red, "#ff0000", false);
    assert!((r - 0.5000).abs() <= TOL, "red Gradient mode: {r}");
}

#[test]
fn black_to_white_ramps_match_reference_midpoints() {
    for (method, want_mid) in [("classic", 0.5000), ("smooth", 0.3021)] {
        let mut s = mask_doc("rgb", 32);
        let p = paint(&mut s, json!({"colors": ["#000000", "#ffffff"], "method": method}));
        let mid = sample_x(&s, &p, 400);
        assert!((mid - want_mid).abs() <= TOL, "{method} mid: got {mid}, want {want_mid}");
        assert!((sample_x(&s, &p, 100) - 0.0).abs() <= TOL, "{method} black end");
        assert!((sample_x(&s, &p, 700) - 1.0).abs() <= TOL, "{method} white end");
    }
}

/// The Smooth retune bends the ramp between stops; it leaves the stops' own levels where Classic puts them.
#[test]
fn smooth_ramps_keep_their_stop_levels() {
    for hex in ["#808080", "#ff0000"] {
        let mut classic = mask_doc("rgb", 32);
        let level = flat(&mut classic, hex, true);

        let mut s = mask_doc("rgb", 32);
        let p = paint(&mut s, json!({"colors": [hex, hex], "method": "smooth"}));
        for x in [100, 400, 700] {
            let got = sample_x(&s, &p, x);
            assert!((got - level).abs() <= TOL, "{hex} flat Smooth at x {x}: got {got}, Classic level {level}");
        }

        let mut ramp = mask_doc("rgb", 32);
        let p = paint(&mut ramp, json!({"colors": [hex, "#ffffff"], "method": "smooth"}));
        let start = sample_x(&ramp, &p, 100);
        assert!((start - level).abs() <= TOL, "{hex}→white Smooth start: got {start}, Classic level {level}");
        assert!((sample_x(&ramp, &p, 700) - 1.0).abs() <= TOL, "{hex}→white Smooth white end");
    }
}

/// An opacity stop cuts the ramp into extra stops; their levels stay on the line between the
/// converted colour stops.
#[test]
fn a_transparency_ramp_does_not_bend_the_levels() {
    let ramp = |end_opacity: u32, extra: Value| {
        let mut s = mask_doc("rgb", 32);
        let mut p = json!({"transparency": [[0, 100], [1, end_opacity]]});
        for (k, v) in extra.as_object().unwrap() {
            p[k] = v.clone();
        }
        let p = paint(&mut s, p);
        [175, 250, 325, 400, 475, 550, 625].map(|x| sample_x(&s, &p, x))
    };
    for colours in [json!({"colors": ["#000000", "#ffffff"]}), json!({"stops": [[0, "#000000"], [1, "#ffffff"]]})] {
        // 99 % at one end moves a level by at most 0.01.
        for (opaque, faded) in ramp(100, colours.clone()).into_iter().zip(ramp(99, colours.clone())) {
            assert!((opaque - faded).abs() <= 0.01 + TOL, "{colours}: opaque {opaque}, faded {faded}");
        }
    }
}

#[test]
fn eight_and_sixteen_bit_masks_keep_today() {
    for depth in [8u32, 16] {
        let mut s = mask_doc("rgb", depth);
        let got = flat(&mut s, "#808080", true);
        // The working gray of the encoded colour (#17548: 128 stores 105, red 107), not the
        // 32-bit path's level for linear-light stop values.
        assert!((got - 105.0 / 255.0).abs() <= 0.01, "rgb{depth} grey128: {got}");

        let mut red = mask_doc("rgb", depth);
        let r = flat(&mut red, "#ff0000", true);
        assert!((r - 107.0 / 255.0).abs() <= 0.01, "rgb{depth} red: {r}");
    }
}
