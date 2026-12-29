//! #28046: Image › Auto Tone, Auto Contrast and Auto Color take target colours, `targetShadows` and `targetHighlights`.
//! The ends found in each channel go to the targets instead of to black and white: the input levels widen and the
//! output levels stay 0 and 255. `targetMidtones` has no effect yet and takes only middle gray.

use super::*;
use photocraft_raster::Surface;

const TONE: &str = "image.autoTone";
const CONTRAST: &str = "image.autoContrast";
const AUTOS: [&str; 3] = [TONE, CONTRAST, AUTO_COLOR];

/// The issue's 340 x 120 document on a normal layer: 17 colour strips on top, strip i = (60+6i, 50+5i, 30+4i), and 17
/// gray strips 70+5i below, except strip 8 = (130,110,100).
fn document(depth: u32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 340, "height": 120, "depth": depth, "background": "transparent"})).unwrap();
    s.edit("strips", |doc, active| {
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        for i in 0..17 {
            let top = [60 + 6 * i, 50 + 5 * i, 30 + 4 * i];
            let bottom = if i == 8 { [130, 110, 100] } else { [70 + 5 * i; 3] };
            for (y, colour) in [(0, top), (60, bottom)] {
                let [r, g, b] = colour.map(|v| v as f32 / 255.0);
                let px = photocraft_raster::from_rgba(&surf.format(), [r, g, b, 1.0]);
                surf.fill_rect(Rect::new(i * 20, y, i * 20 + 20, y + 60), &px);
            }
        }
        Ok(())
    })
    .unwrap();
    s
}

fn pixels(s: &Session) -> &Surface {
    let st = s.active().unwrap();
    st.active_layer.and_then(|id| st.doc.layer(id)).and_then(Layer::surface).unwrap()
}

fn history(s: &Session) -> usize {
    s.active().unwrap().history.past_len()
}

/// Top strip `i` after the command, in levels.
fn top_strip(s: &Session, i: i32) -> [f32; 3] {
    let [r, g, b, _] = pixels(s).rgba(i * 20 + 10, 30);
    [r, g, b].map(|v| v * 255.0)
}

/// The issue's targets: Shadows (20,30,40), Highlights (240,230,220).
fn issue_targets() -> Value {
    json!({"targetShadows": [20, 30, 40], "targetHighlights": [240, 230, 220]})
}

/// The measured table: with Enhance Per Channel Contrast (Auto Tone) and the two targets, top strip 0 (60,50,30) comes
/// out (20,30,41) and the red of top strip 16 (156) 239, within 2 levels.
#[test]
fn the_measured_targets_at_8_and_16_bit() {
    for depth in [8, 16] {
        let mut s = document(depth);
        s.execute(TONE, issue_targets()).unwrap();
        let strip0 = top_strip(&s, 0);
        for (got, want) in strip0.iter().zip([20.0, 30.0, 41.0]) {
            assert!((got - want).abs() <= 2.0, "{depth} bit: strip 0 {strip0:?}");
        }
        let red16 = top_strip(&s, 16)[0];
        assert!((red16 - 239.0).abs() <= 2.0, "{depth} bit: strip 16 red {red16}");
    }
}

/// Without targets, or with black and white as targets, every Auto item gives the same pixels as before. The midtone's
/// default, middle gray, is taken and changes nothing either.
#[test]
fn black_and_white_targets_keep_todays_results() {
    for depth in [8, 16] {
        for id in AUTOS {
            let mut plain = document(depth);
            plain.execute(id, json!({})).unwrap();
            for given in [
                json!({"targetShadows": [0, 0, 0], "targetHighlights": [255, 255, 255]}),
                json!({"targetShadows": "#000000", "targetMidtones": "#808080", "targetHighlights": "#ffffff"}),
                json!({"targetMidtones": [128, 128, 128]}),
            ] {
                let mut explicit = document(depth);
                explicit.execute(id, given.clone()).unwrap();
                assert!(pixels(&plain) == pixels(&explicit), "{depth} bit {id} {given}");
            }
        }
    }
}

/// Every Auto item takes the targets, and the hex form is the same colour as the list.
#[test]
fn every_auto_item_takes_the_targets() {
    for id in AUTOS {
        let mut plain = document(8);
        plain.execute(id, json!({})).unwrap();
        let mut aimed = document(8);
        aimed.execute(id, issue_targets()).unwrap();
        assert!(pixels(&plain) != pixels(&aimed), "{id}: the targets change the result");
        let mut hex = document(8);
        hex.execute(id, json!({"targetShadows": "#141e28", "targetHighlights": "#F0E6DC"})).unwrap();
        assert!(pixels(&hex) == pixels(&aimed), "{id}: hex and list are the same colour");
    }
    let mut s = document(8);
    s.execute(TONE, json!({"algorithm": "darkLight", "targetShadows": [20, 30, 40], "targetHighlights": [240, 230, 220]})).unwrap();
}

/// A malformed colour is refused with a message that names the parameter, and changes nothing.
#[test]
fn a_malformed_colour_is_refused_and_changes_nothing() {
    let bad = [
        json!([1, 2]),
        json!([1, 2, 3, 4]),
        json!([0, 0, 256]),
        json!([-1, 0, 0]),
        json!([0.5, 0, 0]),
        json!("#12345"),
        json!("#gg0000"),
        json!("red"),
        json!(7),
        json!(true),
        json!({"r": 1}),
    ];
    for id in AUTOS {
        for key in ["targetShadows", "targetMidtones", "targetHighlights"] {
            for value in &bad {
                let mut s = document(8);
                let (before, steps) = (pixels(&s).clone(), history(&s));
                let refused = s.execute(id, Value::Object(serde_json::Map::from_iter([(key.to_owned(), value.clone())])));
                let message = refused.as_ref().err().map(ToString::to_string).unwrap_or_default();
                assert!(message.contains(key), "{id} {key}={value}: {refused:?}");
                assert!(pixels(&s) == &before && history(&s) == steps, "{id} {key}={value} changed nothing");
            }
        }
    }
}

