//! #14260: only committed conversions remember their source-mode destination and last options.
use super::*;
use crate::actions_cmds::{Action, ActionStep, ActionsExt};
use crate::prefs::SavedPrefsExt;

fn document(s: &mut Session, mode: &str, depth: u32) {
    s.execute("file.new", json!({"width": 4, "height": 4, "depth": depth, "background": "#c81e1e"})).unwrap();
    if mode != "rgb" {
        s.execute(&format!("image.mode.{mode}"), json!({})).unwrap();
    }
}

fn memory(s: &Session) -> Value {
    s.prefs().dialogs.get(CONVERT_PROFILE_MEMORY).cloned().unwrap_or(Value::Null)
}

#[test]
fn destinations_use_the_source_mode_and_the_resolved_destination_model() {
    let mut s = crate::session();
    let settings = s.color().settings.clone();
    for (mode, depth, destination, source, expected) in [
        ("rgb", 8, "coated-cmyk", "Rgb", "working-cmyk"),
        ("cmyk", 8, "adobe-rgb-compat", "Cmyk", "working-rgb"),
        ("grayscale", 16, "lab-d50", "Grayscale", "lab-d50"),
        ("lab", 16, "sgray", "Lab", "working-gray"),
        ("indexedColor", 8, "adobe-rgb-compat", "Indexed", "working-rgb"),
        ("rgb", 32, "sgray", "Rgb", "working-gray"),
    ] {
        document(&mut s, mode, depth);
        assert_eq!(s.execute(CONVERT_PROFILE_MEMORY, json!({"profile": destination})).unwrap()["converted"], true);
        assert_eq!(memory(&s)["destinations"][source], expected);
    }
    assert_eq!(memory(&s)["destinations"]["Cmyk"], "working-rgb", "later source modes retain earlier preferences");
    assert_eq!(memory(&s)["destinations"]["Grayscale"], "lab-d50");
    assert_eq!(s.color().settings, settings, "a conversion never changes Color Settings");
}

#[test]
fn a_profile_file_is_remembered_as_its_model_without_storing_its_path() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("named-destination.icc");
    std::fs::write(&path, Builtin::DisplayP3.profile().to_bytes().as_slice()).unwrap();
    let mut s = crate::session();
    document(&mut s, "cmyk", 8);
    s.execute(CONVERT_PROFILE_MEMORY, json!({"profile": path.to_string_lossy()})).unwrap();
    let saved = memory(&s);
    assert_eq!(saved["destinations"]["Cmyk"], "working-rgb");
    assert!(!saved.to_string().contains(path.to_string_lossy().as_ref()));
}

#[test]
fn scripted_and_action_conversions_remember_the_effective_options_and_keep_other_preferences() {
    let mut s = crate::session();
    s.edit_prefs(|prefs| {
        prefs.dialogs.insert(CONVERT_PROFILE_MEMORY.into(), json!({"rasterizePlaced": true, "profile": "display-p3", "destinations": {"Lab": "working-gray"}}));
    });
    document(&mut s, "rgb", 8);
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute(CONVERT_PROFILE_MEMORY, json!({"profile": "sgray", "intent": "saturation", "bpc": false, "dither": true, "flatten": true})).unwrap();
    for (key, expected) in [("intent", json!("saturation")), ("bpc", json!(false)), ("dither", json!(true)), ("flatten", json!(true))] {
        assert_eq!(memory(&s)[key], expected, "script remembers {key}");
    }
    assert_eq!(memory(&s)["rasterizePlaced"], true);
    assert_eq!(memory(&s)["profile"], "display-p3", "the legacy fallback is retained");
    assert_eq!(memory(&s)["destinations"]["Lab"], "working-gray");
    document(&mut s, "rgb", 8);
    s.execute("layer.new.layer", json!({})).unwrap();
    let params = json!({"profile": "adobe-rgb-compat", "intent": "absolute", "bpc": true, "dither": false, "flatten": false});
    s.actions_mut().list.push(Action::new("Convert", vec![ActionStep::new(CONVERT_PROFILE_MEMORY, params)])).unwrap();
    assert_eq!(s.execute("actions.play", json!({"action": "Convert"})).unwrap()["ran"], 1);
    for (key, expected) in [("intent", json!("absolute")), ("bpc", json!(true)), ("dither", json!(false)), ("flatten", json!(false))] {
        assert_eq!(memory(&s)[key], expected, "action remembers {key}");
    }
}

