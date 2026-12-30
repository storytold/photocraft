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

/// Every tag a Type › OpenType row sets, the twenty stylistic sets included.
const MENU_TAGS: [&str; 34] = [
    "liga", "clig", "calt", "dlig", "swsh", "onum", "salt", "titl", "ornm", "ordn", "frac", "lnum", "pnum", "tnum", "ss01", "ss02", "ss03", "ss04", "ss05",
    "ss06", "ss07", "ss08", "ss09", "ss10", "ss11", "ss12", "ss13", "ss14", "ss15", "ss16", "ss17", "ss18", "ss19", "ss20",
];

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

/// What the bundled monospace face offers to the character at byte `at` of `text` in `language`, read from the face
/// itself ([`crate::opentype_features::features_for`]): for the letters of scripts the face has no glyphs for, which
/// [`FontDb::opentype_features_at`] leaves to the fallback face that draws them.
fn face_features(text: &str, at: usize, language: Option<&str>) -> AvailableFeatures {
    let font = skrifa::FontRef::new(&crate::fonts::JETBRAINS_MONO_REGULAR).expect("the bundled face is readable");
    crate::opentype_features::features_for(&font, text, at, language)
}

/// [`face_features`] at the last character of `text`, in Dutch.
fn dutch_at_last_char(text: &str) -> AvailableFeatures {
    face_features(text, text.len() - text.chars().next_back().map_or(0, char::len_utf8), Some("nl"))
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
    // Shared symbols and marks added by the latest Unicode versions (a currency sign, combining marks) after a Dutch
    // word take the word's script too, not a script of their own.
    for symbol in ['\u{20C2}', '\u{1ADE}', '\u{1AEC}'] {
        assert_eq!(face_features(&format!("Breuk{symbol}"), "Breuk".len(), Some("nl")), latin, "U+{:04X}", u32::from(symbol));
    }
}

