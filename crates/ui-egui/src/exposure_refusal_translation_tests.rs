//! #14746 (§16): Exposure's document-mode refusal reaches the status bar in the interface language, with the mode
//! name translated too, while the command's own error stays the stable English text for scripts and automation.

use serde_json::json;

use super::*;

const ENGLISH: &str = "Exposure needs an RGB or Grayscale document (this one is CMYK Color)";
const CATALOG: &str = "\tExposure needs an RGB or Grayscale document (this one is {mode})\tL'exposition exige un document RVB ou en niveaux de gris (celui-ci est {mode})\n\tCMYK Color\tCouleur CMJN\n";

fn cmyk_app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 8, "height": 8, "mode": "cmyk", "depth": 8, "background": "white"})).unwrap();
    app
}

#[test]
fn running_exposure_in_cmyk_shows_the_translated_refusal_and_returns_the_english_one() {
    let mut app = cmyk_app();
    let result = crate::i18n::with_language(crate::i18n::fixture_lang("fr", CATALOG), || app.run("image.adjustments.exposure", json!({})));
    let error = result.unwrap_err();
    assert!(error.ends_with(ENGLISH), "the engine and automation keep the English diagnostic: {error}");
    assert_eq!(app.ui.status, "L'exposition exige un document RVB ou en niveaux de gris (celui-ci est Couleur CMJN)", "the status names the reason only");
    assert!(app.ui.status_error);
}

#[test]
fn a_missing_translation_shows_the_english_sentence() {
    let mut app = cmyk_app();
    let _ = crate::i18n::with_language(crate::i18n::fixture_lang("fr", ""), || app.run("image.adjustments.exposure", json!({})));
    assert_eq!(app.ui.status, ENGLISH);
}

#[test]
fn the_shortcut_path_translates_the_greyed_reason() {
    let mut app = cmyk_app();
    let ctx = app.ctx().clone();
    crate::i18n::with_language(crate::i18n::fixture_lang("fr", CATALOG), || crate::shortcut_dispatch::dispatch(&mut app, &ctx, "image.adjustments.exposure"));
    assert!(app.ui.status.contains("celui-ci est Couleur CMJN"), "{}", app.ui.status);
    assert!(!app.ui.status.contains("this one is"), "{}", app.ui.status);
}

#[test]
fn a_failed_action_step_shows_the_translated_refusal() {
    let mut app = cmyk_app();
    let failed = json!({"failed": {"step": 0, "id": "image.adjustments.exposure", "error": ENGLISH}});
    crate::i18n::with_language(crate::i18n::fixture_lang("fr", CATALOG), || crate::actions::report_play(&mut app, &failed));
    assert!(app.ui.status.contains("celui-ci est Couleur CMJN"), "{}", app.ui.status);
}

/// What comes before the refusal in a longer message (a nested action's step, a batch's first failure) is kept; only
/// the refusal is translated.
#[test]
fn what_comes_before_the_refusal_is_kept() {
    let mut app = cmyk_app();
    let nested = format!("action `Inner` step 2 failed: {ENGLISH}");
    let failed = json!({"failed": {"step": 0, "id": "actions.play", "error": nested}});
    crate::i18n::with_language(crate::i18n::fixture_lang("fr", CATALOG), || crate::actions::report_play(&mut app, &failed));
    assert!(app.ui.status.starts_with("Step 1 (actions.play) failed: action `Inner` step 2 failed: "), "{}", app.ui.status);
    assert!(app.ui.status.ends_with("(celui-ci est Couleur CMJN)"), "{}", app.ui.status);
    let batch = format!("Batch: 3 file(s) failed, 0 saved; first failure `a.psd`: {ENGLISH}");
    let shown = crate::i18n::with_language(crate::i18n::fixture_lang("fr", CATALOG), || crate::app::translated_refusal(&batch)).unwrap();
    assert!(shown.starts_with("Batch: 3 file(s) failed, 0 saved; first failure `a.psd`: L'exposition exige"), "{shown}");
    assert_eq!(crate::app::translated_refusal("Batch: 3 file(s) failed: out of memory"), None, "other errors are left alone");
}

