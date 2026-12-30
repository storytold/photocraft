//! #28047: Auto Color Correction Options › Save as defaults keeps the algorithm and the two Clip values as the
//! preference `autoColorOptions`. Image › Auto Tone and Auto Contrast take the saved clips when their call names none;
//! a clip given as a parameter (#28045) wins. The preference is read, set and reset through `prefs.get`, `prefs.set`
//! and `prefs.reset`, which refuse a clip outside 0.00 to 9.99 and an unknown algorithm.

use super::*;
use crate::prefs::{AutoAlgorithm, AutoColorOptions, SavedPrefsExt as _};

const TONE: &str = "image.autoTone";
const CONTRAST: &str = "image.autoContrast";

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

/// The 8-bit colour at (`x`, `y`) of the active layer.
fn rgb(s: &Session, x: i32, y: i32) -> [f32; 3] {
    let st = s.active().unwrap();
    let px = st.active_layer.and_then(|id| st.doc.layer(id)).and_then(Layer::surface).unwrap().rgba(x, y);
    [px[0], px[1], px[2]].map(|v| v * 255.0)
}

/// Bottom strip 0, (70,70,70), and top strip 0, (60,50,30).
const GRAY_STRIP: (i32, i32) = (10, 90);
const COLOUR_STRIP: (i32, i32) = (10, 30);

fn near(case: &str, got: [f32; 3], wanted: [f32; 3]) {
    let off = got.iter().zip(wanted).map(|(g, w)| (g - w).abs()).fold(0.0, f32::max);
    assert!(off <= 2.0, "{case}: got {got:?}, wanted {wanted:?} within 2 levels");
}

/// Saves a Shadows clip of 4.00 % (and Enhance Per Channel Contrast) as the issue does.
fn save_issue_defaults(s: &mut Session) {
    s.execute("prefs.set", json!({"path": "autoColorOptions", "value": {"algorithm": "perChannel", "clipShadows": 4.0, "clipHighlights": 0.1}})).unwrap();
}

fn run(depth: u32, save: bool, id: &str, p: Value, at: (i32, i32)) -> [f32; 3] {
    let mut s = document(depth);
    if save {
        save_issue_defaults(&mut s);
    }
    s.execute(id, p).unwrap();
    rgb(&s, at.0, at.1)
}

#[test]
fn a_saved_shadow_clip_reaches_auto_tone_and_auto_contrast() {
    for depth in [8, 16] {
        near(&format!("{depth} bit Auto Tone"), run(depth, true, TONE, json!({}), GRAY_STRIP), [11.0, 40.0, 79.0]);
        // The issue measured (32,9,0); its calculation gives 32 or 33 for red.
        near(&format!("{depth} bit Auto Contrast"), run(depth, true, CONTRAST, json!({}), COLOUR_STRIP), [32.5, 9.0, 0.0]);
    }
}

#[test]
fn with_nothing_saved_both_keep_todays_results() {
    for depth in [8, 16] {
        near(&format!("{depth} bit Auto Tone"), run(depth, false, TONE, json!({}), GRAY_STRIP), [27.0, 51.0, 85.0]);
        near(&format!("{depth} bit Auto Contrast"), run(depth, false, CONTRAST, json!({}), COLOUR_STRIP), [61.0, 40.0, 0.0]);
    }
}

#[test]
fn a_clip_given_as_a_parameter_wins_over_the_saved_one() {
    for depth in [8, 16] {
        let plain = json!({"clipShadows": 0.1, "clipHighlights": 0.1});
        assert_eq!(run(depth, true, TONE, plain.clone(), GRAY_STRIP), run(depth, false, TONE, json!({}), GRAY_STRIP), "{depth} bit Auto Tone");
        assert_eq!(run(depth, true, CONTRAST, plain, COLOUR_STRIP), run(depth, false, CONTRAST, json!({}), COLOUR_STRIP), "{depth} bit Auto Contrast");
        // One end given: the other one still comes from the saved defaults.
        let highlights_only = json!({"clipHighlights": 0.1});
        assert_eq!(
            run(depth, true, TONE, highlights_only, GRAY_STRIP),
            run(depth, true, TONE, json!({}), GRAY_STRIP),
            "{depth} bit: the saved shadow clip stays"
        );
    }
}

