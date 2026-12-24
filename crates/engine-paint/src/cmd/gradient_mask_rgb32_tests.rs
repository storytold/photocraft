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

/// Smooth bends the ramp between stops; it leaves the stops' own levels where Classic puts them.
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

/// Black → white at x = 100, 130, …, 700 in the reference application: the 16-bit mask divided by
/// 65535, which its 32-bit mask repeats within 0.0001.
const SMOOTH: [f32; 21] = [
    0.0000, 0.0007, 0.0080, 0.0284, 0.0510, 0.0801, 0.1153, 0.1560, 0.2013, 0.2505, 0.3021, 0.3577, 0.4195, 0.4865, 0.5584, 0.6340, 0.7120, 0.7907, 0.8673,
    0.9392, 1.0000,
];
const PERCEPTUAL: [f32; 21] = [
    0.0000, 0.0000, 0.0039, 0.0187, 0.0384, 0.0636, 0.0963, 0.1367, 0.1845, 0.2399, 0.3021, 0.3701, 0.4430, 0.5189, 0.5973, 0.6756, 0.7522, 0.8252, 0.8919,
    0.9509, 1.0000,
];
const LINEAR: [f32; 21] = [
    0.0000, 0.1294, 0.2055, 0.2737, 0.3380, 0.3995, 0.4584, 0.5152, 0.5693, 0.6213, 0.6710, 0.7179, 0.7623, 0.8036, 0.8421, 0.8774, 0.9095, 0.9380, 0.9626,
    0.9834, 1.0000,
];

fn drag(depth: u32, gray: Option<&str>, extra: Value) -> Vec<f32> {
    let mut s = mask_doc("rgb", depth);
    if let Some(gray) = gray {
        s.execute("edit.colorSettings", json!({"workingGray": gray})).unwrap();
    }
    let p = paint(&mut s, extra);
    (100..=700).map(|x| sample_x(&s, &p, x)).collect()
}

/// The largest distance of `got` from `want`, whose values are evenly spread over the drag.
fn worst(got: &[f32], want: &[f32]) -> f32 {
    let step = (got.len() - 1) / (want.len() - 1);
    want.iter().enumerate().map(|(i, w)| (got[i * step] - w).abs()).fold(0.0, f32::max)
}

#[test]
fn deep_masks_store_the_whole_measured_ramp_in_both_modes_and_depths() {
    for (method, want) in [("smooth", &SMOOTH), ("perceptual", &PERCEPTUAL), ("linear", &LINEAR)] {
        for classic in [true, false] {
            let row = |depth| drag(depth, None, json!({"colors": ["#000000", "#ffffff"], "method": method, "classic": classic}));
            let (deep, float) = (row(16), row(32));
            for (depth, got) in [(16, &deep), (32, &float)] {
                let off = worst(got, want);
                assert!(off <= TOL, "{method}, classic {classic}, {depth} bit: {off} off the measured row");
                assert!(got.windows(2).all(|w| w[0] <= w[1]), "{method} {depth} bit falls somewhere");
            }
            for (x, (a, b)) in deep.iter().zip(&float).enumerate() {
                assert!((a - b).abs() <= 0.0002, "{method} at x {}: 16 bit {a}, 32 bit {b}", x + 100);
            }
        }
    }
}

/// The dark end keeps its shape at either end of the drag.
#[test]
fn white_to_black_is_black_to_white_backwards() {
    let mut got = drag(32, None, json!({"colors": ["#ffffff", "#000000"], "method": "smooth"}));
    got.reverse();
    let off = worst(&got, &SMOOTH);
    assert!(off <= 2.0 * TOL, "{off} off the mirrored row");
}

/// Primaries are the same number as sRGB or as linear light, so both depths store one level; the
/// reference application's 8-bit mask stores green at 211 (#17548).
#[test]
fn a_green_stop_is_the_16_bit_level_as_a_fraction() {
    let green = |depth| drag(depth, None, json!({"colors": ["#00ff00", "#00ff00"], "method": "smooth"}))[300];
    assert!((green(16) - green(32)).abs() <= 0.0002, "16 bit {}, 32 bit {}", green(16), green(32));
    assert!((green(32) - 211.0 / 255.0).abs() <= 0.5 / 255.0 + TOL, "green {}", green(32));
}

