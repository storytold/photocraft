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