#[test]
fn auto_color_keeps_todays_clip() {
    // Whether Auto Color follows the saved defaults was not measured, so it keeps 0.10 %.
    for depth in [8, 16] {
        let mut plain = document(depth);
        plain.execute(AUTO_COLOR, json!({})).unwrap();
        let mut saved = document(depth);
        save_issue_defaults(&mut saved);
        saved.execute(AUTO_COLOR, json!({})).unwrap();
        for at in [GRAY_STRIP, COLOUR_STRIP] {
            assert_eq!(rgb(&plain, at.0, at.1), rgb(&saved, at.0, at.1), "{depth} bit at {at:?}");
        }
    }
}

#[test]
fn the_defaults_are_read_set_and_reset_through_the_preference_commands() {
    let mut s = crate::session();
    let get = |s: &mut Session, path: &str| s.execute("prefs.get", json!({"path": path})).unwrap();
    assert_eq!(get(&mut s, "autoColorOptions"), json!({"algorithm": "brightnessContrast", "clipShadows": 0.1, "clipHighlights": 0.1}));
    s.execute("prefs.set", json!({"path": "autoColorOptions.clipShadows", "value": 4.0})).unwrap();
    s.execute("prefs.set", json!({"path": "autoColorOptions.algorithm", "value": "monochromatic"})).unwrap();
    assert_eq!(get(&mut s, "autoColorOptions.clipShadows"), json!(4.0));
    assert_eq!(s.prefs().auto_color_options, AutoColorOptions { algorithm: AutoAlgorithm::Monochromatic, clip_shadows: 4.0, clip_highlights: 0.1 });
    // The two ends of the range are taken.
    for value in [0.0, 9.99] {
        s.execute("prefs.set", json!({"path": "autoColorOptions.clipHighlights", "value": value})).unwrap();
        assert_eq!(get(&mut s, "autoColorOptions.clipHighlights"), json!(value));
    }
    s.execute("prefs.reset", json!({"path": "autoColorOptions.clipShadows"})).unwrap();
    assert_eq!(get(&mut s, "autoColorOptions.clipShadows"), json!(0.1));
    s.execute("prefs.reset", json!({"path": "autoColorOptions"})).unwrap();
    assert_eq!(s.prefs().auto_color_options, AutoColorOptions::default());
}

/// Setting the entry with only some of its keys changes those keys and keeps the others, as the root-object form does.
#[test]
fn setting_some_keys_of_the_entry_keeps_the_others() {
    let mut s = crate::session();
    save_issue_defaults(&mut s);
    s.execute("prefs.set", json!({"path": "autoColorOptions", "value": {"clipHighlights": 5.0}})).unwrap();
    assert_eq!(s.prefs().auto_color_options, AutoColorOptions { algorithm: AutoAlgorithm::PerChannel, clip_shadows: 4.0, clip_highlights: 5.0 });
    s.execute("prefs.set", json!({"path": "autoColorOptions", "value": {"algorithm": "monochromatic"}})).unwrap();
    assert_eq!(s.prefs().auto_color_options, AutoColorOptions { algorithm: AutoAlgorithm::Monochromatic, clip_shadows: 4.0, clip_highlights: 5.0 });
    // In range, a value is rounded to two decimals as the leaf path does.
    s.execute("prefs.set", json!({"path": "autoColorOptions", "value": {"clipShadows": 5.678}})).unwrap();
    assert_eq!(s.prefs().auto_color_options.clip_shadows, 5.68);
}

