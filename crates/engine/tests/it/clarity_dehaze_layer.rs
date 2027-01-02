//! The Clarity and Dehaze adjustment layer through the commands (#22746): Layer › New Adjustment
//! Layer › Clarity and Dehaze makes a live layer, `layer.setAdjustment` edits it, and it works in
//! every colour mode and depth.

use photocraft_doc::{Adjustment, LayerContent};
use photocraft_engine::{EngineError, Session};
use serde_json::json;

const CREATE: &str = "layer.newAdjustmentLayer.clarityDehaze";

/// A 64×64 document of `mode` and `depth`: a dark square on a light grey ground, the edge Clarity
/// works on.
fn edged(mode: &str, depth: u32) -> Session {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 64, "height": 64, "mode": mode, "depth": depth})).unwrap();
    for (x, y, size, color) in [(0, 0, 64, "#b4b4b4"), (16, 16, 32, "#4b4b4b")] {
        s.execute("select.rect", json!({"x": x, "y": y, "width": size, "height": size})).unwrap();
        s.execute("edit.fill", json!({"color": color})).unwrap();
    }
    s.execute("select.deselect", json!({})).unwrap();
    s
}

fn composite(s: &Session) -> photocraft_compose::Buffer {
    photocraft_compose::flatten(&s.active().unwrap().doc)
}

fn settings(s: &Session) -> (f32, f32) {
    let state = s.active().unwrap();
    let layer = state.doc.layer(state.active_layer.unwrap()).unwrap();
    match &layer.content {
        LayerContent::Adjustment(Adjustment::ClarityDehaze { clarity, dehaze }) => (*clarity, *dehaze),
        other => panic!("not a Clarity and Dehaze layer: {other:?}"),
    }
}

/// Just inside the dark square's corner, and just outside it on the light ground.
const DARK: (i32, i32) = (17, 17);
const LIGHT: (i32, i32) = (14, 14);

fn red(b: &photocraft_compose::Buffer, (x, y): (i32, i32)) -> f32 {
    b.get(x, y)[0]
}

#[test]
fn clarity_steepens_the_edge_and_negative_clarity_softens_it() {
    let mut s = edged("rgb", 8);
    let before = composite(&s);
    let steps = s.active().unwrap().history.past_len();
    s.execute(CREATE, json!({"clarity": 80})).unwrap();
    assert_eq!(settings(&s), (80.0, 0.0));
    assert_eq!(s.active().unwrap().history.past_len(), steps + 1, "one history state");
    let after = composite(&s);
    assert!(red(&after, DARK) < red(&before, DARK), "the dark side of the edge darkens");
    assert!(red(&after, LIGHT) > red(&before, LIGHT), "the light side brightens");

    s.execute("layer.setAdjustment", json!({"clarity": -80})).unwrap();
    assert_eq!(settings(&s), (-80.0, 0.0), "Dehaze is kept");
    let softer = composite(&s);
    assert!(red(&softer, DARK) > red(&before, DARK), "the dark side lightens");
    assert!(red(&softer, LIGHT) < red(&before, LIGHT), "the light side darkens");

    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(settings(&s), (80.0, 0.0), "undo restores the layer");
}

#[test]
fn dehaze_moves_colours_away_from_the_haze_colour_and_keeps_it() {
    // No white anywhere: the light ground is the brightest part, the haze colour, and stays.
    let mut s = edged("rgb", 8);
    let before = composite(&s);
    s.execute(CREATE, json!({"dehaze": 70})).unwrap();
    assert_eq!(settings(&s), (0.0, 70.0));
    let clearer = composite(&s);
    s.execute("layer.setAdjustment", json!({"dehaze": -70})).unwrap();
    let hazier = composite(&s);
    for at in [DARK, (32, 32)] {
        assert!(red(&clearer, at) < red(&before, at), "{at:?}: haze taken out");
        assert!(red(&hazier, at) > red(&before, at), "{at:?}: haze added");
    }
    for at in [LIGHT, (0, 0)] {
        assert_eq!(clearer.get(at.0, at.1), before.get(at.0, at.1), "{at:?}: the haze colour stays");
        assert_eq!(hazier.get(at.0, at.1), before.get(at.0, at.1), "{at:?}: the haze colour stays");
    }
}

#[test]
fn a_new_layer_is_named_like_the_reference() {
    let mut s = edged("rgb", 8);
    s.execute(CREATE, json!({})).unwrap();
    let state = s.active().unwrap();
    assert_eq!(state.doc.layer(state.active_layer.unwrap()).unwrap().name, "Clarity and dehaze 1");
}

