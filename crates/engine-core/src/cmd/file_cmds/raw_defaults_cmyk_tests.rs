//! RAW Defaults › Color space develops a raw straight into CMYK, converted with the default's
//! Intent; Simulate Paper & Ink is stored only (#17772).

use craft_cms::{Builtin, Profile};
use photocraft_color::{ColorMode, SampleType};
use photocraft_raw::testgen::{DngSpec, mosaic, scene};
use serde_json::{Value, json};

use crate::prefs::{RawColorSpace, RawIntent, SavedPrefsExt};
use crate::{Session, file_cmds};

fn open(values: Value) -> (Session, Value) {
    let (width, height) = (24, 16);
    let raw = DngSpec::cfa(width, height, mosaic(&scene(width, height), width, [0, 1, 1, 2], 0, 65535)).build();
    let mut session = crate::session();
    session.execute("edit.colorSettings", json!({"askOnMismatch": false, "askOnMissing": false})).unwrap();
    session.execute("prefs.set", json!({ "values": values })).unwrap();
    session.batch_raw_open = Some(session.prefs().raw_defaults.clone());
    let result = file_cmds::open_bytes_as(&mut session, "workflow.dng", &raw, None, None).unwrap();
    (session, result)
}

/// The developed pixels of the active document, as the surface reads them.
fn pixels(session: &Session) -> Vec<[f32; 4]> {
    let doc = &session.active().unwrap().doc;
    let surface = doc.layers.iter().find_map(|layer| layer.surface()).unwrap();
    let area = surface.content_bounds();
    let mut out = vec![[0.0; 4]; (area.width() * area.height()) as usize];
    surface.read_rgba_into(area, &mut out);
    out
}

#[test]
fn a_cmyk_space_opens_a_cmyk_document_at_both_depths() {
    for (depth, sample) in [("8", SampleType::U8), ("16", SampleType::U16)] {
        let (session, result) = open(json!({"rawDefaults.colorSpace": "coatedCmyk", "rawDefaults.bitDepth": depth}));
        let doc = &session.active().unwrap().doc;
        assert_eq!((doc.mode, doc.depth), (ColorMode::Cmyk, sample), "{depth}");
        let profile = Profile::parse(doc.icc_profile.as_ref().unwrap()).unwrap();
        assert!(profile.same_colors(Builtin::from_id("coated-cmyk").unwrap().profile()), "{depth}");
        assert!(!result["warnings"].as_array().unwrap().contains(&json!(super::RAW_PROFILE_FALLBACK)));
    }
}

/// The open converts as Convert to Profile does with the chosen intent; an RGB space keeps
/// Relative Colorimetric whatever Intent holds.
#[test]
fn the_cmyk_conversion_uses_the_chosen_intent() {
    let converted = |intent: &str| {
        let (mut session, _) = open(json!({"rawDefaults.colorSpace": "proPhoto"}));
        session.execute("edit.convertToProfile", json!({"profile": "coated-cmyk", "intent": intent})).unwrap();
        pixels(&session)
    };
    let (perceptual, relative) = (converted("perceptual"), converted("relative"));
    assert_ne!(perceptual, relative, "the two intents must differ for this check to mean anything");
    for (intent, expected) in [("perceptual", &perceptual), ("relative", &relative)] {
        let (session, _) = open(json!({"rawDefaults.colorSpace": "coatedCmyk", "rawDefaults.intent": intent}));
        assert_eq!(&pixels(&session), expected, "{intent}");
    }
    let rgb = |intent: &str| pixels(&open(json!({"rawDefaults.colorSpace": "srgb", "rawDefaults.intent": intent})).0);
    assert_eq!(rgb("perceptual"), rgb("relative"));
}

#[test]
fn saved_settings_without_the_new_fields_load_relative_and_off() {
    let mut session = crate::session();
    let saved = json!({"rawDefaults": {"colorSpace": "coatedCmyk", "bitDepth": "8"}});
    assert!(session.load_prefs_json(&saved.to_string()).unwrap().is_empty());
    let defaults = &session.prefs().raw_defaults;
    assert_eq!((defaults.intent, defaults.simulate_paper_ink), (RawIntent::Relative, false));
    assert_eq!(defaults.color_space, RawColorSpace::CoatedCmyk);
    assert!(defaults.color_space.is_cmyk());

    session.execute("prefs.set", json!({"values": {"rawDefaults.intent": "perceptual", "rawDefaults.simulatePaperInk": true}})).unwrap();
    let encoded = serde_json::to_value(&session.prefs().raw_defaults).unwrap();
    let mut reloaded = crate::session();
    assert!(reloaded.load_prefs_json(&json!({ "rawDefaults": encoded }).to_string()).unwrap().is_empty());
    let defaults = &reloaded.prefs().raw_defaults;
    assert_eq!((defaults.intent, defaults.simulate_paper_ink), (RawIntent::Perceptual, true));
    // The reference offers only these two intents for a raw.
    assert!(reloaded.execute("prefs.set", json!({"path": "rawDefaults.intent", "value": "saturation"})).is_err());
    assert_eq!(reloaded.prefs().raw_defaults.intent, RawIntent::Perceptual);
}
