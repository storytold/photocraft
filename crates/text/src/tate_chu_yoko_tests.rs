//! #32333: tate-chu-yoko sets characters side by side in one cell of a vertical column.

use photocraft_color::PixelFormat;
use photocraft_doc::TextLayer;
use photocraft_doc::text::{CharStyle, Orientation, ParagraphRun, ParagraphStyle, TextRun, TextShape};
use photocraft_geom::Affine;

use crate::TextEngine;

/// "AB00CD" at 40 px down a column, the first zero set in `one` and the second in `two`.
fn layer(one: CharStyle, two: CharStyle) -> TextLayer {
    let run = |len, style: CharStyle| TextRun { len, style: CharStyle { font_family: "Inter".into(), ..style } };
    let plain = || run(2, CharStyle { size_pt: 40.0, ..Default::default() });
    let runs = vec![plain(), run(1, one), run(1, two), plain()];
    TextLayer { text: "AB00CD".into(), runs, orientation: Orientation::Vertical, transform: Affine::translate(200.0, 40.0), ..Default::default() }
}

fn cross() -> CharStyle {
    CharStyle { size_pt: 40.0, tate_chu_yoko: true, ..Default::default() }
}

/// Measured on the reference application: characters next to each other share one cell, whatever
/// their styles. It is one em of the largest long, centred on the column without the last
/// character's tracking; tracking moves them apart across the column and baseline shift up.
/// Vertical scale lengthens the cell; a strikethrough runs down the column.
#[test]
fn neighbouring_characters_share_one_cell_of_the_column() {
    let mut e = TextEngine::new();
    let mut layout = |one, two| e.layout(&layer(one, two), 72.0);
    let near = |x: f32, y: f32| (x - y).abs() < 0.5;
    let l = layout(cross(), CharStyle { strikethrough: true, ..cross() });
    let [a, b, one, two, c, _] = l.glyphs[..] else { panic!("one glyph per character: {:?}", l.glyphs) };
    let step = b.y - a.y;
    assert!(near(one.y, two.y) && near(one.y - b.y, step) && near(c.y - one.y, step), "one cell: {:?}", l.glyphs);
    // Equal digits: the second starts where the first ends, on the column's centre line.
    assert!(one.x < -5.0 && near(two.x, 0.0), "centred: {one:?} {two:?}");
    assert!(l.clusters.windows(2).all(|w| w[1].x > w[0].x), "a caret for each character: {:?}", l.clusters);
    let [line] = l.decorations[..] else { panic!("one strikethrough: {:?}", l.decorations) };
    assert!(near(line.x0, -line.x1) && near(line.y1 - line.y0, step / 2.0), "down the column, its share of the cell: {line:?}");

    let tracked = CharStyle { tracking: 500.0, ..cross() };
    let t = layout(tracked.clone(), tracked);
    assert!(near(t.glyphs[2].x, one.x - 10.0) && near(t.glyphs[3].x, two.x + 10.0), "half an em between them: {:?}", t.glyphs);
    assert!(near(t.glyphs[4].y, c.y), "the column keeps its length");

    let g = layout(CharStyle { size_pt: 60.0, ..cross() }, cross());
    assert!(near(g.glyphs[4].y, c.y + 20.0) && near(g.glyphs[2].y, g.glyphs[3].y), "an em of the largest, one baseline: {:?}", g.glyphs);

    let tall = CharStyle { vertical_scale: 2.0, ..cross() };
    let v = layout(tall.clone(), tall);
    assert!(near(v.glyphs[4].y, c.y + step), "two em at 200 % vertical scale: {:?}", v.glyphs);

    let only = |text: &str, style| TextLayer { text: text.into(), runs: vec![TextRun { len: text.len(), style }], ..layer(cross(), cross()) };
    let spaced = e.layout(&only("00 ", cross()), 72.0);
    assert!(spaced.glyphs[0].x < one.x - 3.0, "a space at the end counts when they are centred: {:?}", spaced.glyphs);

    let large = TextLayer { text: "AB0 CD".into(), ..layer(cross(), CharStyle { size_pt: 80.0, ..cross() }) };
    let end = |l: &crate::TextLayout| l.glyphs.last().map_or(f32::NAN, |g| g.y);
    assert!(near(end(&e.layout(&large, 72.0)), end(&l)), "a large space at the end doesn't lengthen the cell");

    let mut ink = |shift| e.render(&only("00", CharStyle { baseline_shift_pt: shift, ..cross() }), 72.0, PixelFormat::RGBA8).1.rect;
    let (flat, raised) = (ink(0.0), ink(10.0));
    assert_eq!((raised.x0, raised.y0), (flat.x0, flat.y0 - 10), "baseline shift moves them up");
}

/// A column never breaks inside a cell, and one em is all the room a cell needs at its end.
#[test]
fn a_column_does_not_break_inside_a_cell() {
    let mut e = TextEngine::new();
    for (height, first) in [(125.0, "AB00"), (115.0, "AB")] {
        let t = TextLayer { shape: TextShape::Box { x: 0.0, y: 0.0, width: 200.0, height }, ..layer(cross(), cross()) };
        let l = e.layout(&t, 72.0);
        assert_eq!(&t.text[l.lines[0].range.clone()], first, "in a column of {height} px: {:?}", l.lines);
    }
}

/// A cell after hyphenated words keeps its characters, and a word set in tate-chu-yoko doesn't hyphenate.
#[test]
fn hyphenated_words_leave_a_cell_whole() {
    const TEXT: &str = "Extraordinary international 12 representatives";
    // Built without craft-i18n's hyphenation data (CRAFT_I18N_DIR) there are no points to test.
    if craft::proof::hyphen::hyphen_points_in("international", &Default::default(), craft::proof::ProofLang::En).is_empty() {
        eprintln!("skipped: built without craft-i18n's hyphenation data (set CRAFT_I18N_DIR)");
        return;
    }
    let mut e = TextEngine::new();
    for word in ["12", "international"] {
        let at = TEXT.find(word).unwrap();
        let run = |len, tate_chu_yoko| TextRun { len, style: CharStyle { font_family: "Inter".into(), size_pt: 16.0, tate_chu_yoko, ..Default::default() } };
        let t = TextLayer {
            text: TEXT.into(),
            runs: vec![run(at, false), run(word.len(), true), run(TEXT.len() - at - word.len(), false)],
            paragraphs: vec![ParagraphRun { len: TEXT.len(), style: ParagraphStyle { hyphenate: true, ..Default::default() } }],
            shape: TextShape::Box { x: 0.0, y: 0.0, width: 300.0, height: 100.0 },
            orientation: Orientation::Vertical,
            ..Default::default()
        };
        let l = e.layout(&t, 72.0);
        // A hyphen is a second glyph of the letter it follows.
        let hyphenated: Vec<_> = l.glyph_ranges.windows(2).filter(|w| w[0] == w[1]).map(|w| w[0].start).collect();
        assert!(hyphenated.iter().any(|&h| h < at), "a word before {word:?} hyphenates: {:?}", l.lines);
        assert!(hyphenated.iter().all(|h| !(at..at + word.len()).contains(h)), "{word:?} hyphenates: {:?}", l.lines);
        let cell: Vec<_> = l.glyphs.iter().zip(&l.glyph_ranges).filter(|(_, r)| (at..at + word.len()).contains(&r.start)).map(|(g, _)| g).collect();
        assert_eq!(cell.len(), word.len());
        assert!(cell.windows(2).all(|w| (w[0].y - w[1].y).abs() < 0.5 && w[0].x < w[1].x), "{word:?} side by side: {cell:?}");
    }
}