/// Measured with the Gray Gamma 2.2 working space at x = 100, 160, …, 700. None of the values the
/// ramp is built from come from these colours or this gray space.
#[test]
fn grey_and_colour_ramps_follow_the_measured_rows_in_another_gray_space() {
    let rows = [
        (16, ["#000000", "#808080"], [0.0000, 0.0157, 0.0475, 0.0904, 0.1404, 0.1935, 0.2508, 0.3143, 0.3808, 0.4451, 0.4980]),
        (16, ["#808080", "#ffffff"], [0.4980, 0.5342, 0.5806, 0.6321, 0.6853, 0.7375, 0.7907, 0.8470, 0.9038, 0.9571, 1.0000]),
        (32, ["#000000", "#808080"], [0.0000, 0.0230, 0.0697, 0.1327, 0.2061, 0.2839, 0.3681, 0.4614, 0.5589, 0.6532, 0.7310]),
        (32, ["#808080", "#ffffff"], [0.7310, 0.7514, 0.7773, 0.8057, 0.8346, 0.8627, 0.8910, 0.9207, 0.9503, 0.9779, 1.0000]),
        (32, ["#ff0000", "#0000ff"], [0.5049, 0.4916, 0.4743, 0.4547, 0.4339, 0.4126, 0.3898, 0.3639, 0.3356, 0.3061, 0.2795]),
        (32, ["#ff0000", "#ffffff"], [0.5049, 0.5411, 0.5873, 0.6384, 0.6911, 0.7426, 0.7950, 0.8503, 0.9060, 0.9581, 1.0000]),
    ];
    for (depth, colors, want) in rows {
        let off = worst(&drag(depth, Some("gray-gamma-2.2"), json!({"colors": colors, "method": "smooth"})), &want);
        assert!(off <= TOL, "{colors:?} {depth} bit: {off} off the measured row");
    }
}

/// Stops away from the ends, a hard step and a faded end keep the colours' levels.
#[test]
fn inner_stops_hard_steps_and_fades_keep_their_levels() {
    let inner = drag(32, None, json!({"stops": [[0.25, "#000000"], [0.5, "#000000"], [0.5, "#ffffff"], [0.75, "#ffffff"]], "method": "smooth"}));
    assert!(inner[..298].iter().all(|v| *v <= TOL) && inner[303..].iter().all(|v| *v >= 1.0 - TOL), "hard step is not hard");

    let ramp = |end: u32| drag(32, None, json!({"stops": [[0, "#000000"], [1, "#ffffff"]], "transparency": [[0, 100], [1, end]], "method": "smooth"}));
    for (x, (opaque, faded)) in ramp(100).into_iter().zip(ramp(99)).enumerate() {
        assert!((opaque - faded).abs() <= 0.01 + TOL, "x {}: opaque {opaque}, faded {faded}", x + 100);
    }
}

/// Opacity stops closer together than the colours' samples still fade the paint, and an opacity
/// change outside the colour stops counts.
#[test]
fn a_narrow_opacity_notch_and_a_fade_outside_the_colour_stops_reach_the_mask() {
    // Between two of the 96 colour samples (32/96 and 33/96), and wide enough for one pixel to hit.
    let notch = json!([[0, 100], [0.3372, 100], [0.3392, 0], [0.3412, 100], [1, 100]]);
    for depth in [16, 32] {
        for method in ["smooth", "linear"] {
            let row = drag(depth, None, json!({"stops": [[0, "#000000"], [1, "#000000"]], "transparency": notch, "method": method}));
            assert!(row[204] > 0.5, "{method} {depth} bit: the notch at x 304 is painted over: {}", row[204]);
            assert!(row[194] <= TOL && row[214] <= TOL, "{method} {depth} bit: the notch is wider than its stops");
        }
        for method in ["smooth", "linear"] {
            let inset = json!({"stops": [[0.4, "#000000"], [0.6, "#000000"]], "transparency": [[0, 0], [0.4, 100], [0.6, 100], [1, 0]], "method": method});
            let row = drag(depth, None, inset);
            assert!(row[300] <= TOL && row[60] > row[180] && row[540] > row[420] && row[180] > TOL, "{method} {depth} bit: no fade outside the stops");
        }
    }
}

/// A 16-bit mask reads its colour stops through the document's profile, as the 8-bit mask does.
#[test]
fn a_wide_gamut_document_keeps_its_own_stop_levels() {
    let red = |depth: u32, space: &str| {
        let mut s = crate::session();
        s.execute("edit.colorSettings", json!({"workingRgb": space})).unwrap();
        s.execute("file.new", json!({"width": 800, "height": 16, "mode": "rgb", "depth": depth, "background": "transparent"})).unwrap();
        s.execute("layer.layerMask.revealAll", json!({})).unwrap();
        let p = paint(&mut s, json!({"colors": ["#ff0000", "#ff0000"], "method": "smooth"}));
        sample_x(&s, &p, 400)
    };
    let (deep, eight) = (red(16, "prophoto-compat"), red(8, "prophoto-compat"));
    assert!((deep - eight).abs() <= 1.0 / 255.0 + TOL, "16 bit {deep}, 8 bit {eight}");
    assert!((deep - red(16, "srgb")).abs() > 0.01, "the document's profile makes no difference");
}

