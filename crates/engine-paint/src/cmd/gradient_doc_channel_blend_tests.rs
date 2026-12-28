//! #17542: an 8- or 16-bit Grayscale document blends the Classic gradient in its Gray channel,
//! between the converted end colours, with the chosen method; CMYK keeps the measured ramp's
//! shape (Y and K are 0 from the middle on).

use photocraft_raster::Surface;
use serde_json::{Value, json};

/// The reference application's Gray ink % at every tenth of a black → white gradient drawn from
/// (100, 300) to (700, 300), dither off.
const SMOOTH: [f32; 11] = [100.0, 96.9, 90.6, 82.0, 71.8, 61.2, 49.8, 36.9, 23.5, 10.6, 0.0];
const PERCEPTUAL: [f32; 11] = [100.0, 97.7, 92.6, 84.3, 73.7, 61.2, 47.5, 33.3, 20.0, 8.6, 0.0];

const TENTHS: [i32; 11] = [100, 160, 220, 280, 340, 400, 460, 520, 580, 640, 700];

/// The layer a Classic Linear gradient with `params` painted from (100, 300) to (700, 300),
/// dither off, in a new 800 × 600 document with an empty layer.
fn surface(mode: &str, depth: u32, params: Value) -> Surface {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 800, "height": 600, "mode": mode, "depth": depth, "background": "transparent"})).unwrap();
    let mut p = json!({"from": [100, 300], "to": [700, 300], "style": "linear", "classic": true, "dither": false});
    for (k, v) in params.as_object().expect("an object of params") {
        p[k] = v.clone();
    }
    s.execute("paint.gradient", p).unwrap();
    let st = s.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().surface().expect("a pixel layer").clone()
}

/// Gray ink % (100 = black) at each tenth.
fn gray_ink(surface: &Surface) -> [f32; 11] {
    TENTHS.map(|x| (1.0 - surface.pixel(x, 300)[0]) * 100.0)
}

#[test]
fn red_to_blue_runs_evenly_between_the_converted_greys() {
    // The end colours as the document converts them: red and blue alone, each a solid fill.
    let end = |hex: &str, depth| gray_ink(&surface("gray", depth, json!({"colors": [hex, hex]})))[0];
    for depth in [8, 16] {
        let (red, blue) = (end("#ff0000", depth), end("#0000ff", depth));
        assert!(red < blue, "red converts to a lighter grey than blue: {red} vs {blue}");
        for method in ["smooth", "perceptual", "linear", "classic"] {
            let ink = gray_ink(&surface("gray", depth, json!({"colors": ["#ff0000", "#0000ff"], "method": method})));
            let what = format!("Gray {depth}, {method}: {ink:?}");
            assert!((ink[0] - red).abs() <= 0.5 && (ink[10] - blue).abs() <= 0.5, "{what} starts at red's {red} and ends at blue's {blue}");
            assert!(ink.windows(2).all(|w| w[1] >= w[0] - 0.2), "{what} never dips back");
        }
    }
}

/// #32934: the colours take the grays Edit > Fill paints them with, and the ramp between them is the reference
/// application's.
#[test]
fn red_to_blue_has_the_measured_tones() {
    const MEASURED: [f32; 11] = [129.0, 125.0, 121.0, 116.0, 111.0, 105.0, 99.0, 93.0, 86.0, 78.0, 71.0];
    let filled = |depth: u32, hex: &str| {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 8, "height": 8, "mode": "gray", "depth": depth, "background": "transparent"})).unwrap();
        s.execute("edit.fill", json!({"contents": "color", "color": hex})).unwrap();
        let st = s.active().unwrap();
        st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().pixel(4, 4)[0] * 255.0
    };
    for depth in [8, 16] {
        let level = |params: Value| {
            let ramp = surface("gray", depth, params);
            TENTHS.map(|x| ramp.pixel(x, 300)[0] * 255.0)
        };
        let got = level(json!({"colors": ["#ff0000", "#0000ff"], "method": "smooth"}));
        assert!(got.iter().zip(MEASURED).all(|(g, m)| (g - m).abs() <= 2.0), "Gray {depth}: {got:?}, measured {MEASURED:?}");
        // The ends are Edit > Fill's grays, in every method and also where the gradient fades out.
        let (red, blue) = (filled(depth, "#ff0000"), filled(depth, "#0000ff"));
        for method in ["smooth", "perceptual", "linear", "classic"] {
            for fade in [json!(null), json!([[0, 100], [1, 50]])] {
                let mut params = json!({"stops": [[0, "#ff0000"], [1, "#0000ff"]], "method": method});
                if !fade.is_null() {
                    params["transparency"] = fade.clone();
                }
                let got = level(params);
                assert!((got[0] - red).abs() <= 1.0 && (got[10] - blue).abs() <= 1.0, "Gray {depth}, {method}: {got:?}, Edit > Fill {red} and {blue}");
                // Classic blends the two grays, also where it fades.
                let middle = (red + blue) / 2.0;
                assert!(method != "classic" || (got[5] - middle).abs() <= 1.5, "Gray {depth}, {fade}: {got:?}, halfway is {middle}");
            }
        }
    }
}

#[test]
fn gray_black_to_white_smooth_and_perceptual_follow_the_reference() {
    for depth in [8, 16] {
        for (method, want) in [("smooth", SMOOTH), ("perceptual", PERCEPTUAL)] {
            let got = gray_ink(&surface("gray", depth, json!({"colors": ["#000000", "#ffffff"], "method": method})));
            for (i, (g, w)) in got.iter().zip(want).enumerate() {
                assert!((g - w).abs() <= 0.5, "Gray {depth}, {method}, tenth {i}: {g}, reference {w}");
            }
        }
    }
}

#[test]
fn gray_black_to_white_linear_and_classic_hold_the_rgb_document_s_ramp() {
    for method in ["linear", "classic"] {
        let params = json!({"colors": ["#000000", "#ffffff"], "method": method});
        let gray = surface("gray", 8, params.clone());
        let rgb = surface("rgb", 8, params);
        for x in TENTHS {
            let (g, r) = (gray.pixel(x, 300)[0], rgb.pixel(x, 300)[0]);
            assert!((g - r).abs() <= 1.0 / 255.0, "{method} at x {x}: Gray {g}, RGB {r}");
        }
    }
}

#[test]
fn cmyk_red_to_blue_keeps_yellow_and_black_at_zero_from_the_middle_on() {
    for depth in [8, 16] {
        let inks = surface("cmyk", depth, json!({"colors": ["#ff0000", "#0000ff"], "method": "smooth"}));
        let [c0, _, y0, _] = <[f32; 4]>::try_from(&inks.pixel(100, 300)[..4]).unwrap();
        assert!(y0 > 0.5 && c0 < 0.1, "CMYK {depth}: red end is yellow and magenta, no cyan");
        // From the middle on Y and K are 0 (the middle within 1 %: the working CMYK is not the reference's).
        for x in [400, 460, 520, 580, 640, 700] {
            let px = inks.pixel(x, 300);
            let most = if x == 400 { 0.01 } else { 0.5 / 255.0 };
            assert!(px[2] <= most && px[3] <= most, "CMYK {depth} at x {x}: Y and K are 0, got {px:?}");
        }
    }
}
