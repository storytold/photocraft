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
fn the_script_at_the_character_decides_within_one_run() {
    let mut engine = TextEngine::new();
    // One Dutch run in two scripts: the face's Latin script has a Dutch entry, and it has no Cyrillic script.
    let mixed = layer(&[("Breuk Дробь", Some("nl"))]);
    let mut at = |ci: usize| engine.fonts.opentype_features_at(&mixed, ci).expect("the bundled face is readable");
    let latin = at(1);
    let cyrillic = at("Breuk Д".chars().count());
    let space = at("Breuk".chars().count());
    let past_the_end = at(1000);
    assert!(!latin.contains("frac"), "{:?}", latin.tags());
    // The Cyrillic text reads `DFLT`, as it does in a run of its own, whatever letter the run starts with.
    assert!(cyrillic.contains("frac"), "{:?}", cyrillic.tags());
    assert_eq!(cyrillic, offered(&mut engine, "Дробь", Some("nl")));
    // A character with no script takes the script of the text before it.
    assert_eq!(space, latin);
    assert_eq!(past_the_end, cyrillic);
}

#[test]
fn punctuation_inside_a_script_block_takes_no_script() {
    let mut engine = TextEngine::new();
    let latin = offered(&mut engine, "Breuk", Some("nl"));
    // Common characters in the Arabic, Devanagari, Thai, Georgian and Mongolian blocks: the comma, question mark and
    // tatweel, the danda, the currency sign, the paragraph separator and the comma. None may move the lookup off the
    // Latin Dutch entry onto `DFLT`, which offers Fractions.
    for mark in ['\u{60C}', '\u{61F}', '\u{640}', '\u{964}', '\u{E3F}', '\u{10FB}', '\u{1802}'] {
        assert_eq!(offered(&mut engine, &format!("{mark}Breuk"), Some("nl")), latin, "U+{:04X}", u32::from(mark));
    }
}

#[test]
fn latin_letters_outside_the_basic_blocks_read_the_latin_script() {
    let mut engine = TextEngine::new();
    let latin = offered(&mut engine, "Breuk", Some("nl"));
    // IPA, modifier, phonetic, Extended-C, -D and -E letters, a Roman numeral and a ligature, alone in a Dutch run: each
    // is Latin, so the lookup stays on the Latin Dutch entry instead of falling to `DFLT`, which offers Fractions.
    for letter in ['\u{259}', '\u{25B}', '\u{2B0}', '\u{1D00}', '\u{2C65}', '\u{A78C}', '\u{AB30}', '\u{2160}', '\u{FB01}'] {
        assert_eq!(offered(&mut engine, &letter.to_string(), Some("nl")), latin, "U+{:04X}", u32::from(letter));
    }
}

#[test]
fn a_missing_family_leaves_the_features_unknown() {
    let mut engine = TextEngine::new();
    let missing = TextLayer { text: "Breuk".into(), runs: vec![run("Breuk", "No Such Family 18314", Some("nl"))], ..Default::default() };
    assert_eq!(engine.fonts.opentype_features_at(&missing, 0), None);
}

#[test]
fn letters_outside_their_scripts_main_block_read_their_own_script() {
    let mut engine = TextEngine::new();
    // Each letter after Dutch Latin text, beside a letter of the same script from that script's main block: a Greek
    // phonetic letter, a Coptic letter, a Cyrillic modifier letter, an Armenian ligature, a Georgian capital
    // (Mtavruli). Each reads its own script, as the main-block letter does, instead of borrowing Latin from the text
    // before it.
    let pairs = [('\u{1D26}', '\u{3B3}'), ('\u{2C80}', '\u{3E2}'), ('\u{1D2B}', '\u{43B}'), ('\u{FB13}', '\u{574}'), ('\u{1C90}', '\u{10D0}')];
    let mut at_end = |letter: char| {
        let text = format!("Breuk {letter}");
        let at = text.chars().count() - 1;
        engine.fonts.opentype_features_at(&layer(&[(&text, Some("nl"))]), at).expect("the bundled face is readable")
    };
    let latin = at_end('k');
    for (outside, main) in pairs {
        assert_eq!(at_end(outside), at_end(main), "U+{:04X}", u32::from(outside));
    }
    // The Greek letter reads `DFLT`, which offers Fractions; the Latin Dutch entry does not.
    let greek = at_end('\u{1D26}');
    assert!(greek.contains("frac") && !latin.contains("frac"), "{:?} {:?}", greek.tags(), latin.tags());
}

#[test]
fn letters_of_scripts_without_an_entry_keep_their_own_script() {
    let mut engine = TextEngine::new();
    let mut at_end = |text: &str| {
        let at = text.chars().count() - 1;
        engine.fonts.opentype_features_at(&layer(&[(text, Some("nl"))]), at).expect("the bundled face is readable")
    };
    let latin = at_end("Breuk");
    // A N'Ko, Cherokee, Javanese and Adlam letter, a Braille pattern and an unassigned code point after Dutch Latin
    // text: none borrows Latin from the text before it, so each reads `DFLT` (which offers Fractions) as it does
    // alone, not the Latin Dutch entry (which does not).
    for letter in ['\u{7CA}', '\u{13A0}', '\u{A984}', '\u{1E900}', '\u{2801}', '\u{378}'] {
        let after_latin = at_end(&format!("Breuk {letter}"));
        assert_eq!(after_latin, at_end(&letter.to_string()), "U+{:04X}", u32::from(letter));
        assert!(after_latin.contains("frac") && !latin.contains("frac"), "U+{:04X} {:?}", u32::from(letter), after_latin.tags());
    }
    // Common characters outside the listed scripts' blocks still take the script of the text before them: a
    // mathematical bold capital, the euro sign, a box-drawing line.
    for neutral in ['\u{1D400}', '\u{20AC}', '\u{2500}'] {
        assert_eq!(at_end(&format!("Breuk {neutral}")), latin, "U+{:04X}", u32::from(neutral));
    }
}

#[test]
fn a_language_the_face_has_an_entry_for_reads_it_under_its_registry_tag() {
    let mut engine = TextEngine::new();
    // Crimean Tatar (`crh`) is the face's `CRT ` language system, which lists `locl`; the Latin default does not.
    let crimean_tatar = offered(&mut engine, "Kesir 1/2", Some("crh"));
    let unlisted = offered(&mut engine, "Kesir 1/2", Some("qaa"));
    assert!(crimean_tatar.contains("locl"), "{:?}", crimean_tatar.tags());
    assert!(!unlisted.contains("locl"), "a language without an OpenType tag keeps the default language system: {:?}", unlisted.tags());
}