#[test]
fn a_clip_outside_the_range_or_an_unknown_algorithm_is_refused() {
    let mut s = crate::session();
    s.execute("prefs.set", json!({"path": "autoColorOptions.clipShadows", "value": 4.0})).unwrap();
    let before = s.prefs().auto_color_options;
    let refused = [
        ("autoColorOptions.clipShadows", json!(10.0)),
        ("autoColorOptions.clipShadows", json!(-0.01)),
        ("autoColorOptions.clipHighlights", json!(9.995)),
        ("autoColorOptions.clipHighlights", json!("4")),
        ("autoColorOptions.clipHighlights", json!(null)),
        ("autoColorOptions.algorithm", json!("enhance")),
        ("autoColorOptions.algorithm", json!(2)),
        ("autoColorOptions", json!({"clipShadows": 20})),
        ("autoColorOptions", json!({"clipShadows": 9.994})),
        ("autoColorOptions", json!({"clipHighlights": -0.004})),
        ("autoColorOptions", json!({"algorithm": "nope"})),
        ("autoColorOptions", json!("perChannel")),
        ("autoColorOptions.snap", json!(true)),
    ];
    for (path, value) in refused {
        let error = s.execute("prefs.set", json!({"path": path, "value": value.clone()}));
        assert!(error.is_err(), "`{path}` = {value} is refused");
        assert_eq!(s.prefs().auto_color_options, before, "`{path}` = {value} changes nothing");
    }
}

#[test]
fn a_settings_file_without_the_entry_or_with_a_bad_one_loads_the_delivered_defaults() {
    let mut s = crate::session();
    s.load_prefs_json(r#"{"version": 3, "general": {}}"#).unwrap();
    assert_eq!(s.prefs().auto_color_options, AutoColorOptions::default());

    // Each bad value keeps its default; the good one next to it still loads. Nothing panics.
    let mut s = crate::session();
    s.load_prefs_json(r#"{"version": 3, "autoColorOptions": {"algorithm": "nope", "clipShadows": 50, "clipHighlights": 2.5}}"#).unwrap();
    assert_eq!(s.prefs().auto_color_options, AutoColorOptions { clip_highlights: 2.5, ..AutoColorOptions::default() });
    for bad in [r#""perChannel""#, "null", "[1, 2]", r#"{"clipShadows": "x", "clipHighlights": -1}"#, r#"{"clipShadows": 9.994, "clipHighlights": -0.004}"#] {
        let mut s = crate::session();
        s.load_prefs_json(&format!(r#"{{"version": 3, "autoColorOptions": {bad}}}"#)).unwrap();
        assert_eq!(s.prefs().auto_color_options, AutoColorOptions::default(), "{bad}");
    }

    // A saved entry is kept through a save and a load.
    let mut s = crate::session();
    save_issue_defaults(&mut s);
    let saved = s.prefs_to_json();
    let mut next = crate::session();
    next.load_prefs_json(&saved).unwrap();
    assert_eq!(next.prefs().auto_color_options, AutoColorOptions { algorithm: AutoAlgorithm::PerChannel, clip_shadows: 4.0, clip_highlights: 0.1 });
}

/// An action file's Auto Tone and Auto Contrast steps carry no clip, and a file's step plays with the saved defaults
/// when it is loaded again. A step that names a clip, even 0.10 %, would come back without it, so it is refused on
/// export; a step without a clip still saves. Auto Color plays 0.10 % either way, so its step with 0.10 % saves.
#[test]
fn an_action_file_refuses_auto_tone_and_auto_contrast_steps_that_name_a_clip() {
    use crate::actions_cmds::{Action, ActionStep, ActionsExt};
    for (id, p, saves) in [
        (TONE, json!({}), true),
        (CONTRAST, json!({"clipShadows": null}), true),
        (TONE, json!({"clipShadows": 0.1, "clipHighlights": 0.1}), false),
        (CONTRAST, json!({"clipHighlights": 0.1}), false),
        (TONE, json!({"clipShadows": 4.0}), false),
        ("image.autoColor", json!({"clipShadows": 0.1, "clipHighlights": 0.1}), true),
    ] {
        let mut s = crate::session();
        save_issue_defaults(&mut s);
        s.actions_mut().list.push(Action::new("Auto", vec![ActionStep::new(id, p.clone())])).unwrap();
        let saved = s.execute("actions.save", json!({"action": "Auto"}));
        assert_eq!(saved.is_ok(), saves, "{id} {p}: {saved:?}");
    }
}
