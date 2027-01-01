//! #29162: justified lines are squeezed to the paragraph's minimum spacing to hold one more word, and stretched by
//! words, letters and glyphs up to its maximum.

use photocraft_doc::TextLayer;
use photocraft_doc::text::{
    CharStyle, DynamicLayout, DynamicText, ListStyle, Orientation, ParagraphRun, ParagraphStyle, SpacingRange, TextAlign, TextDirection, TextRun, TextShape,
};
use photocraft_doc::vector::{Path, Subpath};

use crate::render::PathEl;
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

fn layer(text: &str, width: f32, style: ParagraphStyle) -> TextLayer {
    let shape = TextShape::Box { x: 0.0, y: 0.0, width, height: 400.0 };
    let paragraphs = vec![ParagraphRun { len: text.len(), style }];
    let runs = vec![TextRun { len: text.len(), style: CharStyle { font_family: "Inter".into(), size_pt: 18.0, underline: true, ..Default::default() } }];
    TextLayer { text: text.into(), runs, shape, paragraphs, ..Default::default() }
}

fn lay(text: &str, width: f32, style: ParagraphStyle) -> TextLayout {
    TextEngine::new().layout(&layer(text, width, style), 72.0)
}

/// How far line `line` reaches: the end of its last visible character.
fn end(l: &TextLayout, text: &str, line: usize) -> f32 {
    l.clusters.iter().filter(|c| c.line == line && text[c.range.clone()].trim() != "").map(|c| c.x + c.advance).fold(0.0, f32::max)
}