#[test]
fn options_that_do_not_apply_to_the_source_keep_the_remembered_choice() {
    let mut s = crate::session();
    document(&mut s, "rgb", 8);
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute(CONVERT_PROFILE_MEMORY, json!({"profile": "display-p3", "dither": false, "flatten": true})).unwrap();
    // 16-bit, one layer: the dialog greys Dither and Flatten, and sends false for Flatten.
    document(&mut s, "rgb", 16);
    s.execute(CONVERT_PROFILE_MEMORY, json!({"profile": "adobe-rgb-compat", "intent": "saturation", "dither": true, "flatten": false})).unwrap();
    assert_eq!(memory(&s)["intent"], "saturation", "applicable options are still remembered");
    assert_eq!(memory(&s)["dither"], false, "16-bit cannot dither");
    assert_eq!(memory(&s)["flatten"], true, "one flat layer cannot flatten");
    // Indexed cannot dither either; a fresh memory gets no value for an option that did not apply.
    let mut s = crate::session();
    document(&mut s, "indexedColor", 8);
    s.execute(CONVERT_PROFILE_MEMORY, json!({"profile": "adobe-rgb-compat", "dither": true})).unwrap();
    assert_eq!(memory(&s).get("dither"), None);
    assert_eq!(memory(&s).get("flatten"), None);
    // Sources outside the measured greying keep both options.
    let mut s = crate::session();
    document(&mut s, "grayscale", 16);
    s.execute(CONVERT_PROFILE_MEMORY, json!({"profile": "adobe-rgb-compat", "dither": true, "flatten": true})).unwrap();
    assert_eq!(memory(&s)["dither"], true);
    assert_eq!(memory(&s)["flatten"], true);
}

#[test]
fn failed_conversions_and_the_existing_same_profile_noop_do_not_replace_memory() {
    let mut s = crate::session();
    document(&mut s, "rgb", 8);
    s.execute(CONVERT_PROFILE_MEMORY, json!({"profile": "display-p3", "intent": "saturation", "dither": true})).unwrap();
    let before = memory(&s);
    let doc = s.active().unwrap().doc.clone();
    let history = s.active().unwrap().history.past_len();
    for params in
        [json!({}), json!({"profile": "not-a-profile"}), json!({"profile": "srgb", "intent": "not-an-intent"}), json!({"profile": "srgb", "flatten": 1})]
    {
        assert!(s.execute(CONVERT_PROFILE_MEMORY, params).is_err());
        assert_eq!(memory(&s), before);
        assert_eq!(s.active().unwrap().doc, doc);
        assert_eq!(s.active().unwrap().history.past_len(), history);
    }
    let reply = s.execute(CONVERT_PROFILE_MEMORY, json!({"profile": "display-p3", "intent": "absolute", "bpc": false})).unwrap();
    assert_eq!(reply["converted"], false);
    assert_eq!(memory(&s), before, "same-profile option-only writes were not measured");
    assert_eq!(s.active().unwrap().history.past_len(), history);
}

#[test]
fn memory_round_trips_through_the_existing_settings_document() {
    let mut s = crate::session();
    document(&mut s, "rgb", 16);
    s.execute(CONVERT_PROFILE_MEMORY, json!({"profile": "sgray", "intent": "perceptual", "bpc": false, "dither": true, "flatten": true})).unwrap();
    let mut restarted = crate::session();
    assert!(restarted.load_prefs_json(&s.prefs_to_json()).unwrap().is_empty());
    assert_eq!(memory(&restarted), memory(&s));
}

#[test]
fn a_conversion_that_fails_inside_the_edit_does_not_save_options() {
    let mut s = crate::session();
    s.edit_prefs(|prefs| {
        prefs.dialogs.insert(CONVERT_PROFILE_MEMORY.into(), json!({"intent": "perceptual", "flatten": false}));
    });
    s.execute("file.new", json!({"width": 40000, "height": 30000, "background": "transparent"})).unwrap();
    let before = memory(&s);
    let doc = s.active().unwrap().doc.clone();
    let history = s.active().unwrap().history.past_len();
    let error = s.execute(CONVERT_PROFILE_MEMORY, json!({"profile": "display-p3", "intent": "saturation", "flatten": true})).unwrap_err();
    assert!(error.to_string().contains("too large to flatten"), "{error}");
    assert_eq!(memory(&s), before);
    assert_eq!(s.active().unwrap().doc, doc);
    assert_eq!(s.active().unwrap().history.past_len(), history);
}
