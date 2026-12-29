//! #29156: a paragraph's desired word spacing, letter spacing and glyph scaling, in the layout and in layered files.

use photocraft_doc::TextLayer;
use photocraft_doc::text::{DynamicLayout, DynamicText, Orientation, ParagraphRun, ParagraphStyle, SpacingRange, TextAlign, TextShape};

use crate::engine_data::Value as E;
use crate::{TextEngine, TextLayout};

const LINE: &str = "Third one.";
/// Where "one." starts in `LINE`.
const SECOND_WORD: usize = 6;

/// Two paragraphs of `LINE` in one character run; only the first has `style`.
fn layer(style: ParagraphStyle, shape: TextShape, orientation: Orientation) -> TextLayer {
    let len = LINE.len() + 1;
    let rest = ParagraphStyle { align: style.align, ..Default::default() };
    TextLayer {
        text: format!("{LINE}\n{LINE}"),
        font_family: "Inter".into(),
        size_pt: 18.0,
        shape,
        orientation,
        paragraphs: vec![ParagraphRun { len, style }, ParagraphRun { len: LINE.len(), style: rest }],
        ..Default::default()
    }
}

/// Where each character of line `line` starts.
fn starts(l: &TextLayout, line: usize) -> Vec<f32> {
    l.clusters.iter().filter(|c| c.line == line).map(|c| c.x).collect()
}

fn desired(v: f32) -> SpacingRange {
    SpacingRange::new(v, v, v)
}

#[test]
fn desired_values_are_shares_of_the_space_and_change_only_their_paragraph() {
    let boxed = TextShape::Box { x: 0.0, y: 0.0, width: 400.0, height: 400.0 };
    let mut engine = TextEngine::new();
    for (name, shape, orientation, align) in [
        ("justified, last line left", boxed.clone(), Orientation::Horizontal, TextAlign::JustifyLeft),
        ("point", TextShape::Point, Orientation::Horizontal, TextAlign::Left),
        ("vertical", boxed, Orientation::Vertical, TextAlign::Left),
    ] {
        let mut lay = |style: ParagraphStyle| engine.layout(&layer(ParagraphStyle { align, ..style }, shape.clone(), orientation), 72.0);
        let plain = lay(ParagraphStyle::default());
        let base = starts(&plain, 0);
        let space = base[SECOND_WORD] - base[SECOND_WORD - 1];
        assert!(space > 1.0, "{name}: {space}");
        let origin = base[0];
        // Where the character at `i`, `x` along the default line, goes.
        type Place = fn(usize, f32, f32) -> f32;
        let cases: [(&str, ParagraphStyle, Place); 5] = [
            ("word 200 %", ParagraphStyle { word_spacing: desired(2.0), ..Default::default() }, |i, x, space| x + if i >= SECOND_WORD { space } else { 0.0 }),
            ("word 0 %", ParagraphStyle { word_spacing: desired(0.0), ..Default::default() }, |i, x, space| x - if i >= SECOND_WORD { space } else { 0.0 }),
            ("letter 20 %", ParagraphStyle { letter_spacing: desired(0.2), ..Default::default() }, |i, x, space| x + 0.2 * space * i as f32),
            ("letter -10 %", ParagraphStyle { letter_spacing: desired(-0.1), ..Default::default() }, |i, x, space| x - 0.1 * space * i as f32),
            ("glyph 150 %", ParagraphStyle { glyph_scaling: desired(1.5), ..Default::default() }, |_, x, _| x * 1.5),
        ];
        for (case, style, place) in cases {
            let l = lay(style);
            for (i, (&x, &from)) in starts(&l, 0).iter().zip(&base).enumerate() {
                let want = place(i, from - origin, space);
                assert!((x - origin - want).abs() < 0.1, "{name}, {case}, character {i}: {} instead of {want}", x - origin);
            }
            assert_eq!(starts(&l, 1), starts(&plain, 1), "{name}, {case}: the next paragraph stays as it was");
            let baselines = |l: &TextLayout| l.lines.iter().map(|line| line.baseline).collect::<Vec<_>>();
            assert_eq!(baselines(&l), baselines(&plain), "{name}, {case}");
            let scale = l.styles[l.glyphs[0].style as usize].horizontal_scale;
            assert_eq!(scale > 1.0, case.starts_with("glyph"), "{name}, {case}: the glyphs are drawn at {scale}");
        }
    }
}

