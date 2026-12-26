//! #32334: a character direction forces the order letters are drawn in; the text stays as typed.

use photocraft_doc::TextLayer;
use photocraft_doc::text::{CharStyle, CharacterDirection, ParagraphRun, ParagraphStyle, TextAlign, TextRun, TextShape};

use crate::TextEngine;

/// `text` in runs of (byte length, character direction), letter-spaced.
fn layer(text: &str, runs: &[(usize, CharacterDirection)]) -> TextLayer {
    let style = |character_direction| CharStyle { size_pt: 20.0, tracking: 200.0, character_direction, ..Default::default() };
    TextLayer { text: text.into(), runs: runs.iter().map(|&(len, d)| TextRun { len, style: style(d) }).collect(), ..Default::default() }
}

#[test]
fn right_to_left_reverses_the_letters_and_the_caret_follows() {
    use CharacterDirection::{Default as Own, Ltr, Rtl};
    let mut e = TextEngine::new();
    // Two lines of one paragraph (a forced line break): the second line is reversed too.
    let text = "abc\u{3}de ";
    let plain = e.layout(&layer(text, &[(7, Own)]), 72.0);
    let rtl = e.layout(&layer(text, &[(7, Rtl)]), 72.0);
    let ids = |l: &crate::TextLayout, r: std::ops::Range<usize>| -> Vec<u32> {
        let mut g: Vec<_> = l.glyphs.iter().zip(&l.glyph_ranges).filter(|(_, at)| r.contains(&at.start)).map(|(g, _)| (g.x, g.id)).collect();
        g.sort_by(|a, b| a.0.total_cmp(&b.0));
        g.into_iter().map(|g| g.1).collect()
    };
    for line in [0..3, 4..6] {
        let mut reversed = ids(&plain, line.clone());
        reversed.reverse();
        assert_eq!(ids(&rtl, line.clone()), reversed, "the letters of {line:?}");
        let x = |at| rtl.caret(at).0;
        assert!(line.clone().all(|at| x(at) > x(at + 1)), "the caret moves left through {line:?}");
    }
    assert!((rtl.lines[0].x1 - plain.lines[0].x1).abs() < 0.01 && rtl.lines[0].x0 == plain.lines[0].x0, "the line keeps its place and width");
    let line = &rtl.lines[0];
    assert_eq!(rtl.hit_test(line.x0, line.baseline), 3, "a click left of the line lands after its last letter");

    // Part of a line: only its letters turn round.
    let part = e.layout(&layer("abcd", &[(1, Own), (2, Rtl), (1, Own)]), 72.0);
    let plain = e.layout(&layer("abcd", &[(4, Own)]), 72.0);
    let own = ids(&plain, 0..4);
    assert_eq!(ids(&part, 0..4), [own[0], own[2], own[1], own[3]]);
    // The second line has the height of its own letters, not of the large run before it.
    let mut sized = layer("A\u{3}bc", &[(2, Own), (2, Rtl)]);
    sized.runs[0].style.size_pt = 80.0;
    let height = |e: &mut TextEngine, t: &TextLayer| e.layout(t, 72.0).lines[1].baseline;
    let directed = height(&mut e, &sized);
    sized.runs[1].style.character_direction = Own;
    assert_eq!(directed, height(&mut e, &sized));
    // Manual kerning stays between a letter and the next one of the text, in that letter's size.
    let gap = |e: &mut TextEngine, kerned: usize, a: usize, b: usize| {
        let mut width = |kern: f32| {
            let mut t = layer("abcd", &[(1, Own), (1, Rtl), (1, Rtl), (1, Own)]);
            t.runs[1].style.size_pt = 40.0;
            t.runs[kerned].style.kern = kern;
            let l = e.layout(&t, 72.0);
            let x = |at| l.clusters.iter().find(|c| c.range.start == at).unwrap().x;
            (x(a) - x(b)).abs()
        };
        width(200.0) - width(0.0)
    };
    assert!((gap(&mut e, 1, 1, 2) - 8.0).abs() < 0.01, "b's kerning lies between b and c");
    assert!(gap(&mut e, 1, 1, 3).abs() < 0.01, "and not between b and d");
    assert!((gap(&mut e, 2, 1, 3) - 4.0).abs() < 0.01, "c's kerning lies before d");
    // An accent stays on its letter when the direction starts between them.
    let accent = "xe\u{301}y";
    let whole = e.layout(&layer(accent, &[(1, Own), (3, Rtl), (1, Own)]), 72.0).glyphs.len();
    assert_eq!(e.layout(&layer(accent, &[(1, Own), (1, Rtl), (2, Own), (1, Own)]), 72.0).glyphs.len(), whole);
    // Left to right turns Hebrew letters into typed order.
    let hebrew = "אבג";
    let own = ids(&e.layout(&layer(hebrew, &[(6, Own)]), 72.0), 0..6);
    let ltr = ids(&e.layout(&layer(hebrew, &[(6, Ltr)]), 72.0), 0..6);
    assert_eq!(ltr, own.into_iter().rev().collect::<Vec<_>>());
}

