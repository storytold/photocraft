//! #28045: Image › Auto Tone, Auto Contrast and Auto Color take the share of samples they leave out at the dark and at
//! the light end as `clipShadows` and `clipHighlights` (percent, 0.00 to 9.99, two decimals). Without them 0.10 %
//! applies at both ends, as before. A value outside the range is refused and changes nothing.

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

/// The Blue value after the command of the top strip whose blue is `level` (30+4i).
fn top_blue(s: &Session, level: i32) -> f32 {
    let i = (level - 30) / 4;
    pixels(s).rgba(i * 20 + 10, 30)[2]
}

/// The Blue value after the command of the gray strip whose level is `level` (70+5i).
fn gray_blue(s: &Session, level: i32) -> f32 {
    let i = (level - 70) / 5;
    pixels(s).rgba(i * 20 + 10, 90)[2]
}

const LOW: f32 = 0.5 / 255.0;
const HIGH: f32 = 1.0 - 0.5 / 255.0;

/// The five measured pairs, as Auto Tone (each channel stretched to its own ends) gives them on the Blue channel: the
/// strip at the measured input black turns black and the next one up doesn't; the strip at the input white turns
/// white and the next one down doesn't. For 5.68 % at the highlight end 140 and 145 are both accepted, so the strips
/// at 145 must turn white and the one at 135 must not.
#[test]
fn the_five_measured_clip_pairs_at_8_and_16_bit() {
    // (shadows, highlights) → (black, first strip above it, a strip that must be white, first strip below the white).
    let table = [
        ((0.10, 0.10), (30, 34, 150, 145)),
        ((4.00, 0.10), (34, 38, 150, 145)),
        ((9.99, 0.10), (42, 46, 150, 145)),
        ((9.99, 5.68), (42, 46, 145, 135)),
        ((9.99, 9.99), (42, 46, 135, 130)),
    ];
    for depth in [8, 16] {
        for ((shadows, highlights), (black, above, white, below)) in table {
            let mut s = document(depth);
            s.execute(TONE, json!({"clipShadows": shadows, "clipHighlights": highlights})).unwrap();
            let case = format!("{depth} bit, {shadows} / {highlights}");
            assert!(top_blue(&s, black) <= LOW, "{case}: blue {black} turns black");
            assert!(top_blue(&s, above) > LOW, "{case}: blue {above} stays above black");
            assert!(gray_blue(&s, white) >= HIGH, "{case}: blue {white} turns white");
            assert!(gray_blue(&s, below) < HIGH, "{case}: blue {below} stays below white");
        }
    }
}

/// Without the clip parameters every Auto item keeps 0.10 % at both ends: the same pixels as with them at 0.10.
#[test]
fn without_a_clip_the_results_stay_as_they_were() {
    for depth in [8, 16] {
        for id in AUTOS {
            let mut plain = document(depth);
            plain.execute(id, json!({})).unwrap();
            let mut explicit = document(depth);
            explicit.execute(id, json!({"clipShadows": 0.1, "clipHighlights": 0.1})).unwrap();
            assert!(pixels(&plain) == pixels(&explicit), "{depth} bit {id}");
            let mut wide = document(depth);
            wide.execute(id, json!({"clipShadows": 9.99, "clipHighlights": 9.99})).unwrap();
            assert!(pixels(&plain) != pixels(&wide), "{depth} bit {id}: a wider clip changes the result");
        }
    }
}

/// Auto Contrast uses one pair of ends for all channels, from all of them: the clip moves them too.
#[test]
fn auto_contrast_takes_each_clip_on_its_own() {
    let run = |shadows: f64, highlights: f64| {
        let mut s = document(8);
        s.execute(CONTRAST, json!({"clipShadows": shadows, "clipHighlights": highlights})).unwrap();
        pixels(&s).clone()
    };
    let base = run(0.1, 0.1);
    assert!(run(9.99, 0.1) != base, "the shadow clip moves the black");
    assert!(run(0.1, 9.99) != base, "the highlight clip moves the white");
    assert!(run(9.99, 0.1) != run(0.1, 9.99), "the two ends are apart");
}

/// Values in the range are rounded to two decimals: 5.678 runs as 5.68, and 0.004 as 0.00.
#[test]
fn clips_are_rounded_to_two_decimals() {
    for (typed, rounded) in [(5.678, 5.68), (1.234, 1.23), (0.004, 0.0)] {
        let mut a = document(8);
        a.execute(TONE, json!({"clipShadows": typed, "clipHighlights": typed})).unwrap();
        let mut b = document(8);
        b.execute(TONE, json!({"clipShadows": rounded, "clipHighlights": rounded})).unwrap();
        assert!(pixels(&a) == pixels(&b), "{typed} runs as {rounded}");
    }
}

