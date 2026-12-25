//! A Dodge or Burn stroke that ⌥ swapped from the other tool (`altSwap`) tones as the reference does
//! with Protect Tones off (#12676): much more strongly than the tool's own click. With Protect Tones
//! on, in other formats than 8-bit RGB, and for Burn where the reference wasn't measured, it keeps the
//! tool's own result.

use crate::Session;
use serde_json::{Value, json};

const SIDE: i32 = 60;

/// An 8-bit (or `depth`-bit) RGB document filled with `rgb` (0..255).
fn doc(rgb: [u8; 3], depth: u32) -> Session {
    let mut s = crate::session();
    let c: Vec<f32> = rgb.iter().map(|&v| f32::from(v) / 255.0).collect();
    s.execute("file.new", json!({"width": SIDE, "height": SIDE, "depth": depth, "background": "backgroundColor", "backgroundColor": c})).unwrap();
    s
}

/// One `cmd` click (40 px, hardness 100, plus `extra`) in the middle of a document of `rgb`; the
/// colour there (0..255) and the history step it made.
fn click(rgb: [u8; 3], depth: u32, cmd: &str, extra: &Value) -> ([f32; 3], Option<String>) {
    let mut s = doc(rgb, depth);
    let mut p = json!({"points": [[SIDE / 2, SIDE / 2]], "size": 40, "hardness": 100});
    p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    s.execute(cmd, p).unwrap();
    let d = s.active().unwrap();
    let px = d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap().rgba(SIDE / 2, SIDE / 2);
    ([px[0] * 255.0, px[1] * 255.0, px[2] * 255.0], d.history.undo_label().map(str::to_owned))
}

fn swapped(range: &str, exposure: u32, protect: bool) -> Value {
    json!({"range": range, "exposure": exposure, "protectTones": protect, "altSwap": true})
}

fn assert_near(got: [f32; 3], want: [u8; 3], what: &str) {
    assert!(got.iter().zip(want).all(|(g, w)| (g - f32::from(w)).abs() <= 2.0), "{what}: got {got:?}, expected {want:?} (±2)");
}

const GREY: [u8; 3] = [128; 3];
const RED: [u8; 3] = [200, 40, 40];

#[test]
fn alt_with_burn_dodges_at_the_measured_values_with_protect_tones_off() {
    let cases: [(&str, u32, [u8; 3], [u8; 3]); 8] = [
        ("shadows", 50, GREY, [160; 3]),
        ("shadows", 50, RED, [214, 94, 94]),
        ("shadows", 100, GREY, [192; 3]),
        ("shadows", 100, [0; 3], [128; 3]),
        ("midtones", 50, GREY, [155; 3]),
        ("midtones", 50, RED, [213, 70, 70]),
        ("highlights", 50, GREY, [170; 3]),
        ("highlights", 50, RED, [255, 53, 53]),
    ];
    for (range, exposure, from, want) in cases {
        let (got, step) = click(from, 8, "paint.dodge", &swapped(range, exposure, false));
        assert_near(got, want, &format!("Alt with Burn, {range}/{exposure}, {from:?}"));
        assert_eq!(step.as_deref(), Some("Dodge Tool"));
    }
}

#[test]
fn alt_with_dodge_burns_at_the_measured_values_with_protect_tones_off() {
    let cases: [(&str, [u8; 3], [u8; 3]); 4] =
        [("midtones", GREY, [96; 3]), ("midtones", [32; 3], [18; 3]), ("shadows", GREY, [86; 3]), ("shadows", [32; 3], [0; 3])];
    for (range, from, want) in cases {
        let (got, step) = click(from, 8, "paint.burn", &swapped(range, 50, false));
        assert_near(got, want, &format!("Alt with Dodge, {range}/50, {from:?}"));
        assert_eq!(step.as_deref(), Some("Burn Tool"));
    }
}

/// The tool's own Dodge is much weaker (#12679), so a swapped stroke must not fall back to it at the
/// exposures between and above the measured ones: more Exposure always dodges further.
#[test]
fn a_swapped_dodge_grows_with_exposure() {
    for range in ["shadows", "midtones", "highlights"] {
        let got = [25, 50, 75, 100].map(|exposure| click(GREY, 8, "paint.dodge", &swapped(range, exposure, false)).0[0]);
        assert!(got.windows(2).all(|w| w[0] < w[1]), "{range} at 25/50/75/100 %: {got:?}");
    }
}