/// The values were measured in a file of the reference application: 1 left to right, 2 right to left.
#[test]
fn a_psd_keeps_each_runs_direction() {
    use CharacterDirection::{Default as Own, Ltr, Rtl};
    let directions = |t: &TextLayer| -> Vec<_> { t.char_runs().iter().map(|r| (r.len, r.style.character_direction)).collect() };
    let runs = [(1, Own), (2, Ltr), (1, Rtl)];
    let tysh = crate::psd::build_tysh(&layer("abcd", &runs), 72.0, None).unwrap();
    let back = crate::psd::text_layer_from_tysh(&tysh, 72.0).unwrap();
    assert_eq!(directions(&back), runs);
    // Set back to the default, the saved file no longer holds the direction it had.
    let reset = TextLayer { runs: layer("abcd", &[(4, Own)]).runs, psd_raw: Some(std::sync::Arc::new(tysh)), ..back };
    let tysh = crate::psd::build_tysh(&reset, 72.0, None).unwrap();
    assert_eq!(directions(&crate::psd::text_layer_from_tysh(&tysh, 72.0).unwrap()), [(4, Own)]);
    // The document's text block wins over the layer's own data.
    let indexed = crate::psd::set_text_index(&crate::psd::build_tysh(&layer("abcd", &[(4, Own)]), 72.0, None).unwrap(), 0).unwrap();
    let mut read = crate::psd::text_layer_from_tysh(&indexed, 72.0).unwrap();
    crate::psd::apply_txt2(&mut read, &indexed, &crate::psd::parse_txt2(&crate::psd::build_txt2(&[(0, &layer("abcd", &runs))], None)).unwrap());
    assert_eq!(directions(&read), runs);
    // The document's own text block, which the reference application reads first, says the same.
    let e = crate::psd::parse_txt2(&crate::psd::build_txt2(&[(0, &layer("abcd", &runs))], None)).unwrap();
    let block = crate::psd::build_txt2(&[(0, &reset)], Some(&crate::psd::build_txt2(&[(0, &layer("abcd", &[(4, Rtl)]))], None)));
    let cleared = crate::psd::parse_txt2(&block).unwrap();
    let cleared = cleared.path(&["1", "1"]).unwrap().as_array().unwrap()[0].path(&["0", "6", "0"]).unwrap().as_array().unwrap();
    assert!(cleared.iter().all(|r| r.path(&["0", "0", "6", "69"]).and_then(crate::engine_data::Value::as_i64).unwrap_or(0) == 0), "a reset reaches it");
    let written = e.path(&["1", "1"]).unwrap().as_array().unwrap()[0].path(&["0", "6", "0"]).unwrap().as_array().unwrap();
    let written: Vec<_> = written.iter().map(|r| r.path(&["0", "0", "6", "69"]).and_then(crate::engine_data::Value::as_i64)).collect();
    assert_eq!(written, [None, Some(1), Some(2)]);
}

/// The invisible controls around directed text change neither where lines break nor their edges.
#[test]
fn wrapped_lines_break_and_justify_as_without_a_direction() {
    use CharacterDirection::{Default as Own, Ltr, Rtl};
    let mut e = TextEngine::new();
    let mut lines = |text: &str, runs: &[(usize, CharacterDirection)], width: f32, align: TextAlign, last_size: f32| {
        let mut t = layer(text, runs);
        t.runs.last_mut().unwrap().style.size_pt = last_size;
        t.shape = TextShape::Box { x: 0.0, y: 0.0, width, height: 900.0 };
        t.paragraphs = vec![ParagraphRun { len: text.len(), style: ParagraphStyle { align, ..Default::default() } }];
        let l = e.layout(&t, 72.0);
        let ink = |i| l.clusters.iter().filter(move |c| c.line == i && !text[c.range.clone()].trim().is_empty());
        let edges = |i| (ink(i).map(|c| c.x).fold(f32::MAX, f32::min), ink(i).map(|c| c.x + c.advance).fold(f32::MIN, f32::max));
        l.lines.iter().enumerate().map(|(i, line)| (line.range.clone(), edges(i), line.baseline)).collect::<Vec<_>>()
    };
    // The text, where the direction starts, the box width and the size of the directed text.
    for (text, start, width, size) in [
        ("aa bb cc dd ee", 3, 90.0, 20.0),
        ("aa !bb cc", 3, 45.0, 20.0),
        ("aa ( bb", 5, 65.0, 20.0),
        ("一二三四五六", 6, 60.0, 20.0),
        ("文字 】文", 7, 60.0, 20.0),
        ("一二三", 0, 5.0, 20.0),
        ("가나다라 마바", 6, 90.0, 20.0),
        ("aa (  bb", 5, 75.0, 20.0),
        ("x\u{3}aa bb cc", 5, 50.0, 20.0),
        ("aa bb", 3, 80.0, 40.0),
    ] {
        for align in [TextAlign::Left, TextAlign::JustifyLeft] {
            for first in [Own, Ltr] {
                let plain = lines(text, &[(start, Own), (text.len() - start, Own)], width, align, size);
                let directed = lines(text, &[(start, first), (text.len() - start, Rtl)], width, align, size);
                assert!(plain.len() > 1, "{text:?} wraps");
                assert_eq!(plain.iter().map(|l| &l.0).collect::<Vec<_>>(), directed.iter().map(|l| &l.0).collect::<Vec<_>>(), "{text:?} {align:?} {first:?}");
                for (a, b) in plain.iter().zip(&directed) {
                    assert!((a.1.0 - b.1.0).abs() < 0.1 && (a.1.1 - b.1.1).abs() < 0.1, "{text:?} {align:?} {first:?}: {plain:?} {directed:?}");
                    assert!((a.2 - b.2).abs() < 0.01, "{text:?} {first:?}: the lines keep their height");
                }
            }
        }
    }
}