/// A clip outside 0.00..=9.99 or that is no number is refused with a message naming the range, and changes nothing.
#[test]
fn a_clip_outside_the_range_is_refused_and_changes_nothing() {
    for id in AUTOS {
        for key in ["clipShadows", "clipHighlights"] {
            for bad in [json!(-1), json!(-0.01), json!(-0.004), json!(10), json!(20), json!(9.994), json!(9.996), json!("5"), json!(true), json!([1])] {
                let mut s = document(8);
                let (before, steps) = (pixels(&s).clone(), history(&s));
                let refused = s.execute(id, Value::Object(serde_json::Map::from_iter([(key.to_owned(), bad.clone())])));
                let message = refused.as_ref().err().map(ToString::to_string).unwrap_or_default();
                assert!(message.contains(key) && message.contains("0.00 to 9.99"), "{id} {key}={bad}: {refused:?}");
                assert!(pixels(&s) == &before && history(&s) == steps, "{id} {key}={bad} changed nothing");
            }
        }
    }
}

/// The parameter list names both clips with their range and default for each of the three commands.
#[test]
fn the_parameter_lists_name_both_clips() {
    crate::install().unwrap();
    for id in AUTOS {
        let params = crate::registry::spec(id).unwrap().params;
        for key in ["\"clipShadows\":0..9.99=0.1", "\"clipHighlights\":0..9.99=0.1"] {
            assert!(params.contains(key), "{id}: {params}");
        }
    }
}

/// A one-colour layer and an empty layer give no crash at either end of the range; what runs keeps finite pixels.
#[test]
fn one_colour_and_empty_layers_at_both_ends_of_the_range() {
    for depth in [8, 16] {
        for fill in [None, Some([0.4f32, 0.5, 0.6])] {
            for clip in [0.0, 9.99] {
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
                    let ran = s.execute(id, json!({"clipShadows": clip, "clipHighlights": clip}));
                    let case = format!("{depth} bit, {fill:?}, {clip} %, {id}: {ran:?}");
                    assert!(ran.is_ok(), "{case}");
                    let px = pixels(&s).rgba(16, 12);
                    assert!(px.iter().all(|v| v.is_finite() && (0.0..=1.0).contains(v)), "{case}: {px:?}");
                }
            }
        }
    }
}

/// Find Dark & Light Colors and a mask target take the clip too, and still refuse a bad one.
#[test]
fn find_dark_and_light_colors_and_a_mask_take_the_clip() {
    let run = |p: Value| {
        let mut s = document(8);
        s.execute(TONE, p).unwrap();
        pixels(&s).clone()
    };
    let dark_light = run(json!({"algorithm": "darkLight"}));
    assert!(dark_light == run(json!({"algorithm": "darkLight", "clipShadows": 0.1, "clipHighlights": 0.1})), "the default clip keeps its result");
    assert!(dark_light != run(json!({"algorithm": "darkLight", "clipShadows": 9.99, "clipHighlights": 9.99})), "a wider clip changes it");

    let mut s = document(8);
    s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    assert!(s.execute(TONE, json!({"target": "mask", "clipShadows": 12})).is_err(), "a bad clip on a mask is refused");
    s.execute(TONE, json!({"target": "mask", "clipShadows": 9.99, "clipHighlights": 9.99})).unwrap();
}

/// A Multichannel ink stores density (1 = solid ink, the dark end), so its shadow clip leaves out its highest values.
/// 5 % black, 90 % mid gray and 5 % white: a 9.99 % shadow clip takes the mid gray to solid ink, a highlight clip to none.
#[test]
fn an_ink_clips_its_shadows_at_its_solid_end() {
    let run = |p: Value| {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 100, "height": 20})).unwrap();
        crate::tests::fill_active(&mut s, None, "#808080");
        crate::tests::fill_active(&mut s, Some(Rect::new(0, 0, 5, 20)), "#000000");
        crate::tests::fill_active(&mut s, Some(Rect::new(95, 0, 100, 20)), "#ffffff");
        s.execute("image.mode.multichannel", json!({})).unwrap();
        s.execute(TONE, p).unwrap();
        let d = s.active().unwrap();
        d.doc.channels.iter().filter(|c| c.spot.is_some()).map(|c| c.surface.pixel(50, 10)[0]).collect::<Vec<f32>>()
    };
    let shadows = run(json!({"clipShadows": 9.99, "clipHighlights": 0}));
    assert!(!shadows.is_empty() && shadows.iter().all(|ink| *ink >= 1.0 - 0.5 / 255.0), "the mid gray goes to solid ink: {shadows:?}");
    let highlights = run(json!({"clipShadows": 0, "clipHighlights": 9.99}));
    assert!(highlights.iter().all(|ink| *ink <= 0.5 / 255.0), "the mid gray goes to no ink: {highlights:?}");
}