/// A justified line that wraps starts from the desired values and still ends at the box edge. The rows of Dynamic Text
/// are shaped with the values before they are fitted.
#[test]
fn full_lines_and_fitted_rows_use_the_desired_values() {
    let mut engine = TextEngine::new();
    let text = "Some words that go on over more than one line of the box they are in";
    let mut lay = |letter_spacing: SpacingRange, dynamic: Option<DynamicText>| {
        let style = ParagraphStyle { align: TextAlign::JustifyLeft, letter_spacing, ..Default::default() };
        let shape = TextShape::Box { x: 0.0, y: 0.0, width: 200.0, height: 400.0 };
        let paragraphs = vec![ParagraphRun { len: text.len(), style }];
        let layer = TextLayer { text: text.into(), font_family: "Inter".into(), size_pt: 18.0, shape, paragraphs, dynamic, ..Default::default() };
        engine.layout(&layer, 72.0)
    };
    let (plain, spaced) = (lay(SpacingRange::LETTER, None), lay(desired(0.5), None));
    assert!(spaced.lines.len() > plain.lines.len(), "wider letters need more lines");
    for line in 0..spaced.lines.len() - 1 {
        let right = spaced.clusters.iter().filter(|c| c.line == line && !text[c.range.clone()].trim().is_empty()).map(|c| c.x + c.advance).fold(0.0, f32::max);
        assert!((right - 200.0).abs() < 4.0, "line {line} ends at {right}");
    }
    let dynamic = Some(DynamicText::new(DynamicLayout::Block));
    let (plain, spaced) = (lay(SpacingRange::LETTER, dynamic), lay(desired(0.5), dynamic));
    let size = |l: &TextLayout| l.styles[l.glyphs[0].style as usize].size_pt;
    assert!(starts(&plain, 0) != starts(&spaced, 0) || size(&plain) != size(&spaced), "the first row changes with the spacing");
}

fn dict(items: Vec<(&str, E)>) -> E {
    E::Dict(items.into_iter().map(|(k, v)| (k.to_string(), v)).collect())
}

/// A document's text block that holds `value` under `key`.
fn text_block(key: &str, value: E) -> Vec<u8> {
    crate::engine_data::write_bare(&[(key.to_string(), value)])
}

