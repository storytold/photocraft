//! The hyphenation limits of a paragraph (#29151): which words of a box they let hyphenate, and
//! that a PSD keeps them.

use photocraft_doc::TextLayer;
use photocraft_doc::text::{CharStyle, ParagraphRun, ParagraphStyle, TextAlign, TextRun, TextShape};

use crate::TextEngine;
use crate::engine_data::Value as E;

fn boxed(text: &str, size_pt: f32, width: f32, style: ParagraphStyle) -> TextLayer {
    TextLayer {
        text: text.into(),
        runs: vec![TextRun { len: text.len(), style: CharStyle { font_family: "Inter".into(), size_pt, ..Default::default() } }],
        paragraphs: vec![ParagraphRun { len: text.len(), style }],
        shape: TextShape::Box { x: 0.0, y: 0.0, width, height: 2000.0 },
        ..Default::default()
    }
}

/// The lines `text` breaks into, a hyphen after each that ends inside a word.
fn lines(e: &mut TextEngine, layer: &TextLayer, dpi: f32) -> Vec<String> {
    let layout = e.layout(layer, dpi);
    let line = |r: &std::ops::Range<usize>| {
        let inside = |c: Option<char>| c.is_some_and(char::is_alphabetic);
        let split = inside(layer.text[..r.end].chars().next_back()) && inside(layer.text[r.end..].chars().next());
        format!("{}{}", layer.text[r.clone()].trim(), if split { "-" } else { "" })
    };
    layout.lines.iter().map(|l| line(&l.range)).collect()
}

/// Each limit against the lines measured in the reference application (the same text in a box where
/// its lines are as full).
#[test]
fn limits_decide_which_words_hyphenate() {
    if !crate::hyphen_tests::has_hyphenation_data() {
        return;
    }
    const TEXT: &str = "Extraordinary international communication representatives demonstrated considerable understanding.";
    const CAPITALS: &str = "Extraordinary INTERNATIONAL";
    const DEFAULTS: &str = "Extraordinary inter- / national communica- / tion representatives / demonstrated con- / siderable under- / standing.";
    const WHOLE: &str = "Extraordinary / international / communication / representatives / demonstrated / considerable / understanding.";
    let on = ParagraphStyle { hyphenate: true, ..Default::default() };
    let long_ends = |limit| ParagraphStyle { hyphenate_before_last: 8, hyphenation_zone: 0.0, hyphenate_limit: limit, ..on.clone() };
    let cases = [
        ("defaults", TEXT, on.clone(), DEFAULTS),
        (
            "words longer than 12",
            TEXT,
            ParagraphStyle { hyphenate_word_size: 12, ..on.clone() },
            "Extraordinary inter- / national communica- / tion representatives / demonstrated / considerable under- / standing.",
        ),
        ("after first 6", TEXT, ParagraphStyle { hyphenate_after_first: 6, ..on.clone() }, WHOLE),
        (
            "before last 8, limit 1",
            TEXT,
            long_ends(1),
            "Extraordinary inter- / national / communication rep- / resentatives / demonstrated con- / siderable / understanding.",
        ),
        (
            "before last 8, limit 2",
            TEXT,
            long_ends(2),
            "Extraordinary inter- / national commu- / nication / representatives / demonstrated con- / siderable under- / standing.",
        ),
        (
            "before last 8, limit 3",
            TEXT,
            long_ends(3),
            "Extraordinary inter- / national commu- / nication repre- / sentatives / demonstrated con- / siderable under- / standing.",
        ),
        ("zone 120", TEXT, ParagraphStyle { hyphenation_zone: 120.0, ..on.clone() }, WHOLE),
        ("zone 120, justified", TEXT, ParagraphStyle { hyphenation_zone: 120.0, align: TextAlign::JustifyLeft, ..on.clone() }, DEFAULTS),
        ("capitals", CAPITALS, on.clone(), "Extraordinary IN- / TERNATIONAL"),
        ("no capitalized words", CAPITALS, ParagraphStyle { hyphenate_capitalized: false, ..on.clone() }, "Extraordinary / INTERNATIONAL"),
    ];
    let mut e = TextEngine::new();
    for (name, text, style, expected) in cases {
        // The zone is in document pixels: the same pixels break alike at twice the resolution.
        for dpi in [72.0, 144.0] {
            let layer = boxed(text, 14.0 * 72.0 / dpi, 140.0, style.clone());
            assert_eq!(lines(&mut e, &layer, dpi).join(" / "), expected, "{name} at {dpi} ppi");
        }
    }
    // A word that fills its line past the limit breaks where the line is full, without a hyphen.
    for (limit, hyphens) in [(0, 3), (1, 2)] {
        let layer = boxed("incomprehensibilities understanding", 14.0, 60.0, ParagraphStyle { hyphenate_limit: limit, ..on.clone() });
        let layout = e.layout(&layer, 72.0);
        let hyphen = e.layout(&boxed("-", 14.0, 60.0, on.clone()), 72.0).glyphs[0].id;
        assert_eq!(layout.glyphs.iter().filter(|g| g.id == hyphen).count(), hyphens, "limit {limit}: {:?}", layout.lines);
    }
}