/// An 8-bit RGB document of `width` x `height` with `fills` (x, y, width, height, colour) in order.
fn painted(width: i32, height: i32, fills: &[(i32, i32, i32, i32, &str)]) -> Session {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": width, "height": height, "mode": "rgb", "depth": 8})).unwrap();
    for &(x, y, w, h, color) in fills {
        s.execute("select.rect", json!({"x": x, "y": y, "width": w, "height": h})).unwrap();
        s.execute("edit.fill", json!({"color": color})).unwrap();
    }
    s.execute("select.deselect", json!({})).unwrap();
    s
}

/// The 8-bit levels at each of `at` once a Clarity and Dehaze layer with these settings is added.
fn levels<const N: usize>(mut s: Session, clarity: f32, dehaze: f32, at: [(i32, i32); N]) -> [[i32; 3]; N] {
    s.execute(CREATE, json!({"clarity": clarity, "dehaze": dehaze})).unwrap();
    let shown = composite(&s);
    at.map(|(x, y)| {
        let p = shown.get(x, y);
        [0, 1, 2].map(|c| (p[c] * 255.0).round() as i32)
    })
}

fn near(got: [i32; 3], want: [i32; 3]) -> bool {
    got.iter().zip(&want).all(|(g, w)| (g - w).abs() <= 2)
}

/// Measured on the reference application (8-bit levels): flat colours beside a white strip, the
/// haze colour. White stays 255; the colour 36 px from the strip is read.
#[test]
fn dehaze_matches_the_reference_beside_white() {
    // The colour (179, 128 and 160/120/80), then the levels at Dehaze +100, +50, -50, -100.
    let cases = [
        ("#b3b3b3", [[72; 3], [141; 3], [218; 3], [246; 3]]),
        ("#808080", [[43; 3], [93; 3], [184; 3], [228; 3]]),
        ("#a07850", [[129, 83, 0], [146, 102, 49], [195, 167, 142], [219, 210, 204]]),
    ];
    for (color, want) in cases {
        for (dehaze, want) in [100.0, 50.0, -50.0, -100.0].into_iter().zip(want) {
            let doc = painted(320, 4, &[(0, 0, 64, 4, "#ffffff"), (64, 0, 256, 4, color)]);
            let [got, white] = levels(doc, 0.0, dehaze, [(100, 2), (10, 2)]);
            assert!(near(got, want), "{color} dehaze {dehaze}: {got:?}, the reference {want:?}");
            assert_eq!(white, [255; 3], "{color} dehaze {dehaze}: white stays");
        }
    }
}

/// Measured on the reference application: a 77 grey band on a 179 ground, no white anywhere. The
/// ground is the haze colour and stays at 179; only the band moves.
#[test]
fn dehaze_matches_the_reference_without_white() {
    let doc = || painted(320, 4, &[(0, 0, 320, 4, "#b3b3b3"), (128, 0, 64, 4, "#4d4d4d")]);
    for (dehaze, want) in [(100.0, 23), (-100.0, 157)] {
        let [got, ground] = levels(doc(), 0.0, dehaze, [(160, 2), (16, 2)]);
        assert!(near(got, [want; 3]), "dehaze {dehaze}: {got:?}, the reference {want}");
        assert_eq!(ground, [179; 3], "dehaze {dehaze}: the ground stays");
    }
}

/// Measured on the reference application: a white strip over x 0-100 of a 900 x 200 image (drawn 4 px
/// high here, its rows are all alike) and a 128 ground everywhere else. The haze colour is the image's brightest wherever it lies: the
/// ground goes to 43 at Dehaze +100 and 227 at -100 even 790 px from the white.
#[test]
fn dehaze_takes_the_haze_colour_from_the_whole_image() {
    let doc = || painted(900, 4, &[(0, 0, 900, 4, "#808080"), (0, 0, 100, 4, "#ffffff")]);
    for (dehaze, want) in [(100.0, 43), (-100.0, 227)] {
        let at = [(110, 2), (450, 2), (890, 2)];
        for ((x, _), got) in at.into_iter().zip(levels(doc(), 0.0, dehaze, at)) {
            assert!(near(got, [want; 3]), "dehaze {dehaze} at x {x}: {got:?}, the reference {want}");
        }
    }
}

