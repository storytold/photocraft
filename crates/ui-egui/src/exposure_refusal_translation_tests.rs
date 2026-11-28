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
    assert!(result.unwrap_err().ends_with(ENGLISH), "the engine and automation keep the English diagnostic");
    assert_eq!(app.ui.status, "L'exposition exige un document RVB ou en niveaux de gris (celui-ci est Couleur CMJN)");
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