/// A clip that is a whole number of samples leaves all of them out: 1.13 % of 10,000 samples is 113, though
/// 10,000 x 0.0113 is 112.99... in floating point. 113 samples at level 20, 4,987 at 80 and 4,900 at 220: the black
/// moves to 80, so the samples at 80 turn black. 1.12 % keeps the black at 20.
#[test]
fn a_clip_of_a_whole_number_of_samples_leaves_all_of_them_out() {
    let run = |id: &str, shadows: f64| {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 100, "height": 100, "background": "transparent"})).unwrap();
        s.edit("levels", |doc, active| {
            let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
            for (rect, level) in [(Rect::new(0, 0, 100, 100), 220), (Rect::new(0, 0, 100, 51), 80), (Rect::new(0, 0, 100, 1), 20), (Rect::new(0, 1, 13, 2), 20)]
            {
                let v = level as f32 / 255.0;
                surf.fill_rect(rect, &photocraft_raster::from_rgba(&surf.format(), [v, v, v, 1.0]));
            }
            Ok(())
        })
        .unwrap();
        s.execute(id, json!({"clipShadows": shadows, "clipHighlights": 0})).unwrap();
        pixels(&s).rgba(50, 30)[0]
    };
    for id in [TONE, CONTRAST] {
        assert!(run(id, 1.13) <= LOW, "{id}: 1.13 % leaves the 113 samples at 20 out, so 80 turns black");
        assert!(run(id, 1.12) > LOW, "{id}: 1.12 % keeps the black at 20");
    }
}

/// An action file's Auto steps carry no clip: a step with another clip is refused instead of being saved as one that
/// plays with 0.10 %. The default clip, spelled out, left out or rounding to it, still saves for Auto Color. Auto Tone
/// and Auto Contrast replay with the saved defaults (#28047), so there a step that names any clip is refused
/// (`auto_defaults_tests`).
#[test]
fn an_action_file_refuses_an_auto_step_with_another_clip() {
    use crate::actions_cmds::{Action, ActionStep, ActionsExt};
    for id in AUTOS {
        for (p, saves) in [
            (json!({}), true),
            (json!({"clipShadows": 0.1, "clipHighlights": 0.1}), true),
            (json!({"clipShadows": null}), true),
            // Both round to 0.10 %, so they play as replay does.
            (json!({"clipShadows": 0.104, "clipHighlights": 0.096}), true),
            (json!({"clipShadows": 0.106}), false),
            (json!({"clipShadows": 9.99}), false),
            (json!({"clipHighlights": 0}), false),
        ] {
            let mut s = crate::session();
            s.actions_mut().list.push(Action::new("Auto", vec![ActionStep::new(id, p.clone())])).unwrap();
            let saved = s.execute("actions.save", json!({"action": "Auto"}));
            let names_a_clip = ["clipShadows", "clipHighlights"].iter().any(|k| p.get(k).is_some_and(|v| !v.is_null()));
            let saves = saves && (id == "image.autoColor" || !names_a_clip);
            assert_eq!(saved.is_ok(), saves, "{id} {p}: {saved:?}");
        }
    }
}

/// A spot channel stores density too (1 = solid ink, the dark end), also outside a Multichannel document: as its
/// target, a shadow clip leaves out its highest values. 5 % solid, 90 % half and 5 % no ink: a 9.99 % shadow clip takes
/// the half to solid ink, a highlight clip to none.
#[test]
fn a_spot_channel_clips_its_shadows_at_its_solid_end() {
    let run = |p: Value| {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 100, "height": 20})).unwrap();
        s.execute("channel.newSpot", json!({"color": "#ff00ff", "solidity": 100})).unwrap();
        s.edit("density", |doc, _| {
            let surface = &mut doc.channels[0].surface;
            for (rect, density) in [(Rect::new(0, 0, 100, 20), 0.5), (Rect::new(0, 0, 5, 20), 1.0), (Rect::new(95, 0, 100, 20), 0.0)] {
                surface.fill_rect(rect, &[density]);
            }
            Ok(())
        })
        .unwrap();
        let mut p = p;
        p["target"] = json!({"channel": 0});
        s.execute(TONE, p).unwrap();
        s.active().unwrap().doc.channels[0].surface.pixel(50, 10)[0]
    };
    let shadows = run(json!({"clipShadows": 9.99, "clipHighlights": 0}));
    assert!(shadows >= 1.0 - 0.5 / 255.0, "the half goes to solid ink: {shadows}");
    let highlights = run(json!({"clipShadows": 0, "clipHighlights": 9.99}));
    assert!(highlights <= 0.5 / 255.0, "the half goes to no ink: {highlights}");
}
