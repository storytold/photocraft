//! #18672: a Gradient on a 32-bit Grayscale layer mask stores linear-light values.

use serde_json::{Value, json};

const TOL: f32 = 0.002;

const SMOOTH: [f32; 21] = [
    0.0000, 0.0000, 0.0005, 0.0021, 0.0057, 0.0125, 0.0235, 0.0397, 0.0618, 0.0903, 0.1250, 0.1676, 0.2211, 0.2860, 0.3635, 0.4532, 0.5543, 0.6650, 0.7810,
    0.8968, 1.0000,
];

const PERCEPTUAL: [f32; 21] = [
    0.0000, 0.0000, 0.0002, 0.0012, 0.0035, 0.0083, 0.0172, 0.0315, 0.0531, 0.0838, 0.1250, 0.1779, 0.2431, 0.3200, 0.4085, 0.5061, 0.6098, 0.7163, 0.8199,
    0.9163, 1.0000,
];

const OPACITY_50: [f32; 11] = [0.4980, 0.4981, 0.4983, 0.4991, 0.5009, 0.5043, 0.5098, 0.5180, 0.5290, 0.5434, 0.5608];

const TRANSPARENCY: [f32; 11] = [0.0000, 0.1033, 0.2193, 0.3354, 0.4461, 0.5473, 0.6370, 0.7145, 0.7794, 0.8329, 0.8755];

fn mask_doc(mode: &str, depth: u32) -> crate::Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 800, "height": 16, "mode": mode, "depth": depth, "background": "transparent"})).unwrap();
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    s
}

