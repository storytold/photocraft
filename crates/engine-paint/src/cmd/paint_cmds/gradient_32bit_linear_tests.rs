//! #17541 at the command: which gradients a 32-bit document holds in linear light, and which
//! keep the ramp as the 8-bit document holds it.

use photocraft_raster::Surface;
use serde_json::{Value, json};

/// The reference application's values at every tenth of a black → white Linear gradient, 32-bit,
/// dither off.
const SMOOTH: [f32; 11] = [0.0, 0.0, 0.006, 0.023, 0.062, 0.125, 0.221, 0.363, 0.554, 0.781, 1.0];
const PERCEPTUAL: [f32; 11] = [0.0, 0.0, 0.003, 0.017, 0.053, 0.125, 0.243, 0.409, 0.610, 0.820, 1.0];
const LINEAR_AND_CLASSIC: [f32; 11] = [0.0, 0.064, 0.152, 0.258, 0.376, 0.5, 0.624, 0.742, 0.848, 0.936, 1.0];

const TENTHS: [i32; 11] = [100, 160, 220, 280, 340, 400, 460, 520, 580, 640, 700];

/// The layer a black → white Linear gradient with the params `extra` painted from (100, 300) to
/// (700, 300), dither off, in a new 800 × 600 document.
fn surface(mode: &str, depth: u32, extra: Value) -> Surface {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 800, "height": 600, "mode": mode, "depth": depth, "background": "transparent"})).unwrap();
    let mut p = json!({"from": [100, 300], "to": [700, 300], "colors": ["#000000", "#ffffff"], "dither": false});
    for (k, v) in extra.as_object().expect("an object of params") {
        p[k] = v.clone();
    }
    s.execute("paint.gradient", p).unwrap();
    let st = s.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().surface().expect("a pixel layer").clone()
}

fn tenths(surface: &Surface) -> [f32; 11] {
    TENTHS.map(|x| surface.rgba(x, 300)[0])
}

fn within(got: [f32; 11], want: [f32; 11], what: &str) {
    for (i, (g, w)) in got.iter().zip(want).enumerate() {
        assert!((g - w).abs() <= 0.005, "{what}, tenth {i}: {g}, expected {w} within 0.005");
    }
}

#[test]
fn a_32_bit_rgb_and_gray_document_holds_each_method_s_black_to_white_ramp_in_linear_light() {
    for mode in ["rgb", "gray"] {
        for (method, ramp) in [("smooth", SMOOTH), ("perceptual", PERCEPTUAL), ("linear", LINEAR_AND_CLASSIC), ("classic", LINEAR_AND_CLASSIC)] {
            within(tenths(&surface(mode, 32, json!({"method": method}))), ramp, &format!("{mode} 32, {method}"));
        }
    }
}

#[test]
fn swapping_black_and_white_matches_reverse_in_a_32_bit_document() {
    for mode in ["rgb", "gray"] {
        for (method, smoothness) in [("linear", 100), ("classic", 100), ("perceptual", 100), ("smooth", 100), ("smooth", 50)] {
            for reverse in [false, true] {
                let mut params = json!({"method": method, "smoothness": smoothness, "reverse": !reverse});
                let expected = tenths(&surface(mode, 32, params.clone()));
                params["colors"] = json!(["#ffffff", "#000000"]);
                params["reverse"] = json!(reverse);
                assert_eq!(tenths(&surface(mode, 32, params)), expected, "{mode} {method} {smoothness}, reverse {reverse}");
            }
        }
    }
}

#[test]
fn white_to_black_stripes_holds_the_first_colour_until_the_second_stop() {
    let stripes = surface("rgb", 32, json!({"method": "stripes", "colors": ["#ffffff", "#000000"]}));
    assert_eq!(stripes.rgba(400, 300), stripes.rgba(100, 300));
    assert!(stripes.rgba(400, 300)[0] > stripes.rgba(701, 300)[0]);
}