/// The tool's own Dodge with Protect Tones off is the measured curve in 8-bit RGB only (#12679); the
/// 16- and 32-bit documents, which weren't measured, keep the tool's own curve.
#[test]
fn an_unprotected_dodge_is_measured_in_8bit_rgb_only() {
    use photocraft_algo::retouch::{ToneRange, dodge_curve, tone_curve};
    for (name, range) in [("shadows", ToneRange::Shadows), ("midtones", ToneRange::Midtones), ("highlights", ToneRange::Highlights)] {
        for exposure in [25_u32, 50, 100] {
            let e = exposure as f32 / 100.0;
            let own = json!({"range": name, "exposure": exposure, "protectTones": false});
            let (got, _) = click(GREY, 8, "paint.dodge", &own);
            let want = dodge_curve(128.0 / 255.0, e, range) * 255.0;
            assert!((got[0] - want).abs() <= 1.0, "8-bit {name}/{exposure}: got {got:?}, expected {want}");
            let (got, _) = click(GREY, 16, "paint.dodge", &own);
            let want = tone_curve(128.0 / 255.0, e, range, false) * 255.0;
            assert!((got[0] - want).abs() <= 0.5, "16-bit {name}/{exposure}: got {got:?}, expected {want}");
        }
    }
}

/// More Exposure burns a swapped stroke of `range` further, and a held airbrush goes on to the 100 %
/// result.
fn assert_swapped_burn_grows(range: &str) {
    let at = |exposure| click(GREY, 8, "paint.burn", &swapped(range, exposure, false)).0[0];
    let (half, full) = (at(50), at(100));
    assert!(at(25) > half && half > full, "{range} 25/50/100 %: {} {half} {full}", at(25));
    let mut s = doc(GREY, 8);
    s.execute("tools.setBrush", json!({"buildUp": true})).unwrap();
    let held: Vec<Value> = (0..20).map(|k| json!([SIDE / 2, SIDE / 2, 1.0, 0.0, 0.0, 0.0, k * 100])).collect();
    let mut p = json!({"points": held, "size": 40, "hardness": 100});
    p.as_object_mut().unwrap().extend(swapped(range, 50, false).as_object().unwrap().clone());
    s.execute("paint.burn", p).unwrap();
    let d = s.active().unwrap();
    let got = d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap().rgba(SIDE / 2, SIDE / 2)[0] * 255.0;
    assert!((got - full).abs() <= 1.0, "{range} held at 50 %: {got}, one dab {half}, one 100 % dab {full}");
}

/// The tool's own Midtones Burn is much weaker (#12659), so a swapped stroke must not fall back to it.
#[test]
fn a_swapped_midtones_burn_grows_with_exposure_and_with_a_hold() {
    assert_swapped_burn_grows("midtones");
}

/// Nor may a swapped Shadows Burn, whose tool curve is much weaker too.
#[test]
fn a_swapped_shadows_burn_grows_with_exposure_and_with_a_hold() {
    assert_swapped_burn_grows("shadows");
}

/// With Protect Tones on, and where the reference wasn't measured (Burn Highlights, 16-bit),
/// the swapped stroke is the other tool's own click.
#[test]
fn alt_swap_keeps_the_tools_own_result_elsewhere() {
    let cases = [
        ("paint.dodge", "midtones", 50, true, 8),
        ("paint.dodge", "shadows", 50, true, 8),
        ("paint.burn", "midtones", 50, true, 8),
        ("paint.burn", "highlights", 50, false, 8),
        ("paint.dodge", "midtones", 50, false, 16),
    ];
    for (cmd, range, exposure, protect, depth) in cases {
        for from in [GREY, RED] {
            let own = json!({"range": range, "exposure": exposure, "protectTones": protect});
            let (got, _) = click(from, depth, cmd, &swapped(range, exposure, protect));
            let (want, _) = click(from, depth, cmd, &own);
            assert_eq!(got, want, "{cmd} {range}/{exposure} protect={protect} {depth}-bit {from:?}");
        }
    }
}