/// One step of the Smoothness slider moves no level much.
#[test]
fn smoothness_99_stays_close_to_100() {
    for method in ["smooth", "perceptual", "linear"] {
        for depth in [16, 32] {
            let row = |smoothness: u32| drag(depth, None, json!({"colors": ["#000000", "#ffffff"], "method": method, "smoothness": smoothness}));
            let off = worst(&row(99), &row(100));
            assert!(off <= 0.005, "{method} {depth} bit: {off} between Smoothness 99 and 100");
        }
    }
}

/// Two colour stops 0.5 % apart are 300 pixels of a long drag: they keep the Smooth curve.
#[test]
fn a_short_segment_of_a_long_drag_keeps_the_smooth_curve() {
    for depth in [16, 32] {
        let row = drag(depth, None, json!({"from": [-23750, 8], "to": [36250, 8], "stops": [[0.4, "#000000"], [0.405, "#ffffff"]], "method": "smooth"}));
        // The segment covers x 250 to 550.
        assert!((row[300] - SMOOTH[10]).abs() <= 0.01, "{depth} bit midpoint: {}", row[300]);
        assert!(row[149] <= TOL && row[451] >= 1.0 - TOL, "{depth} bit: the ends moved");
    }
}

/// Hundreds of colour stops are thinned for the rasterizer; a hard step among them stays hard.
#[test]
fn a_hard_step_among_hundreds_of_stops_stays_hard() {
    let mut stops: Vec<Value> = (0..=300).map(|i| json!([i as f32 / 600.0, "#000000"])).collect();
    stops.extend((300..=600).map(|i| json!([i as f32 / 600.0, "#ffffff"])));
    for depth in [16, 32] {
        let row = drag(depth, None, json!({"stops": stops, "method": "smooth"}));
        assert!(row[..298].iter().all(|v| *v <= TOL) && row[303..].iter().all(|v| *v >= 1.0 - TOL), "{depth} bit: the step is not hard");
    }
}

/// Two opacity stops at one position are a step: the paint stops there, not over the next samples,
/// whichever way the colours are interpolated.
#[test]
fn an_opacity_step_stays_a_step_in_the_mask() {
    let methods = [("smooth", 100), ("smooth", 50), ("linear", 100), ("perceptual", 100), ("linear", 0)];
    for depth in [16, 32] {
        for (method, smoothness) in methods {
            for transparency in [json!([[0, 100], [0.5, 100], [0.5, 0], [1, 0]]), json!([[0, 0], [0.5, 0], [0.5, 100], [1, 100]])] {
                let extra = json!({"stops": [[0, "#000000"], [1, "#000000"]], "transparency": transparency, "method": method, "smoothness": smoothness});
                let row = drag(depth, None, extra);
                let (left, right) = (&row[..296], &row[304..]);
                let painted_left = transparency[0][1] == 100;
                let (painted, bare) = if painted_left { (left, right) } else { (right, left) };
                let ok = painted.iter().all(|v| *v <= TOL) && bare.iter().all(|v| *v >= 1.0 - TOL);
                assert!(ok, "{depth} bit {method} {smoothness} {transparency}: the step is smeared");
            }
        }
    }
}

/// Coincident colour stops are no curve: they don't take samples from a segment that has one.
#[test]
fn coincident_stops_do_not_thin_the_samples_of_a_short_segment() {
    let mut crowded: Vec<Value> = (0..47).map(|_| json!([0, "#000000"])).collect();
    crowded.extend([json!([0.4, "#000000"]), json!([0.405, "#ffffff"]), json!([1, "#ffffff"])]);
    let plain = json!([[0, "#000000"], [0.4, "#000000"], [0.405, "#ffffff"], [1, "#ffffff"]]);
    for depth in [16, 32] {
        let (many, few) = (drag(depth, None, json!({"stops": crowded, "method": "smooth"})), drag(depth, None, json!({"stops": plain, "method": "smooth"})));
        assert!(worst(&many, &few) <= TOL, "{depth} bit: {} off the plain stops", worst(&many, &few));
    }
}

/// A segment so short that its samples round onto its ends keeps the stop's colour at the end.
#[test]
fn a_segment_narrower_than_a_float_step_ends_on_its_stop() {
    for depth in [16, 32] {
        let row = drag(depth, None, json!({"to": [400.0, 8.0], "stops": [[0.99999994, "#000000"], [1, "#ffffff"]], "method": "linear", "smoothness": 0}));
        // The drag ends at x 400: everything beyond it is the last stop.
        assert!(row[100] <= TOL && row[400] >= 1.0 - TOL, "{depth} bit: past the end the mask is {}", row[400]);
    }
}
