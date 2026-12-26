//! #32334: a character direction forces the order letters are drawn in; the text stays as typed.

use photocraft_doc::TextLayer;
use photocraft_doc::text::{CharStyle, CharacterDirection, TextRun};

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
    // The document's own text block, which the reference application reads first, says the same.
    let e = crate::psd::parse_txt2(&crate::psd::build_txt2(&[(0, &layer("abcd", &runs))], None)).unwrap();
    let written = e.path(&["1", "1"]).unwrap().as_array().unwrap()[0].path(&["0", "6", "0"]).unwrap().as_array().unwrap();
    let written: Vec<_> = written.iter().map(|r| r.path(&["0", "0", "6", "69"]).and_then(crate::engine_data::Value::as_i64)).collect();
    assert_eq!(written, [None, Some(1), Some(2)]);
}