/// The `Txt2` properties of the paragraph runs of `block`'s first text object, with their lengths.
fn txt2_paragraphs(block: &[u8]) -> Vec<(i64, E)> {
    let txt2 = crate::psd::parse_txt2(block).unwrap();
    let object = &txt2.path(&["1", "1"]).and_then(E::as_array).unwrap()[0];
    let runs = object.path(&["0", "5", "0"]).and_then(E::as_array).unwrap();
    runs.iter().map(|r| (r.get("1").and_then(E::as_i64).unwrap(), r.path(&["0", "0", "5"]).cloned().unwrap_or_else(E::dict))).collect()
}

/// A PSD keeps each paragraph's limits: in `EngineData`, and in the `Txt2` keys the reference
/// application reads them from, the only place for capitalized words and for "no limit" as it
/// writes it.
#[test]
fn psd_keeps_each_paragraphs_limits() {
    let set = ParagraphStyle {
        hyphenate: true,
        hyphenate_word_size: 9,
        hyphenate_after_first: 3,
        hyphenate_before_last: 4,
        hyphenate_limit: 5,
        hyphenation_zone: 12.5,
        hyphenate_capitalized: false,
        ..Default::default()
    };
    let text = "One\nTwo";
    let mut layer = boxed(text, 20.0, 100.0, set.clone());
    layer.paragraphs =
        vec![ParagraphRun { len: 4, style: set.clone() }, ParagraphRun { len: 3, style: ParagraphStyle { hyphenate: true, ..Default::default() } }];
    let styles = |t: &TextLayer| t.paragraph_runs().iter().map(|r| (r.len, r.style.clone())).collect::<Vec<_>>();
    // The reference says 8 in EngineData for the second paragraph's "no limit".
    let tysh = {
        let mut tysh = crate::psd::parse_tysh(&crate::psd::build_tysh(&layer, 144.0, None).unwrap()).unwrap();
        let mut e = crate::psd::engine_data(&tysh.text).unwrap();
        let Some(E::Array(runs)) = e.get_mut("EngineDict").and_then(|d| d.get_mut("ParagraphRun")).and_then(|r| r.get_mut("RunArray")) else {
            panic!("paragraph runs")
        };
        runs[1].get_mut("ParagraphSheet").and_then(|s| s.get_mut("Properties")).unwrap().set("ConsecutiveHyphens", E::Int(8));
        tysh.text.items.iter_mut().find(|(k, _)| k.is("EngineData")).unwrap().1 = craft_psd::descriptor::Value::RawData(crate::engine_data::write(&e));
        crate::psd::set_text_index(&crate::psd::write_tysh(&tysh).unwrap(), 0).unwrap()
    };
    let without_txt2 = crate::psd::text_layer_from_tysh(&tysh, 144.0).unwrap();
    let first = &without_txt2.paragraphs[0].style;
    assert_eq!(*first, ParagraphStyle { hyphenate_capitalized: true, ..set.clone() }, "EngineData holds all but capitalized words");
    assert_eq!(without_txt2.paragraphs[1].style.hyphenate_limit, 8);

    assert!(crate::psd::needs_txt2(&[(0, &layer)]));
    let block = crate::psd::build_txt2(&[(0, &layer)], None);
    // The reference refuses the file without a paragraph sheet, or with the text objects first.
    let parsed = crate::psd::parse_txt2(&block).unwrap();
    assert!(parsed.path(&["0", "6", "0"]).and_then(E::as_array).is_some_and(|sheets| !sheets.is_empty()));
    let Some(E::Dict(document)) = parsed.get("1") else { panic!("document") };
    assert_eq!(document.iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>(), ["0", "1"]);
    let first = &txt2_paragraphs(&block)[0].1;
    let number = |k: &str| first.get(k).and_then(E::as_f64);
    assert_eq!(["10", "11", "12", "13", "14"].map(number), [9.0, 3.0, 4.0, 5.0, 12.5].map(Some));
    assert_eq!(["9", "15"].map(|k| first.get(k).and_then(E::as_bool)), [Some(true), Some(false)]);
    let mut opened = without_txt2;
    crate::psd::apply_txt2(&mut opened, &tysh, &crate::psd::parse_txt2(&block).unwrap());
    assert_eq!(styles(&opened), styles(&layer));

    // An edit rewrites the block a file came with: the other settings of a paragraph stay.
    let mut file = crate::psd::parse_txt2(&block).unwrap();
    let Some(E::Array(objects)) = file.get_mut("1").and_then(|o| o.get_mut("1")) else { panic!("text objects") };
    let Some(E::Array(runs)) = objects[0].get_mut("0").and_then(|m| m.get_mut("5")).and_then(|p| p.get_mut("0")) else { panic!("paragraph runs") };
    runs[0].get_mut("0").and_then(|r| r.get_mut("0")).and_then(|s| s.get_mut("5")).unwrap().set("8", E::Real(1.75));
    let E::Dict(items) = &file else { panic!("a dictionary") };
    let file = crate::engine_data::write_bare(items);
    layer.paragraphs[0].style.hyphenate_limit = 1;
    let edited = txt2_paragraphs(&crate::psd::build_txt2(&[(0, &layer)], Some(&file)));
    assert_eq!(edited[0].1.get("13").and_then(E::as_i64), Some(1));
    assert_eq!(edited[0].1.get("8").and_then(E::as_f64), Some(1.75));
}