#[test]
fn linear_and_classic_are_one_ramp_in_a_32_bit_document() {
    // Every pixel of the row, not only the tenths the reference was read at.
    let linear = surface("rgb", 32, json!({"method": "linear"}));
    let classic = surface("rgb", 32, json!({"method": "classic"}));
    for x in 0..800 {
        assert_eq!(linear.rgba(x, 300), classic.rgba(x, 300), "x {x}");
    }
}

#[test]
fn sixteen_bit_documents_hold_the_ramp_that_eight_bit_ones_do() {
    // Linear light is a 32-bit matter: at 8 and 16 bits every method holds the same encoded ramp.
    for method in ["smooth", "perceptual", "linear", "classic"] {
        let shallow = tenths(&surface("rgb", 8, json!({"method": method})));
        let deep = tenths(&surface("rgb", 16, json!({"method": method})));
        for (i, (code, value)) in shallow.iter().zip(deep).enumerate() {
            assert!((code - value).abs() <= 1.0 / 255.0, "{method}, tenth {i}: {code} at 8 bits, {value} at 16 bits");
        }
    }
}

#[test]
fn colour_stops_and_the_other_documents_hold_what_the_8_bit_document_holds() {
    // The ramp between two colour stops, CMYK and Lab, a stop that is not opaque, and no method:
    // 32 bits holds the ramp as 8 bits holds it, not in linear light.
    let blue = json!({"colors": ["#accbee", "#ffffff"], "method": "smooth"});
    for (mode, extra) in [
        ("rgb", blue),
        ("cmyk", json!({"method": "smooth"})),
        ("lab", json!({"method": "smooth"})),
        ("rgb", json!({"method": "smooth", "colors": ["#000000", "#ffffff80"]})),
        ("rgb", json!({})),
    ] {
        let deep = surface(mode, 32, extra.clone());
        let encoded = surface(mode, 8, extra.clone());
        for x in TENTHS {
            for c in 0..4 {
                assert!((deep.rgba(x, 300)[c] - encoded.rgba(x, 300)[c]).abs() <= 0.01, "{mode} {extra}, x {x}: 32 bits holds what 8 bits holds");
            }
        }
    }
    // The reference's Blue_01 first stop (172, 203, 238) lands as its codes.
    let first = surface("rgb", 32, json!({"colors": ["#accbee", "#ffffff"], "method": "smooth"})).rgba(100, 300);
    for (got, want) in first.into_iter().take(3).zip([172.0 / 255.0, 203.0 / 255.0, 238.0 / 255.0]) {
        assert!((got - want).abs() <= 0.002, "the first stop: {got}, expected {want} within 0.002");
    }
}

#[test]
fn smoothness_below_100_holds_its_baked_ramp_in_linear_light() {
    // The table was measured at Smoothness 100: a lower Smoothness converts the ramp the 8-bit
    // document holds, so it follows the Smoothness param without jumping away at 99 (#23963).
    let measured = tenths(&surface("rgb", 32, json!({"method": "smooth", "smoothness": 100})));
    within(measured, SMOOTH, "rgb 32, smooth at 100");
    let near = tenths(&surface("rgb", 32, json!({"method": "smooth", "smoothness": 99})));
    for (i, (n, m)) in near.iter().zip(measured).enumerate() {
        assert!((n - m).abs() <= 0.02, "tenth {i}: Smoothness 99 gives {n}, Smoothness 100 gives {m}");
    }
    for smoothness in [0, 50, 99] {
        let params = json!({"method": "smooth", "smoothness": smoothness});
        let (deep, encoded) = (tenths(&surface("rgb", 32, params.clone())), tenths(&surface("rgb", 8, params)));
        for (i, (d, e)) in deep.iter().zip(encoded).enumerate() {
            let want = photocraft_color::convert::srgb_to_linear(e);
            assert!((d - want).abs() <= 0.01, "Smoothness {smoothness}, tenth {i}: {d} at 32 bits, {e} at 8 bits is {want} in linear light");
        }
    }
}