/// A midtone target other than middle gray is refused rather than ignored: it has no effect until that is measured.
#[test]
fn a_midtone_target_says_it_has_no_effect() {
    for id in AUTOS {
        let mut s = document(8);
        let steps = history(&s);
        let refused = s.execute(id, json!({"targetMidtones": [100, 120, 140]}));
        let message = refused.as_ref().err().map(ToString::to_string).unwrap_or_default();
        assert!(message.contains("targetMidtones") && message.contains("no effect"), "{id}: {refused:?}");
        assert_eq!(history(&s), steps, "{id}");
    }
}

/// Outside the composite or colour channels of an RGB document a target other than black and white is refused; black
/// and white still run.
#[test]
fn targets_outside_rgb_pixels_are_refused() {
    let mut gray = document(8);
    gray.execute("image.mode.grayscale", json!({})).unwrap();
    assert!(gray.execute(TONE, issue_targets()).unwrap_err().to_string().contains("RGB"));
    gray.execute(TONE, json!({"targetShadows": [0, 0, 0], "targetHighlights": [255, 255, 255]})).unwrap();

    let mut mask = document(8);
    mask.execute("layer.layerMask.revealAll", json!({})).unwrap();
    let mut p = issue_targets();
    p["target"] = json!("mask");
    assert!(mask.execute(TONE, p).is_err(), "a mask has no colour");
    mask.execute(TONE, json!({"target": "mask", "targetShadows": "#000000"})).unwrap();
}

/// Any pair of targets, also a shadow target lighter than the highlight target, on a one-colour and an empty layer and
/// on the strips: no crash, and what runs keeps valid pixels.
#[test]
fn any_targets_on_any_layer_give_valid_pixels() {
    let pairs = [([255, 255, 255], [0, 0, 0]), ([128, 128, 128], [128, 128, 128]), ([250, 250, 250], [255, 255, 255]), ([0, 0, 0], [5, 5, 5])];
    for depth in [8, 16] {
        for fill in [None, Some([0.4f32, 0.5, 0.6])] {
            for (shadows, highlights) in pairs {
                for id in AUTOS {
                    let mut s = crate::session();
                    s.execute("file.new", json!({"width": 32, "height": 24, "depth": depth, "background": "transparent"})).unwrap();
                    if let Some([r, g, b]) = fill {
                        s.edit("fill", |doc, active| {
                            let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
                            let px = photocraft_raster::from_rgba(&surf.format(), [r, g, b, 1.0]);
                            surf.fill_rect(Rect::new(0, 0, 32, 24), &px);
                            Ok(())
                        })
                        .unwrap();
                    }
                    let ran = s.execute(id, json!({"targetShadows": shadows, "targetHighlights": highlights}));
                    let case = format!("{depth} bit, {fill:?}, {shadows:?}/{highlights:?}, {id}: {ran:?}");
                    if fill.is_some() {
                        assert!(ran.is_ok(), "{case}");
                    }
                    let px = pixels(&s).rgba(16, 12);
                    assert!(px.iter().all(|v| v.is_finite() && (0.0..=1.0).contains(v)), "{case}: {px:?}");
                }
            }
        }
        let mut s = document(depth);
        s.execute(TONE, json!({"targetShadows": [255, 255, 255], "targetHighlights": [0, 0, 0]})).unwrap();
        let strip0 = top_strip(&s, 0);
        assert!(
            strip0.iter().zip([60.0, 50.0, 30.0]).all(|(got, was)| (got - was).abs() <= 1.0),
            "{depth} bit: a reversed pair leaves the channels: {strip0:?}"
        );
    }
}

/// The parameter lists name the three targets with their defaults.
#[test]
fn the_parameter_lists_name_the_targets() {
    crate::install().unwrap();
    for id in AUTOS {
        let params = crate::registry::spec(id).unwrap().params;
        for key in [
            "\"targetShadows\":\"#rrggbb\"|[r,g,b]=[0,0,0]",
            "\"targetMidtones\":\"#rrggbb\"|[r,g,b]=[128,128,128]",
            "\"targetHighlights\":\"#rrggbb\"|[r,g,b]=[255,255,255]",
        ] {
            assert!(params.contains(key), "{id}: {params}");
        }
    }
}

/// Auto Color balances the midtones with a gamma per channel; the found ends still land on the targets, and a reversed
/// pair leaves the channels as they are, the gamma included.
#[test]
fn auto_color_lands_the_ends_on_the_targets_through_its_gamma() {
    for depth in [8, 16] {
        let mut s = document(depth);
        s.execute(AUTO_COLOR, issue_targets()).unwrap();
        let strip0 = top_strip(&s, 0);
        for (got, want) in strip0.iter().zip([20.0, 30.0, 40.0]) {
            assert!((got - want).abs() <= 2.0, "{depth} bit: strip 0 {strip0:?}");
        }
        let mut s = document(depth);
        s.execute(AUTO_COLOR, json!({"targetShadows": [255, 255, 255], "targetHighlights": [0, 0, 0]})).unwrap();
        let strip0 = top_strip(&s, 0);
        assert!(strip0.iter().zip([60.0, 50.0, 30.0]).all(|(got, was)| (got - was).abs() <= 1.0), "{depth} bit: {strip0:?}");
    }
}
