//! #30324: High Pass on a 16-bit Lab layer keeps a and b neutral, but with only a or b targeted
//! in the Channels panel (not measured) it keeps its earlier result.
use serde_json::{Value, json};

const NEUTRAL: f32 = 128.0 / 255.0;
const STEP16: f32 = 2.0 / 65535.0;

/// Stored L, a, b of the Background of a flat black 16-bit Lab document after High Pass.
fn high_pass(target: Option<Value>) -> [f32; 3] {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 16, "mode": "lab", "depth": 16, "background": "black"})).unwrap();
    let mut p = json!({"radius": 3});
    if let Some(t) = target {
        p["target"] = t;
    }
    s.execute("filter.other.highPass", p).unwrap();
    let st = s.active().unwrap();
    let px = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().pixel(8, 8);
    [px[0], px[1], px[2]]
}

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < STEP16
}

#[test]
fn all_channels_get_the_lab_middle() {
    let [l, a, b] = high_pass(None);
    assert!(near(l, 0.5) && near(a, NEUTRAL) && near(b, NEUTRAL), "{l} {a} {b}");
}

#[test]
fn only_a_or_only_b_targeted_keeps_the_earlier_half_middle() {
    let [l, a, b] = high_pass(Some(json!({"colors": [1]})));
    assert!(near(l, 0.0) && near(a, 0.5) && near(b, NEUTRAL), "a only: {l} {a} {b}");
    let [l, a, b] = high_pass(Some(json!({"colors": [2]})));
    assert!(near(l, 0.0) && near(a, NEUTRAL) && near(b, 0.5), "b only: {l} {a} {b}");
}

#[test]
fn only_lightness_targeted_is_unchanged_by_the_middle() {
    let [l, a, b] = high_pass(Some(json!({"colors": [0]})));
    assert!(near(l, 0.5) && near(a, NEUTRAL) && near(b, NEUTRAL), "{l} {a} {b}");
}

/// Every colour channel targeted is the composite: the Lab middle applies.
#[test]
fn all_three_colour_channels_targeted_match_no_target() {
    let [l, a, b] = high_pass(Some(json!({"colors": [0, 1, 2]})));
    assert!(near(l, 0.5) && near(a, NEUTRAL) && near(b, NEUTRAL), "{l} {a} {b}");
}
