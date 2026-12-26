//! #29162: justified lines are squeezed to the paragraph's minimum spacing to hold one more word, and stretched by
//! words, letters and glyphs up to its maximum.

use photocraft_doc::TextLayer;
use photocraft_doc::text::{ParagraphRun, ParagraphStyle, SpacingRange, TextAlign, TextShape};

use crate::{TextEngine, TextLayout};

const TEXT: &str = "First paragraph of text that wraps over several lines inside the box for testing.";
/// The first line at the desired spacing, and the word a squeeze adds to it.
const LINE: &str = "First paragraph of text that wraps over several";
const SQUEEZED: &str = "First paragraph of text that wraps over several lines";

fn style(word: [f32; 3], letter: [f32; 3], glyph: [f32; 3]) -> ParagraphStyle {
    let range = |[least, desired, most]: [f32; 3]| SpacingRange::new(least, desired, most);
    ParagraphStyle {
        align: TextAlign::JustifyLeft,
        word_spacing: range(word),
        letter_spacing: range(letter),
        glyph_scaling: range(glyph),
        ..Default::default()
    }
}

fn lay(text: &str, width: f32, style: ParagraphStyle) -> TextLayout {
    let shape = TextShape::Box { x: 0.0, y: 0.0, width, height: 400.0 };
    let paragraphs = vec![ParagraphRun { len: text.len(), style }];
    TextEngine::new()
        .layout(&TextLayer { text: text.into(), font_family: "Inter".into(), size_pt: 18.0, underline: true, shape, paragraphs, ..Default::default() }, 72.0)
}

/// How far line `line` reaches: the end of its last visible character.
fn end(l: &TextLayout, text: &str, line: usize) -> f32 {
    l.clusters.iter().filter(|c| c.line == line && text[c.range.clone()].trim() != "").map(|c| c.x + c.advance).fold(0.0, f32::max)
}

/// The least and most of a space the words of `line` are apart, the least and most added after the letters of its
/// words (px), and the width factor of its glyphs, against the unjustified `plain` line.
fn spacing(l: &TextLayout, plain: &TextLayout, text: &str) -> (f32, f32, f32) {
    let scale = l.glyphs[0].x_scale;
    let grown = |i: usize| l.clusters[i].advance - plain.clusters[i].advance * scale;
    let space = text.find(' ').unwrap();
    (grown(space) + plain.clusters[space].advance * (scale - 1.0), grown(0), scale)
}

#[test]
fn a_line_holds_the_words_that_fit_at_the_minimum_and_fills_the_box() {
    const WORD: [f32; 3] = [0.8, 1.0, 1.33];
    const LETTER: [f32; 3] = [0.0; 3];
    const GLYPH: [f32; 3] = [1.0; 3];
    let left = |text: &str| lay(text, 4000.0, ParagraphStyle::default());
    let (wide, plain) = (left(TEXT), left(SQUEEZED));
    let space = plain.clusters[5].advance;
    let needs = end(&plain, SQUEEZED, 0);
    let gaps = 8.0;
    // The squeeze needs all but a tenth of the word spaces' 20 %, or half as much again.
    let (little, more) = (needs - 0.18 * gaps * space, needs - 0.3 * gaps * space);
    let cases = [
        ("defaults, inside the minimum", little, style(WORD, LETTER, GLYPH), true),
        ("defaults, past the minimum", more, style(WORD, LETTER, GLYPH), false),
        ("no squeeze allowed", little, style([1.0; 3], LETTER, GLYPH), false),
        ("words to 0 %", more, style([0.0, 1.0, 1.33], LETTER, GLYPH), true),
        ("letters", more, style(WORD, [-0.1, 0.0, 0.0], GLYPH), true),
        ("glyphs", more, style(WORD, LETTER, [0.9, 1.0, 1.0]), true),
    ];
    for (name, width, style, squeezed) in cases {
        let l = lay(TEXT, width, style.clone());
        let first = if squeezed { SQUEEZED } else { LINE };
        assert_eq!(TEXT[l.lines[0].range.clone()].trim_end(), first, "{name}");
        assert!((end(&l, TEXT, 0) - width).abs() < 0.1, "{name}: the line ends at {} of {width}", end(&l, TEXT, 0));
        let (word, letter, glyph) = spacing(&l, &wide, TEXT);
        assert_eq!(word < -0.01, squeezed, "{name}: {word}");
        assert_eq!((letter < -0.001, glyph < 0.9999), (name == "letters", name == "glyphs"), "{name}: {letter} {glyph}");
        // The caret after a letter and the underline follow the squeezed line.
        let last = first.len();
        assert!((l.caret(last).0 - width).abs() < 0.1, "{name}: caret at {}", l.caret(last).0);
        let line = l.decorations.iter().filter(|d| d.y0 < l.lines[0].baseline + 9.0).map(|d| d.x1).fold(0.0, f32::max);
        assert!(line > width - 0.1 && line < width + 2.0 * space, "{name}: underline to {line}");
        // So does a paragraph's last line; one with room for its text keeps the desired spacing.
        if squeezed {
            let l = lay(SQUEEZED, width, style.clone());
            assert_eq!(l.lines.len(), 1, "{name}");
            assert!((end(&l, SQUEEZED, 0) - width).abs() < 0.1, "{name}: last line");
        }
        let l = lay(SQUEEZED, needs + 9.0, style);
        assert!((end(&l, SQUEEZED, 0) - needs).abs() < 0.1, "{name}: a last line that fits");
    }
}

/// Words stretch to their maximum first, then letters, then glyphs; past every maximum the words take the rest.
#[test]
fn a_line_stretches_words_then_letters_then_glyphs() {
    let plain = lay(TEXT, 4000.0, ParagraphStyle::default());
    let space = plain.clusters[5].advance;
    let line = lay(LINE, 4000.0, ParagraphStyle::default());
    let (width, gaps, letters) = (end(&line, LINE, 0) + 7.0 * space, 7.0, (LINE.len() - 1) as f32);
    let slack = 7.0 * space;
    let (even, some) = (slack / gaps, 0.33 * space);
    let after_words = slack - some * gaps;
    let cases = [
        ("words alone", [0.0; 3], [1.0; 3], (even, 0.0, false)),
        ("letters take the rest", [0.0, 0.0, 5.0], [1.0; 3], (some + after_words / letters, after_words / letters, false)),
        ("letters to their maximum", [0.0, 0.0, 0.01], [1.0; 3], (even - 0.01 * space * (letters / gaps - 1.0), 0.01 * space, false)),
        ("glyphs after letters", [0.0, 0.0, 0.01], [1.0, 1.0, 2.0], (0.0, 0.01 * space, true)),
    ];
    for (name, letter, glyph, (want_word, want_letter, scaled)) in cases {
        let l = lay(TEXT, width, style([1.0, 1.0, 1.33], letter, glyph));
        assert_eq!(TEXT[l.lines[0].range.clone()].trim_end(), LINE, "{name}");
        assert!((end(&l, TEXT, 0) - width).abs() < 0.1, "{name}: the line ends at {}", end(&l, TEXT, 0));
        let (got_word, got_letter, scale) = spacing(&l, &plain, TEXT);
        assert!((got_letter - want_letter).abs() < 0.02, "{name}: letters {got_letter}, not {want_letter}");
        assert_eq!(scale > 1.001, scaled, "{name}: {scale}");
        assert!(scaled || (got_word - want_word).abs() < 0.02, "{name}: words {got_word}, not {want_word}");
    }
}
