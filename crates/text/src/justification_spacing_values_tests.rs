//! #29156: a paragraph's desired word spacing, letter spacing and glyph scaling, in the layout and in layered files.

use photocraft_doc::TextLayer;
use photocraft_doc::text::{Orientation, ParagraphRun, ParagraphStyle, SpacingRange, TextAlign, TextShape};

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

fn desired(v: f32) -> Option<SpacingRange> {
    Some(SpacingRange::new(v, v, v))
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

fn dict(items: Vec<(&str, E)>) -> E {
    E::Dict(items.into_iter().map(|(k, v)| (k.to_string(), v)).collect())
}

/// The layer's own data gives the values back, and the document's text block, which other readers take them from first,
/// has them for their paragraph only.
#[test]
fn layered_files_hold_the_values_of_each_paragraph() {
    let style = ParagraphStyle {
        word_spacing: Some(SpacingRange::new(0.5, 1.5, 3.0)),
        letter_spacing: Some(SpacingRange::new(-0.25, 0.25, 0.5)),
        glyph_scaling: Some(SpacingRange::new(0.5, 1.25, 2.0)),
        ..Default::default()
    };
    let layer = layer(style.clone(), TextShape::Point, Orientation::Horizontal);
    let back = crate::psd::text_layer_from_tysh(&crate::psd::build_tysh(&layer, 72.0, None).unwrap(), 72.0).unwrap();
    assert_eq!(back.paragraphs[0].style, style);
    assert_eq!(back.paragraphs[1].style, ParagraphStyle::default(), "a paragraph with the defaults states none");

    // A block with one paragraph run over both paragraphs.
    let numbers = |v: [f64; 3]| E::Array(v.map(E::Real).to_vec());
    let default = numbers([0.8, 1.0, 1.33]);
    let units = (layer.text.len() + 1) as i64;
    let run = |key: &str, props: E| dict(vec![("0", dict(vec![("0", dict(vec![("0", E::String(String::new())), (key, props)]))])), ("1", E::Int(units))]);
    let runs = |run: E| dict(vec![("0", E::Array(vec![run]))]);
    let model = dict(vec![
        ("0", E::String(format!("{}\r", layer.text.replace('\n', "\r")))),
        ("5", runs(run("5", dict(vec![("17", default.clone())])))),
        ("6", runs(run("6", dict(vec![("11", E::Int(1))])))),
    ]);
    let E::Dict(block) = dict(vec![("1", dict(vec![("1", E::Array(vec![dict(vec![("0", model)])]))]))]) else { unreachable!() };
    let previous = crate::engine_data::write_bare(&block);
    let plain = TextLayer { paragraphs: Vec::new(), ..layer.clone() };
    assert_eq!(crate::psd::build_txt2(&[(0, &plain)], Some(&previous)), previous, "unedited: the file's own block");

    let block = crate::psd::parse_txt2(&crate::psd::build_txt2(&[(0, &layer)], Some(&previous))).unwrap();
    let object = &block.path(&["1", "1"]).and_then(E::as_array).unwrap()[0];
    let written: Vec<(Option<i64>, Option<&E>)> =
        object.path(&["0", "5", "0"]).and_then(E::as_array).unwrap().iter().map(|r| (r.get("1").and_then(E::as_i64), r.path(&["0", "0", "5", "17"]))).collect();
    let first = LINE.len() as i64 + 1;
    assert_eq!(written, [(Some(first), Some(&numbers([0.5, 1.5, 3.0]))), (Some(units - first), Some(&default))]);
}