#[test]
fn latin_letters_outside_the_basic_blocks_read_the_latin_script() {
    let mut engine = TextEngine::new();
    let latin = offered(&mut engine, "Breuk", Some("nl"));
    // IPA, modifier, phonetic, Extended-C, -D and -E letters, a Roman numeral and a ligature, alone in a Dutch run: each
    // is Latin, so the lookup stays on the Latin Dutch entry instead of falling to `DFLT`, which offers Fractions.
    for letter in ['\u{259}', '\u{25B}', '\u{2B0}', '\u{1D00}', '\u{2C65}', '\u{A78C}', '\u{AB30}', '\u{2160}', '\u{FB01}'] {
        assert_eq!(face_features(&letter.to_string(), 0, Some("nl")), latin, "U+{:04X}", u32::from(letter));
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
    // Each letter after Dutch Latin text, beside a letter of the same script from that script's main block: a Greek
    // phonetic letter, a Coptic letter, a Cyrillic modifier letter, an Armenian ligature, a Georgian capital
    // (Mtavruli). Each reads its own script, as the main-block letter does, instead of borrowing Latin from the text
    // before it.
    let pairs = [('\u{1D26}', '\u{3B3}'), ('\u{2C80}', '\u{3E2}'), ('\u{1D2B}', '\u{43B}'), ('\u{FB13}', '\u{574}'), ('\u{1C90}', '\u{10D0}')];
    let at_end = |letter: char| dutch_at_last_char(&format!("Breuk {letter}"));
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
    let at_end = dutch_at_last_char;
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

#[test]
fn the_script_of_a_letter_is_its_unicode_script_whatever_the_script() {
    use crate::opentype_features::script_char_at;
    // Scripts a hand-written list would leave out read their own script, so the face's table for it is asked for.
    for (letter, script) in [('\u{13A0}', "Cher"), ('\u{7CA}', "Nkoo"), ('\u{A984}', "Java"), ('\u{3105}', "Bopo"), ('\u{1E900}', "Adlm"), ('b', "Latn")] {
        assert_eq!(script_char_at(&letter.to_string(), 0).map(|(_, tag)| tag.to_string()).as_deref(), Some(script), "U+{:04X}", u32::from(letter));
    }
    // Digits and punctuation have none.
    assert_eq!(script_char_at("1/2", 0), None);
}

#[test]
fn every_chinese_tag_is_shaped_as_simplified_chinese() {
    use crate::opentype_language_tags::language_system_tags;
    // The layout hands the shaper the primary language subtag only, so `zh-Hant`, `zh-TW` and `zh-HK` all resolve to
    // `ZHS `, never `ZHT ` or `ZHH `.
    for language in ["zh", "zh-Hans", "zh-Hant", "zh-TW", "zh-MO", "zh-HK", "zh-Hans-HK", "zh_Hant_TW", "ZH-hant"] {
        let tags: Vec<String> = language_system_tags(language).iter().map(ToString::to_string).collect();
        assert_eq!(tags, ["ZHS "], "{language}");
    }
}

#[test]
fn language_tags_are_those_the_shaper_tries_in_its_order() {
    use crate::opentype_language_tags::language_system_tags;
    let tags = |language: &str| language_system_tags(language).iter().map(ToString::to_string).collect::<Vec<_>>();
    // Another tag than the old table had.
    assert_eq!(tags("ig"), ["IBO "]);
    assert_eq!(tags("tl"), ["TGL "]);
    assert_eq!(tags("kab"), ["KAB0", "BBR "]);
    // Several tags, the first the face has wins.
    assert_eq!(tags("ml"), ["MAL ", "MLR "]);
    assert_eq!(tags("id"), ["IND ", "MLY "]);
    assert_eq!(tags("ko"), ["KOR ", "KOH "]);
    assert_eq!(tags("dv"), ["DIV ", "DHV "]);
    assert_eq!(tags("mo"), ["MOL ", "ROM "]);
    assert_eq!(tags("hy"), ["HYE0", "HYE "]);
    // Languages the old table did not list.
    for language in ["ht", "tw", "qu", "ay", "ia", "kmr", "kbd", "krc", "ady", "sh", "cnr", "hyw"] {
        assert!(!tags(language).is_empty(), "{language}");
    }
    // A three-letter code the registry does not list is its own tag; a longer or shorter one has none.
    assert_eq!(tags("qaa-Latn"), ["QAA "]);
    assert!(tags("x").is_empty() && tags("").is_empty());
}

/// Latin text with fractions in it.
const FRACTIONS: &str = "Breuk 1/2 3/4";

/// The glyphs a run of [`FRACTIONS`] in `language` is drawn with, with `frac` on or off.
fn glyphs_with_frac(engine: &mut TextEngine, language: &str, frac: bool) -> Vec<u32> {
    use photocraft_doc::text::FontFeature;
    let features = if frac { vec![FontFeature { tag: "frac".into(), value: 1 }] } else { Vec::new() };
    let text = FRACTIONS;
    let style = CharStyle { font_family: MONO_FAMILY.into(), size_pt: 24.0, language: Some(language.into()), features, ..Default::default() };
    let layer = TextLayer { text: text.into(), runs: vec![TextRun { len: text.len(), style }], ..Default::default() };
    engine.layout(&layer, 72.0).glyphs.iter().map(|glyph| glyph.id).collect()
}

#[test]
fn the_lookup_agrees_with_the_glyphs_the_shaper_draws() {
    let mut engine = TextEngine::new();
    // The face has `frac` in its default Latin language system and Turkish one, not in its Dutch and Crimean Tatar
    // ones: the row's feature is offered exactly when it changes what is drawn, whatever the language tag's form.
    let languages = ["nl", "nl-BE", "tr", "crh", "en", "zh-Hant", "zh-HK", "zh-Hans-HK", "ig", "tl", "fil", "ml", "id", "ko", "hy", "ht", "tw", "qaa"];
    let (mut changed, mut unchanged) = (0, 0);
    for language in languages {
        let drawn = glyphs_with_frac(&mut engine, language, true) != glyphs_with_frac(&mut engine, language, false);
        let offered = offered(&mut engine, FRACTIONS, Some(language)).contains("frac");
        assert_eq!(
            offered,
            drawn,
            "{language}: frac {} by the lookup, {} by the shaper",
            if offered { "offered" } else { "not offered" },
            if drawn { "drawn" } else { "not drawn" }
        );
        if drawn {
            changed += 1;
        } else {
            unchanged += 1;
        }
    }
    assert!(changed > 0 && unchanged > 0, "the comparison sees both outcomes");
}

#[test]
fn a_run_with_a_postscript_name_reads_the_face_layout_draws() {
    let mut engine = TextEngine::new();
    let named = |family: &str| {
        let style = CharStyle {
            font_family: family.into(),
            size_pt: 24.0,
            language: Some("nl".into()),
            postscript_name: Some("JetBrainsMono-Regular".into()),
            ..Default::default()
        };
        TextLayer { text: "Breuk".into(), runs: vec![TextRun { len: 5, style }], ..Default::default() }
    };
    let mono = offered(&mut engine, "Breuk", Some("nl"));
    let inter = layer(&[("Breuk", Some("nl"))]);
    let inter = TextLayer { runs: vec![run("Breuk", crate::fonts::DEFAULT_FAMILY, Some("nl"))], ..inter };
    let inter = engine.fonts.opentype_features_at(&inter, 0).expect("the bundled face is readable");
    assert_ne!(inter, mono, "the two faces offer different features for Dutch");
    // An installed family that does not hold the PostScript face: layout moves the run to the family that does.
    assert_eq!(engine.fonts.opentype_features_at(&named(crate::fonts::DEFAULT_FAMILY), 0), Some(mono.clone()));
    // A family that is not installed: layout draws the named face all the same.
    assert_eq!(engine.fonts.opentype_features_at(&named("No Such Family 18314"), 0), Some(mono));
}

#[test]
fn text_a_fallback_face_draws_leaves_the_features_unknown() {
    let mut engine = TextEngine::new();
    let language = Some("nl");
    // The bundled face has no Japanese letters: layout draws them with a fallback face this does not read.
    assert_eq!(engine.fonts.opentype_features_at(&layer(&[("こんにちは", language)]), 0), None);
    assert_eq!(engine.fonts.opentype_features_at(&layer(&[("Breuk こ", language)]), "Breuk ".len()), None);
    // The Latin text before it is the named face's.
    assert!(engine.fonts.opentype_features_at(&layer(&[("Breuk こ", language)]), 1).is_some());
    // Neutral text takes the script of the text around it, which decides the face.
    assert!(engine.fonts.opentype_features_at(&layer(&[("Breuk 1/2", language)]), "Breuk 1".len()).is_some());
    // The same for a run with no language, as in an opened PSD (#32343).
    assert_eq!(engine.fonts.opentype_features_at(&layer(&[("こんにちは", None)]), 0), None);
}

#[test]
fn a_selection_that_spans_runs_offers_what_any_run_offers() {
    let mut engine = TextEngine::new();
    let two = layer(&[("Breuk ", Some("nl")), ("Fraction", Some("en"))]);
    let over = |engine: &mut TextEngine, layer: &TextLayer, range: Option<[usize; 2]>| engine.fonts.opentype_features_over(layer, range);
    // The whole layer, and a range over both runs: English has Fractions, Dutch does not.
    assert!(over(&mut engine, &two, None).expect("readable").contains("frac"));
    assert!(over(&mut engine, &two, Some([2, 9])).expect("readable").contains("frac"));
    // Only the Dutch run.
    assert!(!over(&mut engine, &two, Some([0, 6])).expect("readable").contains("frac"));
    // A caret reads the run it is in.
    assert!(!over(&mut engine, &two, Some([2, 2])).expect("readable").contains("frac"));
    // One run in two scripts: the Cyrillic text reads `DFLT`, which has Fractions, though the run starts in Latin.
    let mixed = layer(&[("Breuk Дробь", Some("nl"))]);
    assert!(over(&mut engine, &mixed, None).expect("readable").contains("frac"));
    assert!(!over(&mut engine, &mixed, Some([0, 5])).expect("readable").contains("frac"));
    // A run with no language: no language-specific result for the selection.
    let unset = layer(&[("Breuk ", Some("nl")), ("Fraction", None)]);
    assert!(!over(&mut engine, &unset, None).expect("readable").by_language());
    // A missing font in the selection leaves it unknown.
    let missing = TextLayer {
        text: "Breuk Fraction".into(),
        runs: vec![run("Breuk ", MONO_FAMILY, Some("nl")), run("Fraction", "No Such Family 18314", Some("en"))],
        ..Default::default()
    };
    assert_eq!(over(&mut engine, &missing, None), None);
}