fn paint(s: &mut crate::Session, extra: Value) -> Value {
    let mut p = json!({
        "from": [100, 8],
        "to": [700, 8],
        "colors": ["#000000", "#ffffff"],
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

fn sample(s: &crate::Session, p: &Value) -> Vec<f32> {
    let st = s.active().unwrap();
    let surface = crate::channel_cmds::read_target_surface(&st.doc, st.active_layer, p).unwrap();
    (0..21).map(|i| surface.pixel(100 + 30 * i, 8)[0]).collect()
}

fn assert_row(got: &[f32], want: &[f32], label: &str) {
    assert_eq!(got.len(), want.len(), "{label}: length");
    for (i, (&g, &w)) in got.iter().zip(want).enumerate() {
        assert!((g - w).abs() <= TOL, "{label} x={}: got {g}, want {w}", 100 + 30 * i);
    }
}

fn assert_rising_to_one(got: &[f32], label: &str) {
    assert!((got[got.len() - 1] - 1.0).abs() <= TOL, "{label}: end {got:?}");
    assert!(got.windows(2).all(|w| w[0] <= w[1] + TOL), "{label}: not rising {got:?}");
}

#[test]
fn smooth_black_to_white_matches_oracle() {
    let mut s = mask_doc("gray", 32);
    let p = paint(&mut s, json!({"method": "smooth"}));
    assert_row(&sample(&s, &p), &SMOOTH, "smooth");
}

#[test]
fn perceptual_black_to_white_matches_oracle() {
    let mut s = mask_doc("gray", 32);
    let p = paint(&mut s, json!({"method": "perceptual"}));
    assert_row(&sample(&s, &p), &PERCEPTUAL, "perceptual");
}

#[test]
fn classic_and_linear_match_rgb32_classic() {
    let mut gray = mask_doc("gray", 32);
    let classic_p = paint(&mut gray, json!({"method": "classic"}));
    let classic = sample(&gray, &classic_p);

    let mut gray_linear = mask_doc("gray", 32);
    let linear_p = paint(&mut gray_linear, json!({"method": "linear"}));
    let linear = sample(&gray_linear, &linear_p);
    assert_row(&linear, &classic, "linear vs classic");

    let mut rgb = mask_doc("rgb", 32);
    let rgb_p = paint(&mut rgb, json!({"method": "classic"}));
    let rgb_classic = sample(&rgb, &rgb_p);
    assert_row(&classic, &rgb_classic, "gray32 classic vs rgb32 classic");

    assert!((classic[10] - 0.5).abs() <= TOL, "classic mid {}", classic[10]);
    assert!((classic[0] - 0.0287).abs() <= 0.01 || classic[0] < 0.05, "classic start {}", classic[0]);
    assert!((classic[20] - 0.9713).abs() <= 0.01 || classic[20] > 0.95, "classic end {}", classic[20]);
}

#[test]
fn half_opacity_black_to_white_over_white_mask() {
    let mut s = mask_doc("gray", 32);
    let p = paint(&mut s, json!({"method": "smooth", "opacity": 50.0}));
    let got = sample(&s, &p);
    assert_row(&got[..11], &OPACITY_50, "opacity 50% head");
    assert_rising_to_one(&got, "opacity 50%");
}

#[test]
fn black_transparency_fade_matches_oracle() {
    let mut s = mask_doc("gray", 32);
    let p = paint(
        &mut s,
        json!({
            "method": "smooth",
            "colors": ["#000000", "#000000"],
            "transparency": [[0, 100], [1, 0]],
        }),
    );
    let got = sample(&s, &p);
    assert_row(&got[..11], &TRANSPARENCY, "transparency head");
    assert_rising_to_one(&got, "transparency");
}

#[test]
fn flat_colour_stops_store_linear_cie_y() {
    let cases = [("#808080", 0.2159), ("#404040", 0.0513), ("#ff0000", 0.2225), ("#0000ff", 0.0606)];
    for (hex, want) in cases {
        let mut s = mask_doc("gray", 32);
        let p = paint(&mut s, json!({"colors": [hex, hex]}));
        let mid = sample(&s, &p)[10];
        assert!((mid - want).abs() <= TOL, "{hex}: got {mid}, want {want}");
    }
}

#[test]
fn rgb32_and_integer_gray_masks_keep_today() {
    // RGB32 Smooth stores the reference grey #18671 measured (midpoint 0.3021), not this item's
    // linear Y; #18671 landed after this test and set that level on purpose.
    let mut rgb = mask_doc("rgb", 32);
    let p = paint(&mut rgb, json!({"method": "smooth"}));
    let mid = sample(&rgb, &p)[10];
    assert!((mid - 0.3021).abs() <= 0.02, "rgb32 smooth mid {mid}");

    for (depth, want) in [(8u32, 77.0 / 255.0), (16, 0.3847)] {
        let mut s = mask_doc("gray", depth);
        let p = paint(&mut s, json!({"method": "smooth"}));
        let mid = sample(&s, &p)[10];
        // An 8-bit mask stores #17547's measured Smooth level (77 at the midpoint; #17547 landed after this test);
        // a 16-bit one, not measured, stays display-referred (~0.38 in 0..1).
        assert!((mid - want).abs() <= 0.02, "gray{depth} smooth mid {mid}");
    }
}

/// Legacy colours with their own alpha still honour an explicit `transparency` list: fully
/// transparent stops leave the mask as it was.
#[test]
fn explicit_transparency_applies_to_legacy_colours_with_alpha() {
    for method in ["smooth", "perceptual"] {
        let mut s = mask_doc("gray", 32);
        let p = paint(&mut s, json!({"method": method, "colors": [[0, 0, 0, 0.5], [0, 0, 0, 0.5]], "transparency": [[0, 0], [1, 0]]}));
        let row = sample(&s, &p);
        assert!(row.iter().all(|v| (v - 1.0).abs() <= TOL), "{method}: mask changed under fully transparent stops {row:?}");
    }
}

/// Opacity stops between the ends count: a black gradient that is transparent in the middle leaves the white mask
/// untouched there and black at both ends, for Smooth and Perceptual alike.
#[test]
fn a_transparent_middle_opacity_stop_is_honoured() {
    for method in ["smooth", "perceptual"] {
        let mut s = mask_doc("gray", 32);
        let p = paint(&mut s, json!({"method": method, "colors": ["#000000", "#000000"], "transparency": [[0, 100], [0.5, 0], [1, 100]]}));
        let row = sample(&s, &p);
        assert!(row[10] > row[0] + 0.5 && row[10] > row[20] + 0.5, "{method}: the middle is not transparent {row:?}");
    }
}

/// Half-alpha legacy colours combined with explicit `transparency` keep the authored colour stops
/// and single-span opacity fade rather than quarter-spaced helper subdivisions.
#[test]
fn legacy_colour_alpha_and_transparency_match_equivalent_opaque_stops() {
    for method in ["smooth", "perceptual"] {
        let mut split = mask_doc("gray", 32);
        let split_p = paint(
            &mut split,
            json!({
                "method": method,
                "colors": [[0.0, 0.0, 0.0, 0.5], [1.0, 1.0, 1.0, 0.5]],
                "transparency": [[0, 50], [1, 50]],
            }),
        );
        let mut opaque = mask_doc("gray", 32);
        let opaque_p = paint(
            &mut opaque,
            json!({
                "method": method,
                "colors": ["#000000", "#ffffff"],
                "transparency": [[0, 25], [1, 25]],
            }),
        );
        assert_row(&sample(&split, &split_p), &sample(&opaque, &opaque_p), method);
    }

    let mut fade_split = mask_doc("gray", 32);
    let fade_split_p = paint(
        &mut fade_split,
        json!({
            "method": "smooth",
            "colors": [[0.0, 0.0, 0.0, 0.5], [0.0, 0.0, 0.0, 0.5]],
            "transparency": [[0, 100], [1, 0]],
        }),
    );
    let mut fade_opaque = mask_doc("gray", 32);
    let fade_opaque_p = paint(
        &mut fade_opaque,
        json!({
            "method": "smooth",
            "colors": ["#000000", "#000000"],
            "transparency": [[0, 50], [1, 0]],
        }),
    );
    assert_row(&sample(&fade_split, &fade_split_p), &sample(&fade_opaque, &fade_opaque_p), "smooth fade");
}

/// Neighbouring stops closer than 1e-6 at the gradient end still reach the final stop's value
/// for pixels at and past `to` (`t = 1`).
#[test]
fn close_endpoint_stops_reach_their_final_value() {
    let pixel_x = |s: &crate::Session, p: &Value, x: i32| {
        let st = s.active().unwrap();
        crate::channel_cmds::read_target_surface(&st.doc, st.active_layer, p).unwrap().pixel(x, 8)[0]
    };
    for method in ["smooth", "perceptual"] {
        let mut op = mask_doc("gray", 32);
        let op_p = paint(
            &mut op,
            json!({
                "method": method,
                "colors": ["#000000", "#000000"],
                "transparency": [[0, 0], [0.9999995, 0], [1, 100]],
            }),
        );
        let (before, end) = (pixel_x(&op, &op_p, 699), pixel_x(&op, &op_p, 701));
        assert!((before - 1.0).abs() <= TOL && end <= TOL, "{method} close opacity endpoint: before={before}, end={end}");

        let mut col = mask_doc("gray", 32);
        let col_p = paint(
            &mut col,
            json!({
                "method": method,
                "colors": Value::Null,
                "stops": [[0, "#ffffff"], [0.9999995, "#ffffff"], [1, "#000000"]],
            }),
        );
        let (before, end) = (pixel_x(&col, &col_p, 699), pixel_x(&col, &col_p, 701));
        assert!((before - 1.0).abs() <= TOL && end <= TOL, "{method} close colour endpoint: before={before}, end={end}");
    }
}

/// Without a `method`, colour alpha and an explicit `transparency` of the same coverage keep the same colour curve:
/// opacity stops must not turn the samples they add between the authored colours into colour stops of their own.
#[test]
fn without_a_method_colour_alpha_and_transparency_keep_the_same_colour_curve() {
    let mut alpha = mask_doc("gray", 32);
    let alpha_p = paint(&mut alpha, json!({"colors": [[0.0, 0.0, 0.0, 0.5], [1.0, 1.0, 1.0, 0.5]]}));
    let mut transparency = mask_doc("gray", 32);
    let transparency_p = paint(&mut transparency, json!({"colors": ["#000000", "#ffffff"], "transparency": [[0, 50], [1, 50]]}));
    assert_row(&sample(&transparency, &transparency_p), &sample(&alpha, &alpha_p), "colours");

    // The same through explicit stops, which take the preset path.
    let mut stops = mask_doc("gray", 32);
    let stops_p = paint(&mut stops, json!({"colors": Value::Null, "stops": [[0, "#000000"], [1, "#ffffff"]], "transparency": [[0, 50], [1, 50]]}));
    assert_row(&sample(&stops, &stops_p), &sample(&alpha, &alpha_p), "stops");
}