/// The GUI's source key is the engine's sentence and every mode name the engine emits is translated, so a rewording on
/// either side cannot silently leave the GUI in English.
#[test]
fn the_gui_keys_follow_the_engines_sentence_and_every_mode_it_names() {
    let template = photocraft_engine::adjust_cmds::EXPOSURE_MODE_REFUSAL;
    let catalog: &'static str = format!("\t{template}\t[{{mode}}]\n\tCMYK Color\tM1\n\tLab Color\tM2\n\tIndexed Color\tM3\n\tMultichannel\tM4\n").leak();
    let french = crate::i18n::fixture_lang("fr", catalog);
    let documents =
        [("cmyk", None, "[M1]"), ("lab", None, "[M2]"), ("rgb", Some("image.mode.indexedColor"), "[M3]"), ("rgb", Some("image.mode.multichannel"), "[M4]")];
    for (mode, convert, expected) in documents {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
        app.run("file.new", json!({"width": 8, "height": 8, "mode": mode, "depth": 8, "background": "white"})).unwrap();
        if let Some(command) = convert {
            let params = if command.ends_with("indexedColor") { json!({"palette": "exact", "dither": "none", "forced": "none"}) } else { json!({}) };
            app.run(command, params).unwrap();
        }
        let result = crate::i18n::with_language(french, || app.run("image.adjustments.exposure", json!({})));
        let error = result.unwrap_err();
        assert!(photocraft_engine::adjust_cmds::exposure_mode_refusal_parts(&error).is_some(), "the engine's sentence is the one the app reads: {error}");
        assert!(app.ui.status.ends_with(expected), "{mode} {convert:?}: {}", app.ui.status);
    }
}

/// A greyed Brightness/Contrast run (a hidden pixel layer) shows only the translated alert, not the engine's
/// "command `…` is not available right now: " wrapper (#14359).
#[test]
fn a_greyed_brightness_contrast_run_shows_only_the_translated_alert() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 8, "height": 8, "background": "white"})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    let layer = app.session.active().and_then(|st| st.active_layer).unwrap();
    app.run("layer.setProps", json!({"layer": layer.0, "visible": false})).unwrap();
    let alert = photocraft_engine::adjust_cmds::BRIGHTNESS_CONTRAST_UNAVAILABLE;
    let catalog: &'static str = format!("\t{alert}\tCommande indisponible\n").leak();
    let result =
        crate::i18n::with_language(crate::i18n::fixture_lang("fr", catalog), || app.run("image.adjustments.brightnessContrast", json!({"brightness": 10})));
    assert!(result.unwrap_err().ends_with(alert), "the engine keeps the English alert");
    assert_eq!(app.ui.status, "Commande indisponible");
}

/// A failed action step on a greyed command shows the translated reason without the engine's "command `id` is not
/// available right now: " wrapper (the step line already names the command), while the outer text of a nested
/// action failure stays.
#[test]
fn a_failed_step_on_a_greyed_command_drops_the_engine_wrapper() {
    let mut app = cmyk_app();
    let alert = photocraft_engine::adjust_cmds::BRIGHTNESS_CONTRAST_UNAVAILABLE;
    let sentence = photocraft_engine::adjust_cmds::EXPOSURE_MODE_REFUSAL;
    let catalog: &'static str = format!("\t{alert}\tCommande indisponible\n\t{sentence}\t[{{mode}}]\n").leak();
    let french = crate::i18n::fixture_lang("fr", catalog);
    let cases = [
        ("image.adjustments.brightnessContrast", alert.to_string(), "Commande indisponible"),
        ("image.adjustments.exposure", ENGLISH.to_string(), "[CMYK Color]"),
    ];
    for (id, reason, shown) in cases {
        let error = format!("command `{id}` is not available right now: {reason}");
        let failed = json!({"failed": {"step": 0, "id": id, "error": error}});
        crate::i18n::with_language(french, || crate::actions::report_play(&mut app, &failed));
        assert_eq!(app.ui.status, format!("Step 1 ({id}) failed: {shown}"));
        assert!(!app.ui.status.contains("command `"), "{}", app.ui.status);
        let nested = json!({"failed": {"step": 0, "id": "actions.play", "error": format!("action `Inner` step 2 failed: {error}")}});
        crate::i18n::with_language(french, || crate::actions::report_play(&mut app, &nested));
        assert!(app.ui.status.ends_with(&format!("action `Inner` step 2 failed: {shown}")), "{}", app.ui.status);
        assert!(!app.ui.status.contains("is not available right now"), "{}", app.ui.status);
    }
}