/// The layer's own data gives the values back, and the document's text block, which other readers take them from first,
/// has them for their paragraph only.
#[test]
fn layered_files_hold_the_values_of_each_paragraph() {
    let style = ParagraphStyle {
        word_spacing: SpacingRange::new(0.5, 1.5, 3.0),
        letter_spacing: SpacingRange::new(-0.25, 0.25, 0.5),
        glyph_scaling: SpacingRange::new(0.5, 1.25, 2.0),
        ..Default::default()
    };
    let layer = layer(style.clone(), TextShape::Point, Orientation::Horizontal);
    let back = crate::psd::text_layer_from_tysh(&crate::psd::build_tysh(&layer, 72.0, None).unwrap(), 72.0).unwrap();
    assert_eq!(back.paragraphs[0].style, style);
    assert_eq!(back.paragraphs[1].style, ParagraphStyle::default());

    // A block with one paragraph run over both paragraphs.
    let numbers = |v: [f64; 3]| E::Array(v.map(E::Real).to_vec());
    let default = numbers([0.8, 1.0, 1.33]);
    let units = (layer.text.len() + 1) as i64;
    let run = |key: &str, props: E| dict(vec![("0", dict(vec![("0", dict(vec![("0", E::String(String::new())), (key, props)]))])), ("1", E::Int(units))]);
    let runs = |run: E| dict(vec![("0", E::Array(vec![run]))]);
    let file = |paragraphs: E| {
        let text = E::String(format!("{}\r", layer.text.replace('\n', "\r")));
        let model = dict(vec![("0", text), ("5", paragraphs), ("6", runs(run("6", dict(vec![("11", E::Int(1))]))))]);
        text_block("1", dict(vec![("1", E::Array(vec![dict(vec![("0", model)])]))]))
    };
    let previous = file(runs(run("5", dict(vec![("17", default.clone())]))));
    let plain = TextLayer { paragraphs: Vec::new(), ..layer.clone() };
    assert_eq!(crate::psd::build_txt2(&[(0, &plain)], Some(&previous)), previous, "unedited: the file's own block");

    let block = crate::psd::build_txt2(&[(0, &layer)], Some(&previous));
    let first = LINE.len() as i64 + 1;
    let set = [numbers([0.5, 1.5, 3.0]), numbers([-0.25, 0.25, 0.5]), numbers([0.5, 1.25, 2.0])];
    let runs_of = |block: &[u8]| -> Vec<(Option<i64>, [Option<E>; 3])> {
        let block = crate::psd::parse_txt2(block).unwrap();
        let runs = block.path(&["1", "1"]).and_then(E::as_array).unwrap()[0].path(&["0", "5", "0"]).and_then(E::as_array).unwrap();
        runs.iter().map(|r| (r.get("1").and_then(E::as_i64), ["17", "18", "19"].map(|key| r.path(&["0", "0", "5", key]).cloned()))).collect()
    };
    assert_eq!(runs_of(&block), [(Some(first), set.clone().map(Some)), (Some(units - first), [Some(default.clone()), None, None])]);
    // A block that could not be rewritten is kept, but not with the values from before the edit.
    assert_eq!(runs_of(&crate::psd::keep_txt2(&[(0, &layer)], Some(&previous))), runs_of(&block));
    assert_eq!(runs_of(&crate::psd::build_txt2(&[(0, &layer)], None))[0], (Some(first), set.clone().map(Some)), "a new block");
    // An object without paragraph runs is given them for capitalized words kept whole: they hold the spacing too.
    let mut whole = layer.clone();
    whole.paragraphs[0].style.hyphenate_capitalized = false;
    let empty = file(dict(vec![("0", E::Array(Vec::new()))]));
    assert_eq!(runs_of(&crate::psd::build_txt2(&[(0, &whole)], Some(&empty)))[0], (Some(first), set.clone().map(Some)));
    // Back to the defaults: the file must not keep the old values.
    let reset = crate::psd::build_txt2(&[(0, &plain)], Some(&block));
    let defaults = [default.clone(), numbers([0.0; 3]), numbers([1.0; 3])];
    assert_eq!(runs_of(&reset)[0], (Some(first), defaults.clone().map(Some)));

    // Older files hold the text objects in another list, with named keys.
    let names = ["WordSpacing", "LetterSpacing", "GlyphSpacing"];
    let features = dict(names.into_iter().zip(defaults.clone()).collect());
    let run = dict(vec![("RunData", dict(vec![("ParagraphSheet", dict(vec![("Features", features)]))])), ("Length", E::Int(units))]);
    let model =
        dict(vec![("Text", E::String(format!("{}\r", layer.text.replace('\n', "\r")))), ("ParagraphRun", dict(vec![("RunArray", E::Array(vec![run]))]))]);
    let older = text_block("DocumentObjects", dict(vec![("TextObjects", E::Array(vec![dict(vec![("Model", model)])]))]));
    let older = crate::psd::parse_txt2(&crate::psd::build_txt2(&[(0, &layer)], Some(&older))).unwrap();
    let runs = older.path(&["DocumentObjects", "TextObjects"]).and_then(E::as_array).unwrap()[0].path(&["Model", "ParagraphRun", "RunArray"]);
    let written: Vec<[Option<E>; 3]> =
        runs.and_then(E::as_array).unwrap().iter().map(|r| names.map(|name| r.path(&["RunData", "ParagraphSheet", "Features", name]).cloned())).collect();
    assert_eq!(written, [set.map(Some), defaults.map(Some)]);
}