/// Measured on the reference application: a 128 px square of 77 on a 256 x 256 ground of 179
/// drops to 57 at Clarity +100 even at its centre, 64 px from its edges.
#[test]
fn clarity_reaches_the_centre_of_a_128_px_square() {
    let s = painted(256, 256, &[(0, 0, 256, 256, "#b3b3b3"), (64, 64, 128, 128, "#4d4d4d")]);
    let [got] = levels(s, 100.0, 0.0, [(128, 128)]);
    assert!(near(got, [57; 3]), "{got:?}, the reference 57");
}

/// Measured on the reference application: a 900 x 200 image (drawn 4 px high here, its rows are all alike)
/// of 77 over x 0-449 and 179 from x 450. Clarity changes the step only near it: +100 sharpens it within 10 px, -100 softens it
/// within 50 px.
#[test]
fn clarity_changes_a_step_edge_only_near_it() {
    let doc = || painted(900, 4, &[(0, 0, 900, 4, "#b3b3b3"), (0, 0, 450, 4, "#4d4d4d")]);
    // Each setting lists the points measured at it (x 500 only at -100).
    fn check<const N: usize>(doc: Session, clarity: f32, want: [(i32, i32); N]) {
        let at = want.map(|(x, _)| (x, 2));
        for (((x, _), got), (_, want)) in at.into_iter().zip(levels(doc, clarity, 0.0, at)).zip(want) {
            assert!(near(got, [want; 3]), "clarity {clarity} at x {x}: {got:?}, want {want}");
        }
    }
    check(doc(), 100.0, [(440, 77), (449, 44), (450, 220), (460, 179)]);
    check(doc(), -100.0, [(440, 88), (449, 98), (450, 154), (460, 169), (500, 179)]);
}

/// Measured on the reference application: a 100 px strip of 179 on a 128 ground. At Clarity +100
/// the strip's edge goes to 207 (194 at +50), the ground beside it to 117, and the strip still
/// gains 7 levels 50 px from its edges.
#[test]
fn clarity_matches_the_reference_at_an_edge() {
    let doc = || painted(700, 4, &[(0, 0, 700, 4, "#808080"), (300, 0, 100, 4, "#b3b3b3")]);
    let at = [(300, 2), (299, 2), (350, 2)];
    for ((at, got), want) in at.into_iter().zip(levels(doc(), 100.0, 0.0, at)).zip([207, 117, 186]) {
        assert!(near(got, [want; 3]), "clarity 100 at {at:?}: {got:?}, the reference {want}");
    }
    let [got] = levels(doc(), 50.0, 0.0, [(300, 2)]);
    assert!(near(got, [194; 3]), "clarity 50: {got:?}, the reference 194");
}

#[test]
fn a_new_layer_changes_nothing_and_values_are_clamped() {
    let mut s = edged("rgb", 8);
    let before = composite(&s);
    s.execute(CREATE, json!({})).unwrap();
    assert_eq!(settings(&s), (0.0, 0.0));
    assert_eq!(composite(&s).px, before.px, "a new layer is neutral");
    s.execute("layer.setAdjustment", json!({"clarity": 250, "dehaze": -1000})).unwrap();
    assert_eq!(settings(&s), (100.0, -100.0));
}

#[test]
fn wrong_params_are_refused_without_a_layer() {
    let mut s = edged("rgb", 8);
    let layers = s.active().unwrap().doc.layers.len();
    for p in [json!({"clarity": "x"}), json!({"dehaze": [1]})] {
        match s.execute(CREATE, p.clone()) {
            Err(EngineError::BadParams { .. }) => {}
            other => panic!("{p}: expected BadParams, got {other:?}"),
        }
    }
    assert_eq!(s.active().unwrap().doc.layers.len(), layers, "no layer added");
}

/// The layer reads the pixels around each pixel, which the tile-by-tile destructive path does not
/// give it: there is no Image › Adjustments command for it.
#[test]
fn there_is_no_destructive_command() {
    let mut s = edged("rgb", 8);
    assert!(s.execute("image.adjustments.clarityDehaze", json!({"clarity": 50})).is_err());
}

#[test]
fn works_in_every_mode_and_depth() {
    for mode in ["rgb", "grayscale", "cmyk", "lab"] {
        for depth in [8, 16, 32] {
            if depth == 32 && matches!(mode, "cmyk" | "lab") {
                continue;
            }
            let mut s = edged(mode, depth);
            let before = composite(&s);
            s.execute(CREATE, json!({"clarity": 80})).unwrap_or_else(|e| panic!("{mode} {depth}: {e}"));
            let after = composite(&s);
            assert!(red(&after, DARK) < red(&before, DARK), "{mode} {depth}: the dark side of the edge darkens");
        }
    }
}
