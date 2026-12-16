//! The OpenType features a face offers to a run follow the run's script and language (#18314).
//!
//! Facts of the bundled JetBrains Mono these tests rely on (its `GSUB` script list): the Latin script's default
//! language system and the `DFLT` script list `frac` and `ordn` but not `locl`; its Turkish language system lists
//! `frac`, `ordn` and `locl`; its Dutch language system lists `locl` only; it has no English language system and no
//! Cyrillic script.

use photocraft_doc::TextLayer;
use photocraft_doc::text::{CharStyle, TextRun};

use crate::TextEngine;
use crate::fonts::MONO_FAMILY;
use crate::opentype_features::AvailableFeatures;

/// Every tag a Type › OpenType row sets.
const MENU_TAGS: [&str; 15] = ["liga", "clig", "calt", "dlig", "swsh", "onum", "salt", "titl", "ornm", "ordn", "frac", "lnum", "pnum", "tnum", "ss01"];

fn run(text: &str, family: &str, language: Option<&str>) -> TextRun {
    let style = CharStyle { font_family: family.into(), size_pt: 24.0, language: language.map(str::to_owned), ..Default::default() };
    TextRun { len: text.len(), style }
}

fn layer(runs: &[(&str, Option<&str>)]) -> TextLayer {
    let text: String = runs.iter().map(|(text, _)| *text).collect();
    TextLayer { text, runs: runs.iter().map(|(text, language)| run(text, MONO_FAMILY, *language)).collect(), ..Default::default() }
}

/// What the bundled monospace face offers to `text` in `language`.
fn offered(engine: &mut TextEngine, text: &str, language: Option<&str>) -> AvailableFeatures {
    engine.fonts.opentype_features_at(&layer(&[(text, language)]), 0).expect("the bundled face is readable")
}

#[test]
fn each_language_gets_the_features_of_its_own_language_system() {
    let mut engine = TextEngine::new();
    let turkish = offered(&mut engine, "Kesir 1/2", Some("tr"));
    let dutch = offered(&mut engine, "Breuk 1/2", Some("nl"));
    // The same face: Fractions and Ordinals for Turkish, neither for Dutch.
    assert!(turkish.contains("frac") && turkish.contains("ordn"), "{:?}", turkish.tags());
    assert!(!dutch.contains("frac") && !dutch.contains("ordn"), "{:?}", dutch.tags());
    assert!(dutch.contains("locl"), "Dutch reads its own language system: {:?}", dutch.tags());
    assert!(turkish.by_language() && dutch.by_language());
    // Nothing a Type › OpenType row sets is left for Dutch.
    assert!(MENU_TAGS.iter().all(|tag| !dutch.contains(tag)), "{:?}", dutch.tags());
}

#[test]
fn a_language_the_face_has_no_entry_for_falls_back_to_the_default_language_system() {
    let mut engine = TextEngine::new();
    let english = offered(&mut engine, "Fraction 1/2", Some("en-US"));
    let unlisted = offered(&mut engine, "Fraction 1/2", Some("qaa"));
    assert!(english.contains("frac") && english.contains("ordn"), "{:?}", english.tags());
    // `locl` is only in the language systems the face has, not in its default one.
    assert!(!english.contains("locl"), "{:?}", english.tags());
    assert_eq!(english, unlisted, "a language without an OpenType tag reads the same default language system");
}

#[test]
fn a_run_with_no_language_keeps_the_font_only_result() {
    let mut engine = TextEngine::new();
    let none = offered(&mut engine, "Fraction 1/2", None);
    assert!(!none.by_language());
    // Every feature the face lists, whichever language system lists it.
    assert!(none.contains("frac") && none.contains("ordn") && none.contains("locl"), "{:?}", none.tags());
    for language in ["nl", "tr", "en"] {
        let one = offered(&mut engine, "Fraction 1/2", Some(language));
        assert!(one.tags().iter().all(|tag| none.contains(tag)), "{language}: {:?} within {:?}", one.tags(), none.tags());
    }
    // An empty language is no language.
    assert_eq!(offered(&mut engine, "Fraction 1/2", Some("")).tags(), none.tags());
}

#[test]
fn the_script_of_the_text_picks_the_script_table() {
    let mut engine = TextEngine::new();
    let latin = offered(&mut engine, "Breuk", Some("nl"));
    // The face has no Cyrillic script, so Cyrillic text reads `DFLT`, which has no Dutch entry: its default
    // language system applies.
    let cyrillic = offered(&mut engine, "Дробь", Some("nl"));
    assert!(!latin.contains("frac"), "{:?}", latin.tags());
    assert!(cyrillic.contains("frac"), "{:?}", cyrillic.tags());
    // Digits and punctuation take no script of their own: the first letter decides.
    assert_eq!(offered(&mut engine, "1/2 Breuk", Some("nl")), latin);
}

#[test]
fn the_run_at_the_character_decides() {
    let mut engine = TextEngine::new();
    let two = layer(&[("Breuk ", Some("nl")), ("Fraction", Some("en"))]);
    let mut at = |ci: usize| engine.fonts.opentype_features_at(&two, ci).expect("the bundled face is readable");
    assert!(!at(1).contains("frac"));
    assert!(at("Breuk ".len() + 1).contains("frac"));
    // Past the end: the last run.
    assert!(at(1000).contains("frac"));
}

#[test]
fn a_missing_family_leaves_the_features_unknown() {
    let mut engine = TextEngine::new();
    let missing = TextLayer { text: "Breuk".into(), runs: vec![run("Breuk", "No Such Family 18314", Some("nl"))], ..Default::default() };
    assert_eq!(engine.fonts.opentype_features_at(&missing, 0), None);
}