/// A save that cannot rewrite the file's shared text block keeps it, with the hyphenation settings
/// the layers have now: the layers' own type data is new, and the block's old settings would be
/// read over it.
#[test]
fn a_kept_text_block_follows_the_hyphenation_edit() {
    let off = ParagraphStyle { hyphenate_capitalized: false, ..Default::default() };
    let mut layer = boxed("One\nTwo", 20.0, 100.0, off.clone());
    layer.paragraphs = vec![ParagraphRun { len: 4, style: off.clone() }, ParagraphRun { len: 3, style: off.clone() }];
    let block = crate::psd::build_txt2(&[(0, &layer)], None);
    let keys = |block: &[u8]| txt2_paragraphs(block).iter().map(|p| (p.1.get("9").and_then(E::as_bool), p.1.get("13").and_then(E::as_i64))).collect::<Vec<_>>();
    assert_eq!(keys(&block), [(Some(false), Some(0)), (Some(false), Some(0))]);

    layer.paragraphs[1].style.hyphenate = true;
    layer.paragraphs[1].style.hyphenate_limit = 3;
    let kept = crate::psd::keep_txt2(&[(0, &layer)], Some(&block));
    assert_eq!(keys(&kept), [(Some(false), Some(0)), (Some(true), Some(3))]);
    assert_eq!(crate::psd::keep_txt2(&[(0, &layer)], None), Vec::<u8>::new());

    // Text the block no longer has is left as it is (the import ignores that object).
    layer.text = "One\nTwo three".into();
    assert_eq!(crate::psd::keep_txt2(&[(0, &layer)], Some(&block)), block);
}
