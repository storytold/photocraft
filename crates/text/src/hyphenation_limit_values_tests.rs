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

/// The Hyphenate switch comes from the layer's own type data, which every release writes on an
/// edit; the block's copy of it (`/9`) may be what an earlier release found in the file. The
/// limits and capitalized words still come from the block.
#[test]
fn the_hyphenate_switch_is_read_from_the_layers_type_data_not_the_text_block() {
    let off = ParagraphStyle { hyphenate: false, hyphenate_limit: 3, hyphenate_capitalized: false, ..Default::default() };
    let layer = boxed("One", 20.0, 100.0, off.clone());
    let tysh = crate::psd::set_text_index(&crate::psd::build_tysh(&layer, 144.0, None).unwrap(), 0).unwrap();
    let mut block = crate::psd::parse_txt2(&crate::psd::build_txt2(&[(0, &layer)], None)).unwrap();
    let Some(E::Array(objects)) = block.get_mut("1").and_then(|o| o.get_mut("1")) else { panic!("text objects") };
    let Some(E::Array(runs)) = objects[0].get_mut("0").and_then(|m| m.get_mut("5")).and_then(|p| p.get_mut("0")) else { panic!("paragraph runs") };
    for run in runs.iter_mut() {
        let props = run.get_mut("0").and_then(|r| r.get_mut("0")).and_then(|s| s.get_mut("5")).unwrap();
        assert_eq!(props.get("9").and_then(E::as_bool), Some(false));
        props.set("9", E::Bool(true));
    }
    let mut opened = crate::psd::text_layer_from_tysh(&tysh, 144.0).unwrap();
    crate::psd::apply_txt2(&mut opened, &tysh, &block);
    let styles: Vec<_> = opened.paragraph_runs().iter().map(|r| r.style.clone()).collect();
    assert!(!styles.is_empty());
    assert!(styles.iter().all(|s| !s.hyphenate && s.hyphenate_limit == 3 && !s.hyphenate_capitalized), "{styles:?}");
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

/// A layer whose paragraph run is too large to split cannot take its settings, which leaves every
/// other layer's edit in the kept block, and its own old settings out of it (they would be read over
/// the layer's new ones). The count tells the export to say so.
#[test]
fn a_layer_the_kept_block_cannot_take_does_not_stop_the_others() {
    let text = "a\n".repeat(599) + "a";
    let mut big = boxed(&text, 20.0, 100.0, ParagraphStyle::default());
    let mut small = boxed("One", 20.0, 100.0, ParagraphStyle::default());
    let block = crate::psd::build_txt2(&[(0, &big), (1, &small)], None);
    // One run over all of the first layer's paragraphs, its properties too large to copy for each.
    let mut file = crate::psd::parse_txt2(&block).unwrap();
    let Some(E::Array(objects)) = file.get_mut("1").and_then(|o| o.get_mut("1")) else { panic!("text objects") };
    let Some(E::Array(runs)) = objects[0].get_mut("0").and_then(|m| m.get_mut("5")).and_then(|p| p.get_mut("0")) else { panic!("paragraph runs") };
    let mut run = runs[0].clone();
    run.set("1", E::Int(runs.iter().filter_map(|r| r.get("1").and_then(E::as_i64)).sum()));
    let Some(props) = run.get_mut("0").and_then(|r| r.get_mut("0")).and_then(|s| s.get_mut("5")) else { panic!("properties") };
    for i in 0..130 {
        props.set(&format!("{}", 100 + i), E::String("x".repeat(1000)));
    }
    *runs = vec![run];
    let E::Dict(items) = &file else { panic!("a dictionary") };
    let file = crate::engine_data::write_bare(items);

    big.paragraphs = (0..600)
        .map(|i| ParagraphRun { len: 2.min(text.len() - i * 2), style: ParagraphStyle { hyphenate_limit: 1 + (i as u32 % 2), ..Default::default() } })
        .collect();
    small.paragraphs[0].style.hyphenate_limit = 4;
    let (kept, refused) = crate::psd::keep_txt2_counting(&[(0, &big), (1, &small)], Some(&file));
    assert_eq!(refused, 1);
    let paragraphs = |block: &[u8], slot: usize| {
        let txt2 = crate::psd::parse_txt2(block).unwrap();
        let object = &txt2.path(&["1", "1"]).and_then(E::as_array).unwrap()[slot];
        object
            .path(&["0", "5", "0"])
            .and_then(E::as_array)
            .unwrap()
            .iter()
            .map(|r| r.path(&["0", "0", "5"]).cloned().unwrap_or_else(E::dict))
            .collect::<Vec<_>>()
    };
    assert_eq!(paragraphs(&kept, 1)[0].get("13").and_then(E::as_i64), Some(4), "the other layer's edit is in the block");
    let first = &paragraphs(&kept, 0)[0];
    assert!(["9", "10", "11", "12", "13", "14", "15"].iter().all(|k| first.get(k).is_none()), "the refused layer's old settings are gone");
    assert!(first.get("100").is_some(), "and nothing else of its run");
    assert_eq!(crate::psd::keep_txt2(&[(0, &big), (1, &small)], Some(&file)), kept);
}

/// A save with no block to keep cannot take capitalized words off into one: the count names the
/// layers that lose it, and not the ones that have nothing to lose. Same for a layer the kept block
/// has no object for, or an object of other text.
#[test]
fn layers_the_kept_block_has_no_object_for_are_counted() {
    let off = ParagraphStyle { hyphenate_capitalized: false, ..Default::default() };
    let capitalized_off = boxed("One", 20.0, 100.0, off.clone());
    let plain = boxed("Two", 20.0, 100.0, ParagraphStyle::default());
    assert_eq!(crate::psd::keep_txt2_counting(&[(0, &capitalized_off), (1, &plain)], None), (Vec::new(), 1));

    let block = crate::psd::build_txt2(&[(0, &capitalized_off)], None);
    // No object at slot 1 of the block.
    assert_eq!(crate::psd::keep_txt2_counting(&[(0, &capitalized_off), (1, &capitalized_off)], Some(&block)).1, 1);
    assert_eq!(crate::psd::keep_txt2_counting(&[(0, &capitalized_off), (1, &plain)], Some(&block)).1, 0);
    // An object whose text is no longer the layer's.
    let mut edited = capitalized_off.clone();
    edited.text = "Other".into();
    edited.paragraphs[0].len = 5;
    assert_eq!(crate::psd::keep_txt2_counting(&[(0, &edited)], Some(&block)).1, 1);
    // A block that is not one.
    assert_eq!(crate::psd::keep_txt2_counting(&[(0, &capitalized_off)], Some(b"junk")).1, 1);
}

/// An object whose paragraph run list is empty is given runs when capitalized words are off, in a
/// rebuilt block and in a kept one: the setting would be lost on reopen otherwise.
#[test]
fn an_empty_paragraph_run_list_is_given_runs_for_capitalized_words() {
    let off = ParagraphStyle { hyphenate_capitalized: false, ..Default::default() };
    let layer = boxed("One\nTwo", 20.0, 100.0, off.clone());
    let block = crate::psd::build_txt2(&[(0, &layer)], None);
    let mut file = crate::psd::parse_txt2(&block).unwrap();
    let Some(E::Array(objects)) = file.get_mut("1").and_then(|o| o.get_mut("1")) else { panic!("text objects") };
    objects[0].get_mut("0").and_then(|m| m.get_mut("5")).unwrap().set("0", E::Array(vec![]));
    let E::Dict(items) = &file else { panic!("a dictionary") };
    let file = crate::engine_data::write_bare(items);
    let capitalized = |block: &[u8]| txt2_paragraphs(block).iter().map(|p| p.1.get("15").and_then(E::as_bool)).collect::<Vec<_>>();

    let all_off = |block: &[u8]| {
        let runs = capitalized(block);
        !runs.is_empty() && runs.iter().all(|c| *c == Some(false))
    };
    assert!(all_off(&crate::psd::build_txt2(&[(0, &layer)], Some(&file))));
    let (kept, refused) = crate::psd::keep_txt2_counting(&[(0, &layer)], Some(&file));
    assert!(all_off(&kept));
    assert_eq!(refused, 0);
}

/// The import reads a limited number of paragraph runs, and capitalized words are only in them: a
/// layer with more paragraphs than that gets fewer runs, and settings that differ between more
/// pieces than the import reads are refused rather than lost past its limit.
#[test]
fn the_paragraph_runs_written_stay_within_what_the_import_reads() {
    let off = ParagraphStyle { hyphenate_capitalized: false, ..Default::default() };
    let text = "a\n".repeat(70_000);
    let layer = boxed(&text, 20.0, 100.0, off.clone());
    let runs = txt2_paragraphs(&crate::psd::build_txt2(&[(0, &layer)], None));
    assert!(runs.len() <= 65_536, "the most the import reads");
    assert!(runs.iter().all(|r| r.1.get("15").and_then(E::as_bool) == Some(false)), "every paragraph keeps the setting");

    let mut mixed = layer.clone();
    mixed.paragraphs = (0..70_000).map(|i| ParagraphRun { len: 2, style: ParagraphStyle { hyphenate_limit: 1 + i % 2, ..off.clone() } }).collect();
    // The refusal is that layer's: the other layer's object, with the Optical kerning only the
    // block holds, is written all the same, and the layer refused is counted.
    let mut optical = boxed("Two", 20.0, 100.0, ParagraphStyle::default());
    optical.runs[0].style.kerning = photocraft_doc::text::Kerning::Optical;
    let (block, refused) = crate::psd::build_txt2_counting(&[(0, &mixed), (1, &optical)], None, 72.0).unwrap();
    assert_eq!(refused, 1);
    let parsed = crate::psd::parse_txt2(&block).unwrap();
    let objects = parsed.path(&["1", "1"]).and_then(E::as_array).unwrap();
    assert_eq!(objects[1].path(&["0", "6", "0"]).and_then(E::as_array).unwrap()[0].path(&["0", "0", "6", "11"]).and_then(E::as_i64), Some(2));
    assert_eq!(crate::psd::build_txt2_at(&[(0, &mixed), (1, &optical)], None, 72.0).unwrap(), block);
    // The refused layer's paragraph runs say nothing about hyphenation, so its own type data does.
    let refused_runs = objects[0].path(&["0", "5", "0"]).and_then(E::as_array).unwrap();
    assert!(refused_runs.iter().all(|r| ["9", "10", "11", "12", "13", "14", "15"].iter().all(|k| r.path(&["0", "0", "5", k]).is_none())));
}
