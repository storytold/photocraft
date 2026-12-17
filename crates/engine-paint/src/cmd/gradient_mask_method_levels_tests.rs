//! #17547: a black → white gradient on an RGB document's 8-bit layer mask stores the reference
//! application's levels for each `method` (spec `gradient-tool-mask-values.md` §4.2).

use serde_json::{Value, json};

const SMOOTH: [f32; 21] = [0., 0., 2., 7., 13., 20., 29., 40., 51., 64., 77., 91., 107., 124., 142., 162., 182., 202., 221., 240., 255.];
const PERCEPTUAL: [f32; 21] = [0., 0., 1., 5., 10., 16., 25., 35., 47., 61., 77., 94., 113., 132., 152., 172., 192., 210., 227., 242., 255.];
const LINEAR: [f32; 21] = [0., 33., 52., 70., 86., 102., 117., 131., 145., 158., 171., 183., 194., 205., 215., 224., 232., 239., 245., 251., 255.];
const CLASSIC: [f32; 21] = [0., 7., 16., 27., 39., 52., 66., 81., 96., 112., 128., 143., 159., 174., 189., 203., 216., 228., 239., 248., 255.];
/// Red → blue, Gradient mode, Smooth.
const RED_BLUE: [f32; 21] = [76., 74., 72., 69., 66., 64., 61., 58., 55., 52., 50., 47., 45., 42., 40., 37., 35., 33., 31., 29., 28.];

const BLACK_WHITE: &str = r##"[[0, "#000000"], [1, "#ffffff"]]"##;

/// The levels at x = 100 + 30·i of a (100,10) → (700,10) drag, dither off, on `target`.
fn row(depth: u8, target: &str, extra: Value) -> Vec<f32> {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 800, "height": 20, "mode": "rgb", "depth": depth, "background": "white"})).unwrap();
    if target == "mask" {
        s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    }
    let mut p = json!({"from": [100, 10], "to": [700, 10], "dither": false, "target": target});
    for (k, v) in extra.as_object().unwrap() {
        p[k] = v.clone();
    }
    s.execute("paint.gradient", p.clone()).unwrap();
    let st = s.active().unwrap();
    let surface = crate::channel_cmds::read_target_surface(&st.doc, st.active_layer, &p).unwrap();
    (0..21).map(|i| surface.pixel(100 + 30 * i, 10)[0] * 255.0).collect()
}

fn stops(json_text: &str) -> Value {
    serde_json::from_str(json_text).unwrap()
}

fn assert_row(got: &[f32], want: &[f32; 21], what: &str) {
    for (i, (g, w)) in got.iter().zip(want).enumerate() {
        assert!((g - w).abs() <= 2.0, "{what} at x={}: {g:.1}, measured {w} (row {got:.0?})", 100 + 30 * i);
    }
}

#[test]
fn black_to_white_on_a_mask_stores_each_methods_measured_levels_in_both_modes() {
    for classic in [true, false] {
        for (method, want) in [("smooth", &SMOOTH), ("perceptual", &PERCEPTUAL), ("linear", &LINEAR), ("classic", &CLASSIC)] {
            let got = row(8, "mask", json!({"stops": stops(BLACK_WHITE), "method": method, "classic": classic}));
            assert_row(&got, want, &format!("{method}, classic {classic}"));
        }
    }
}

#[test]
fn red_to_blue_smooth_in_gradient_mode_falls_steadily_on_a_mask() {
    let got = row(8, "mask", json!({"stops": stops(r##"[[0, "#ff0000"], [1, "#0000ff"]]"##), "method": "smooth", "classic": false}));
    assert_row(&got, &RED_BLUE, "red → blue");
    assert!(got.windows(2).all(|w| w[1] <= w[0]), "red → blue rises somewhere: {got:.0?}");
}

#[test]
fn pixel_layers_16_bit_masks_and_stripes_keep_their_ramps() {
    // On pixels the same Smooth ramp stays the RGB one: brighter than the mask's at the midpoint.
    let smooth = json!({"stops": stops(BLACK_WHITE), "method": "smooth"});
    let mask = row(8, "mask", smooth.clone());
    let pixels = row(8, "pixels", smooth.clone());
    assert!(pixels[10] > mask[10] + 15.0, "pixel midpoint {} vs mask {}", pixels[10], mask[10]);
    // A 16-bit mask was not measured: it keeps the RGB ramp's luma, as the 8-bit pixels show it.
    let deep = row(16, "mask", smooth);
    for (i, (d, p)) in deep.iter().zip(&pixels).enumerate() {
        assert!((d - p).abs() <= 2.0, "16-bit mask at x={}: {d:.1}, pixel ramp {p:.1}", 100 + 30 * i);
    }
    // Stripes: each stop's level up to the next, no grey in between.
    let stripes = row(8, "mask", json!({"stops": stops(BLACK_WHITE), "method": "stripes"}));
    assert!(stripes.iter().all(|v| *v == 0.0 || *v == 255.0), "stripes {stripes:.0?}");
}