/// What the first word space and the first letter of `l` have on top of the unjustified `plain` line, and the width
/// factor of its glyphs, without which the letter is compared.
fn spacing(l: &TextLayout, plain: &TextLayout, text: &str) -> (f32, f32, f32) {
    let scale = l.glyphs[0].x_scale;
    let grown = |i: usize| l.clusters[i].advance - plain.clusters[i].advance * scale;
    let space = text.find(' ').unwrap();
    (l.clusters[space].advance - plain.clusters[space].advance, grown(0), scale)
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
        // The word spaces give their 20 % first; letters or glyphs only what is missing then.
        let missing = 0.1 * gaps * space;
        let (want_letter, want_glyph) = match name {
            "letters" => (-missing / (SQUEEZED.len() - 1) as f32, 1.0),
            "glyphs" => (0.0, 1.0 - missing / needs),
            _ => (0.0, 1.0),
        };
        assert!((letter - want_letter).abs() < 0.02 && (glyph - want_glyph).abs() < 0.001, "{name}: {letter} {glyph}");
        if name == "letters" || name == "glyphs" {
            let want = -0.2 * space + want_letter + space * (want_glyph - 1.0);
            assert!((word - want).abs() < 0.02, "{name}: words {word}, not {want}");
        }
        assert_eq!(word < -0.01, squeezed, "{name}: {word}");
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

/// A justified paragraph set to the every-line composer keeps to its own minimum spacing: one that forbids squeezing
/// never narrows a word space, and a lower one still holds the word it makes room for.
#[test]
fn a_justified_every_line_paragraph_keeps_to_its_own_minimum() {
    let wide = lay(TEXT, 4000.0, ParagraphStyle::default());
    let plain = lay(SQUEEZED, 4000.0, ParagraphStyle::default());
    let space = plain.clusters[5].advance;
    let needs = end(&plain, SQUEEZED, 0);
    let gaps = 8.0;
    let every_line = |style: ParagraphStyle| ParagraphStyle { every_line_composer: true, ..style };
    // A line short of the squeeze by 5 % of its word spaces (which the composer's allowance would make room for), and by 30 %.
    let (little, more) = (needs - 0.05 * gaps * space, needs - 0.3 * gaps * space);

    let l = lay(TEXT, little, every_line(style([1.0; 3], [0.0; 3], [1.0; 3])));
    assert_eq!(TEXT[l.lines[0].range.clone()].trim_end(), LINE, "a minimum that forbids squeezing put one more word on the line");
    let natural = wide.clusters[TEXT.find(' ').unwrap()].advance;
    for (i, line) in l.lines.iter().enumerate() {
        // The spaces inside the line, not the one that ends it.
        let inside = line.range.start..line.range.start + TEXT[line.range.clone()].trim_end().len();
        for c in l.clusters.iter().filter(|c| c.line == i && inside.contains(&c.range.start) && &TEXT[c.range.clone()] == " ") {
            assert!(c.advance >= natural - 0.01, "line {i}: a word space of {} is narrower than its natural {natural}", c.advance);
        }
    }

    let l = lay(TEXT, more, every_line(style([0.0, 1.0, 1.33], [0.0; 3], [1.0; 3])));
    assert_eq!(TEXT[l.lines[0].range.clone()].trim_end(), SQUEEZED, "a minimum of 0 % did not hold the word it makes room for");
    let (word, _, _) = spacing(&l, &wide, TEXT);
    assert!(word < -0.01, "the word spaces were not squeezed: {word}");
}

/// The minimum is compared by what it allows, not by its distance from the desired spacing: a word spacing of 30 / 50 /
/// 133 % has the same change to its minimum as the default 80 / 100 / 133 %, but lets a different share of the space go.
#[test]
fn a_justified_every_line_paragraph_with_another_desired_spacing_breaks_by_its_minimum() {
    let custom = style([0.3, 0.5, 1.33], [0.0; 3], [1.0; 3]);
    let every_line = ParagraphStyle { every_line_composer: true, ..custom.clone() };
    let mut engine = TextEngine::new();
    let mut lines = |style: &ParagraphStyle, width: f32| {
        let shape = TextShape::Box { x: 0.0, y: 0.0, width, height: 2000.0 };
        let l = engine.layout(&TextLayer { shape, ..layer(TEXT, 0.0, style.clone()) }, 72.0);
        l.lines.iter().map(|line| line.range.clone()).collect::<Vec<_>>()
    };
    for width in (200..440).step_by(3).map(|w| w as f32) {
        assert_eq!(lines(&every_line, width), lines(&custom, width), "breaks at {width}");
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
    let glyphs = 1.0 + (after_words - 0.01 * space * letters) / end(&line, LINE, 0);
    let cases = [
        ("words alone", [0.0; 3], [1.0; 3], (even, 0.0, 1.0)),
        ("letters take the rest", [0.0, 0.0, 5.0], [1.0; 3], (some + after_words / letters, after_words / letters, 1.0)),
        ("letters to their maximum", [0.0, 0.0, 0.01], [1.0; 3], (even - 0.01 * space * (letters / gaps - 1.0), 0.01 * space, 1.0)),
        ("glyphs after letters", [0.0, 0.0, 0.01], [1.0, 1.0, 2.0], (some + 0.01 * space + space * (glyphs - 1.0), 0.01 * space, glyphs)),
    ];
    for (name, letter, glyph, (want_word, want_letter, want_scale)) in cases {
        let l = lay(TEXT, width, style([1.0, 1.0, 1.33], letter, glyph));
        assert_eq!(TEXT[l.lines[0].range.clone()].trim_end(), LINE, "{name}");
        assert!((end(&l, TEXT, 0) - width).abs() < 0.1, "{name}: the line ends at {}", end(&l, TEXT, 0));
        let (got_word, got_letter, scale) = spacing(&l, &plain, TEXT);
        assert!((got_letter - want_letter).abs() < 0.02, "{name}: letters {got_letter}, not {want_letter}");
        assert!((scale - want_scale).abs() < 0.001, "{name}: {scale}, not {want_scale}");
        assert!((got_word - want_word).abs() < 0.02, "{name}: words {got_word}, not {want_word}");
    }
}

/// Whatever the text and the values, a line that wraps ends at the box edge and none goes past it.
#[test]
fn every_wrapped_line_ends_at_the_box_edge() {
    let wide = || style([0.0, 1.0, 1.33], [-0.1, 0.0, 0.1], [0.9, 1.0, 1.1]);
    let base = |text: &str| layer(text, 0.0, wide());
    let scaled = |scale: f32| CharStyle { font_family: "Inter".into(), size_pt: 18.0, horizontal_scale: scale, ..Default::default() };
    let with = |style: ParagraphStyle| layer(TEXT, 0.0, style);
    let half = TEXT.find("that").unwrap();
    let runs = vec![TextRun { len: half, style: scaled(0.5) }, TextRun { len: TEXT.len() - half, style: scaled(1.5) }];
    let cases = [
        ("defaults", with(style([0.8, 1.0, 1.33], [0.0; 3], [1.0; 3]))),
        ("all three", with(wide())),
        ("changed desired values", with(style([1.0, 1.5, 2.0], [0.05, 0.1, 0.1], [0.8, 0.9, 1.0]))),
        ("leading spaces", layer(&format!("     {TEXT}"), 0.0, style([0.5, 1.0, 1.0], [0.0; 3], [1.0; 3]))),
        ("leading spaces, letters", base(&format!("     {TEXT}"))),
        (
            "leading spaces after a direction mark",
            layer(&format!("     {TEXT}"), 0.0, ParagraphStyle { direction: TextDirection::Ltr, ..style([0.5, 1.0, 1.0], [0.0; 3], [1.0; 3]) }),
        ),
        ("far letter minimum", with(style([1.0; 3], [-0.5, 0.0, 0.0], [1.0; 3]))),
        ("zero-width spaces", base(&TEXT.replace("ra", "r\u{200b}a"))),
        ("first-line indent", with(ParagraphStyle { first_line_indent_pt: 40.0, ..wide() })),
        ("list", with(ParagraphStyle { list: Some(ListStyle::bullet("\u{2022}")), ..wide() })),
        ("hyphenation", with(ParagraphStyle { hyphenate: true, ..wide() })),
        ("whole pixels", TextLayer { fractional_widths: false, ..with(wide()) }),
        ("mixed scales", TextLayer { runs, ..with(style([0.0, 1.0, 1.0], [-1.0, 0.0, 0.0], [1.0; 3])) }),
    ];
    let mut engine = TextEngine::new();
    for (name, layer) in cases {
        for width in (240..440).step_by(13).map(|w| w as f32) {
            let shape = TextShape::Box { x: 0.0, y: 0.0, width, height: 2000.0 };
            let l = engine.layout(&TextLayer { shape, ..layer.clone() }, 72.0);
            let (last, wrapped) = l.lines.split_last().unwrap();
            assert!(last.x1 < width + 0.1, "{name} at {width}: the last line ends at {}", last.x1);
            for (i, line) in wrapped.iter().enumerate() {
                assert!((line.x1 - width).abs() < 0.1, "{name} at {width}: line {i} ends at {}", line.x1);
            }
        }
    }
}

/// Text the limits are not used for lies the same with and without them.
#[test]
fn other_text_ignores_the_minimum_and_maximum() {
    let fixed = || style([1.0; 3], [0.0; 3], [1.0; 3]);
    let wide = || style([0.0, 1.0, 1.0], [-0.1, 0.0, 0.5], [0.5, 1.0, 2.0]);
    let tabbed = TEXT.replacen(' ', "\t", 1);
    let hebrew = format!("{TEXT} \u{5e9}\u{5dc}\u{5d5}\u{5dd} {TEXT}");
    let cases = [
        ("a tab", tabbed.as_str(), Orientation::Horizontal, TextAlign::JustifyLeft),
        ("a right-to-left word", &hebrew, Orientation::Horizontal, TextAlign::JustifyLeft),
        ("vertical", TEXT, Orientation::Vertical, TextAlign::JustifyLeft),
        ("not justified", TEXT, Orientation::Horizontal, TextAlign::Left),
        ("Dynamic Text on a circle", TEXT, Orientation::Horizontal, TextAlign::JustifyLeft),
        ("Dynamic Text as a block", TEXT, Orientation::Horizontal, TextAlign::JustifyLeft),
    ];
    for (name, text, orientation, align) in cases {
        for width in [300.0, 337.0, 371.0] {
            let places = |style: ParagraphStyle| {
                let dynamic = match name {
                    "Dynamic Text on a circle" => Some(DynamicText::new(DynamicLayout::Circle)),
                    "Dynamic Text as a block" => Some(DynamicText::new(DynamicLayout::Block)),
                    _ => None,
                };
                let layer = TextLayer { orientation, dynamic, ..layer(text, width, ParagraphStyle { align, ..style }) };
                let layer = TextLayer { shape: TextShape::Box { x: 0.0, y: 0.0, width, height: width }, ..layer };
                let l = TextEngine::new().layout(&layer, 72.0);
                l.glyphs.iter().map(|g| (g.id, g.x, g.y, g.x_scale)).collect::<Vec<_>>()
            };
            assert_eq!(places(wide()), places(fixed()), "{name} at {width}");
        }
    }
}

/// A line that stretches its glyphs draws them wider, accents stay on their letters, and a list marker keeps its width.
#[test]
fn drawing_applies_the_width_of_the_glyphs() {
    let text = format!("q\u{303}{TEXT}");
    let list = Some(ListStyle::bullet("\u{2022}"));
    let plain = lay(&text, 4000.0, ParagraphStyle { list: list.clone(), ..Default::default() });
    let bounds = |l: &TextLayout| -> Vec<(f64, f64)> {
        crate::render::outlines(l, &photocraft_geom::Affine::IDENTITY, None)
            .iter()
            .map(|glyph| {
                let xs = glyph.iter().filter_map(|el| match *el {
                    PathEl::MoveTo(p) | PathEl::LineTo(p) | PathEl::QuadTo(_, p) | PathEl::CurveTo(_, _, p) => Some(p[0]),
                    PathEl::Close => None,
                });
                xs.fold((f64::MAX, f64::MIN), |(a, b), x| (a.min(x), b.max(x)))
            })
            .collect()
    };
    // Desired glyph scaling of its own, on top of which the line is stretched.
    for desired in [1.0, 1.5] {
        let l = lay(&text, 300.0, ParagraphStyle { list: list.clone(), ..style([1.0; 3], [0.0; 3], [desired, desired, 2.0]) });
        let (wide, own) = (bounds(&l), bounds(&plain));
        // The first glyph of the text itself, after the list marker's.
        let letter = l.glyph_ranges.iter().position(|r| *r == (0..1)).unwrap();
        let scale = f64::from(l.glyphs[letter].x_scale);
        assert!(scale > 1.01, "the first line stretches its glyphs: {scale}");
        // From the letters as shaped.
        let scale = scale * f64::from(desired);
        let width = |b: (f64, f64)| b.1 - b.0;
        assert!((width(wide[0]) - f64::from(desired) * width(own[0])).abs() < 0.01, "the marker keeps its width");
        let (q, tilde) = (1, 2);
        for i in [q, tilde] {
            assert!((width(wide[i]) - scale * width(own[i])).abs() < 0.05, "glyph {i} is drawn {scale} as wide");
        }
        let offset = |b: &[(f64, f64)]| b[tilde].0 - b[q].0;
        assert!((offset(&wide) - scale * offset(&own)).abs() < 0.1, "the accent is {} from its letter, not {scale} x {}", offset(&wide), offset(&own));
    }
}

/// A word space that kerning narrows gives only what it has left: no space gets narrower than nothing, and the others
/// take what is missing.
#[test]
fn a_kerned_word_space_is_not_squeezed_past_nothing() {
    let plain = lay(SQUEEZED, 4000.0, ParagraphStyle::default());
    let space = plain.clusters[5].advance;
    let width = end(&plain, SQUEEZED, 0) - 0.8 * 8.0 * space;
    // The first word space loses 60 % to kerning; a letter gains as much.
    let kern = 0.6 * space / 18.0 * 1000.0;
    let base = layer(TEXT, width, style([0.0, 1.0, 1.0], [0.0; 3], [1.0; 3]));
    let font = base.runs[0].style.clone();
    let run = |len: usize, manual: f32| TextRun { len, style: CharStyle { kern: manual, ..font.clone() } };
    let runs = vec![run(5, 0.0), run(1, -kern), run(1, kern), run(TEXT.len() - 7, 0.0)];
    let l = TextEngine::new().layout(&TextLayer { runs, ..base }, 72.0);
    assert_eq!(TEXT[l.lines[0].range.clone()].trim_end(), SQUEEZED);
    assert!((end(&l, TEXT, 0) - width).abs() < 0.1, "the line ends at {} of {width}", end(&l, TEXT, 0));
    for c in l.clusters.iter().filter(|c| c.line == 0) {
        assert!(c.advance > -0.01, "{:?} is {} wide", &TEXT[c.range.clone()], c.advance);
    }
}

/// Text in a shape is not squeezed: a lower minimum moves nothing. It stretches its letters and glyphs up to their maximum.
#[test]
fn text_in_a_shape_is_stretched_but_not_squeezed() {
    let lay = |style: ParagraphStyle, width: f64| {
        let path = Path { subpaths: vec![Subpath::polygon(&[(0.0, 0.0), (width, 0.0), (width, 400.0), (0.0, 400.0)])], ..Default::default() };
        TextEngine::new().layout(&TextLayer { shape: TextShape::Area { path }, ..layer(TEXT, 0.0, style) }, 72.0)
    };
    let places = |l: &TextLayout| l.clusters.iter().map(|c| (c.line, c.x)).collect::<Vec<_>>();
    let (mut widened, mut scaled) = (0, 0);
    for width in (240..440).step_by(20).map(f64::from) {
        let plain = lay(style([1.0; 3], [0.0; 3], [1.0; 3]), width);
        assert_eq!(places(&lay(style([0.0, 1.0, 1.0], [-0.1, 0.0, 0.0], [0.5, 1.0, 1.0]), width)), places(&plain), "at {width}");
        let wide = lay(style([1.0; 3], [0.0, 0.0, 0.5], [1.0; 3]), width);
        widened += usize::from(wide.clusters[0].advance > plain.clusters[0].advance + 0.01);
        scaled += usize::from(lay(style([1.0; 3], [0.0; 3], [1.0, 1.0, 2.0]), width).glyphs[0].x_scale > 1.001);
    }
    assert!(widened > 0 && scaled > 0, "first lines that stretch their letters: {widened}, their glyphs: {scaled}");
}

/// A zero-width space inside a word takes no letter spacing of the stretch, tracked or not, and does not count as the
/// line's last letter.
#[test]
fn zero_width_characters_take_no_letter_share() {
    for desired in [0.0, 0.1] {
        let text = TEXT.replacen("paragraph", "para\u{200b}graph", 1).replacen("over", "over\u{200e}", 1);
        let spacing = || style([1.0; 3], [desired, desired, 0.5], [1.0; 3]);
        let plain = lay(&text, 4000.0, spacing());
        // The first line ends at the direction mark after "over", with some room to fill.
        let mark = text.find('\u{200e}').unwrap();
        let last = plain.clusters.iter().position(|c| c.range.end == mark).expect("the letter before the mark");
        let l = lay(&text, plain.clusters[last].x + plain.clusters[last].advance + 10.0, spacing());
        assert!(text[l.lines[0].range.clone()].trim_end().ends_with('\u{200e}'), "{:?}", l.lines[0]);
        let grown = |i: usize| l.clusters[i].advance - plain.clusters[i].advance;
        let at = l.clusters.iter().position(|c| &text[c.range.clone()] == "\u{200b}").expect("a cluster of its own");
        assert!(grown(0) > 0.05, "the first line stretches its letters: {}", grown(0));
        assert!((grown(at - 1) + grown(at) - grown(0)).abs() < 0.02, "{} and {} at the space, {} elsewhere", grown(at - 1), grown(at), grown(0));
        assert!(grown(last).abs() < 0.02, "the line's last letter takes no share: {}", grown(last));
    }
}

/// With whole-pixel widths, letters still give their share: the word spaces stay within a pixel of their minimum.
#[test]
fn whole_pixels_keep_the_word_spaces_at_their_minimum() {
    let plain = lay(SQUEEZED, 4000.0, ParagraphStyle::default());
    let space = plain.clusters[5].advance;
    let width = end(&plain, SQUEEZED, 0) - 0.2 * 8.0 * space - 0.045 * (SQUEEZED.len() - 1) as f32 * space;
    let l = TextEngine::new().layout(&TextLayer { fractional_widths: false, ..layer(TEXT, width, style([0.8, 1.0, 1.0], [-0.05, 0.0, 0.0], [1.0; 3])) }, 72.0);
    assert_eq!(TEXT[l.lines[0].range.clone()].trim_end(), SQUEEZED);
    for c in l.clusters.iter().filter(|c| c.range.end < SQUEEZED.len() && &TEXT[c.range.clone()] == " ") {
        assert!(c.advance > 0.75 * space - 1.0, "a word space of {} against {space}", c.advance);
    }
}

/// A word part and its hyphen count at the minimum spacing too.
#[test]
fn a_squeezed_line_can_end_at_a_hyphen() {
    if craft::proof::hyphen::hyphen_points_in("hyphenation", &Default::default(), craft::proof::ProofLang::En).is_empty() {
        eprintln!("skipped: built without craft-i18n's hyphenation data (set CRAFT_I18N_DIR)");
        return;
    }
    let text = "The old international communication of hyphenation in many old books";
    let space = lay(text, 4000.0, ParagraphStyle::default()).clusters[3].advance;
    for (name, word, glyph) in [("words", [0.2, 1.0, 1.0], [1.0; 3]), ("glyphs", [1.0; 3], [0.5, 1.0, 1.0])] {
        let found = (200..400).step_by(3).map(|w| w as f32).any(|width| {
            let l = lay(text, width, ParagraphStyle { hyphenate: true, ..style(word, [0.0; 3], glyph) });
            assert!((l.lines[0].x1 - width).abs() < 0.1, "{name} at {width}: {:?}", l.lines[0]);
            let inside = text[l.lines[0].range.end..].starts_with(char::is_alphabetic) && !text[..l.lines[0].range.end].ends_with(' ');
            inside && l.clusters[3].advance < space - 0.5
        });
        assert!(found, "{name}: no squeezed line ends at a hyphen");
    }
}

/// The limit of hyphens in a row holds for squeezed lines: the refused part of a word is not squeezed back onto its line.
#[test]
fn squeezed_lines_keep_to_the_hyphen_limit() {
    if craft::proof::hyphen::hyphen_points_in("hyphenation", &Default::default(), craft::proof::ProofLang::En).is_empty() {
        eprintln!("skipped: built without craft-i18n's hyphenation data (set CRAFT_I18N_DIR)");
        return;
    }
    let text = ["international communication hyphenation information"; 4].join(" ");
    let mut limited = 0;
    for width in (260..420).step_by(4).map(|w| w as f32) {
        let in_a_row = |hyphenate_limit: u32| {
            let l = lay(&text, width, ParagraphStyle { hyphenate: true, hyphenate_limit, ..style([0.2, 1.0, 1.0], [0.0; 3], [1.0; 3]) });
            let (_, wrapped) = l.lines.split_last().unwrap();
            assert!(wrapped.iter().all(|line| (line.x1 - width).abs() < 0.1), "limit {hyphenate_limit} at {width}: {wrapped:?}");
            let hyphened = |line: &crate::LineInfo| text[line.range.end..].starts_with(char::is_alphabetic) && !text[..line.range.end].ends_with(' ');
            wrapped.windows(2).any(|pair| hyphened(&pair[0]) && hyphened(&pair[1]))
        };
        limited += usize::from(in_a_row(0));
        assert!(!in_a_row(1), "two hyphens in a row at {width}");
    }
    assert!(limited > 0, "no width has two hyphens in a row without the limit");
}
