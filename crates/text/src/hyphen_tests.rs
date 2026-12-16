//! Paragraph › Hyphenate (#8942): paragraph text breaks words at their hyphenation points, in
//! the text's language, and draws a hyphen where it does.

use photocraft_doc::TextLayer;
use photocraft_doc::text::{CharStyle, ParagraphRun, ParagraphStyle, TextRun, TextShape};

use crate::{TextEngine, TextLayout};

/// The hyphenation data is embedded from craft-i18n (`CRAFT_I18N_DIR`), as CI and releases build;
/// without it there are no hyphenation points to test.
fn has_hyphenation_data() -> bool {
    let found = !craft::proof::hyphen::hyphen_points_in("hyphenation", &Default::default(), craft::proof::ProofLang::En).is_empty();
    if !found {
        eprintln!("skipped: built without craft-i18n's hyphenation data (set CRAFT_I18N_DIR)");
    }
    found
}

fn layer(text: &str, language: Option<&str>, shape: TextShape, hyphenate: bool) -> TextLayer {
    let style = CharStyle { font_family: "Inter".into(), size_pt: 24.0, language: language.map(str::to_string), ..Default::default() };
    TextLayer {
        text: text.into(),
        runs: vec![TextRun { len: text.len(), style }],
        paragraphs: vec![ParagraphRun { len: text.len(), style: ParagraphStyle { hyphenate, ..Default::default() } }],
        shape,
        ..Default::default()
    }
}

fn boxed(width: f32) -> TextShape {
    TextShape::Box { x: 0.0, y: 0.0, width, height: 1000.0 }
}

/// Width of `text` set as point text.
fn point_width(e: &mut TextEngine, text: &str) -> f32 {
    let l = e.layout(&layer(text, None, TextShape::Point, false), 72.0);
    l.lines.iter().map(|l| l.x1 - l.x0).fold(0.0, f32::max)
}

/// Whether line `i` ends between two letters of a word.
fn ends_inside_a_word(text: &str, l: &TextLayout, i: usize) -> bool {
    let end = l.lines[i].range.end;
    let (before, after) = (text[..end].chars().next_back(), text[end..].chars().next());
    before.is_some_and(char::is_alphabetic) && after.is_some_and(char::is_alphabetic)
}

/// The glyphs of line `i`, by their text ranges' line.
fn line_glyphs(l: &TextLayout, i: usize) -> impl Iterator<Item = (&crate::PlacedGlyph, &std::ops::Range<usize>)> {
    let r = l.lines[i].range.clone();
    l.glyphs.iter().zip(&l.glyph_ranges).filter(move |(_, gr)| gr.start >= r.start && gr.end <= r.end)
}

#[test]
fn hyphenate_breaks_words_with_a_hyphen_inside_the_box() {
    if !has_hyphenation_data() {
        return;
    }
    let mut e = TextEngine::new();
    let text = "The international communication of hyphenation";
    // Every word fits a line on its own, so only hyphenation breaks inside one.
    let widest = text.split(' ').map(|w| point_width(&mut e, w)).fold(0.0, f32::max);
    let width = widest + 2.0;
    let hyphen_id = e.layout(&layer("-", None, TextShape::Point, false), 72.0).glyphs[0].id;

    let off = e.layout(&layer(text, None, boxed(width), false), 72.0);
    assert!((0..off.lines.len()).all(|i| !ends_inside_a_word(text, &off, i)), "{:?}", off.lines);
    assert!(!off.glyphs.iter().any(|g| g.id == hyphen_id));

    let on = e.layout(&layer(text, None, boxed(width), true), 72.0);
    let split: Vec<usize> = (0..on.lines.len()).filter(|&i| ends_inside_a_word(text, &on, i)).collect();
    assert!(!split.is_empty(), "no word hyphenated: {:?}", on.lines);
    for &i in &split {
        // The line's last glyph is a hyphen, belonging to the line's last letter.
        let (last, range) = line_glyphs(&on, i).max_by(|a, b| a.0.x.total_cmp(&b.0.x)).expect("glyphs on the line");
        assert_eq!(last.id, hyphen_id, "line {i} {:?}", on.lines[i]);
        assert_eq!(range.end, on.lines[i].range.end);
    }
    // Only the hyphens at line ends are drawn.
    assert_eq!(on.glyphs.iter().filter(|g| g.id == hyphen_id).count(), split.len());
    for line in &on.lines {
        assert!(line.x0 >= -1e-3 && line.x1 <= width + 1e-3, "{line:?} outside {width}");
    }
    // Hyphenation fills the lines: no more lines than without it.
    assert!(on.lines.len() <= off.lines.len());
}

/// The soft hyphens the layout inserts don't move layer offsets: lines cover the text without
/// gaps, carets stop at the same characters, and every glyph belongs to a caret cluster.
#[test]
fn hyphenation_keeps_text_offsets() {
    if !has_hyphenation_data() {
        return;
    }
    let mut e = TextEngine::new();
    let text = "Extraordinary hyphenation everywhere, internationally";
    let off = e.layout(&layer(text, None, boxed(150.0), false), 72.0);
    let on = e.layout(&layer(text, None, boxed(150.0), true), 72.0);
    assert_ne!(on.lines, off.lines, "hyphenation changed no line");
    assert_eq!(on.lines.first().map(|l| l.range.start), Some(0));
    assert_eq!(on.lines.last().map(|l| l.range.end), Some(text.len()));
    for w in on.lines.windows(2) {
        assert_eq!(w[0].range.end, w[1].range.start);
    }
    let starts = |l: &TextLayout| {
        let mut s: Vec<usize> = l.clusters.iter().map(|c| c.range.start).collect();
        s.sort_unstable();
        s
    };
    assert_eq!(starts(&on), starts(&off));
    assert_eq!(on.glyphs.len(), on.glyph_ranges.len());
    for range in &on.glyph_ranges {
        assert!(on.clusters.iter().any(|c| c.range == *range), "no cluster for {range:?}");
    }
}

/// Words hyphenate by their own language's rules (the run's language).
#[test]
fn hyphenation_follows_the_text_language() {
    if !has_hyphenation_data() {
        return;
    }
    let mut e = TextEngine::new();
    let text = "Diese Rechtschreibung";
    let word = text.find('R').unwrap_or(0);
    let width = point_width(&mut e, "Rechtschreibung") + 2.0;
    let german = e.layout(&layer(text, Some("de-DE"), boxed(width), true), 72.0);
    // Recht·schrei·bung: the first line ends at one of the German word's syllable breaks.
    let end = german.lines[0].range.end;
    assert!([word + 5, word + 11].contains(&end), "{:?}", german.lines);
    // The English patterns don't hyphenate it: the word goes to the next line whole.
    let english = e.layout(&layer(text, Some("en-US"), boxed(width), true), 72.0);
    assert_eq!(english.lines[1].range.start, word, "{:?}", english.lines);
}

/// A word hyphenates by the language of its letters, not of punctuation before them in another
/// run.
#[test]
fn hyphenation_language_comes_from_the_letters_not_leading_punctuation() {
    if !has_hyphenation_data() {
        return;
    }
    let mut e = TextEngine::new();
    let text = "Diese (Rechtschreibung)";
    let paren = text.find('(').unwrap_or(0);
    let word = paren + 1;
    let mut t = layer(text, Some("de-DE"), boxed(point_width(&mut e, "Diese (Rechtschrei-") + 2.0), true);
    let de = t.runs[0].style.clone();
    let en = CharStyle { language: Some("en-US".into()), ..de.clone() };
    t.runs = vec![TextRun { len: paren, style: de.clone() }, TextRun { len: 1, style: en }, TextRun { len: text.len() - word, style: de }];
    let l = e.layout(&t, 72.0);
    // Recht·schrei·bung: the German word breaks at one of its syllables.
    let end = l.lines[0].range.end;
    assert!([word + 5, word + 11].contains(&end), "{:?}", l.lines);
}

/// The hyphen drawn at a line's end is part of its letter's extent, as a selection paints it.
#[test]
fn line_end_hyphen_is_inside_its_letters_extent() {
    if !has_hyphenation_data() {
        return;
    }
    let mut e = TextEngine::new();
    let text = "The international communication of hyphenation";
    let width = text.split(' ').map(|w| point_width(&mut e, w)).fold(0.0, f32::max) + 2.0;
    let hyphen_id = e.layout(&layer("-", None, TextShape::Point, false), 72.0).glyphs[0].id;
    let on = e.layout(&layer(text, None, boxed(width), true), 72.0);
    let split: Vec<usize> = (0..on.lines.len()).filter(|&i| ends_inside_a_word(text, &on, i)).collect();
    assert!(!split.is_empty(), "no word hyphenated: {:?}", on.lines);
    let hyphen_x = point_width(&mut e, "-");
    for i in split {
        let end = on.lines[i].range.end;
        let (hyphen, _) = line_glyphs(&on, i).find(|(g, _)| g.id == hyphen_id).expect("a hyphen ends the line");
        let owner = on.clusters.iter().find(|c| c.line == i && c.range.end == end).expect("the line's last letter");
        assert!(owner.x < hyphen.x && owner.x + owner.advance >= hyphen.x + hyphen_x * 0.5, "{owner:?} vs hyphen at {}", hyphen.x);
    }
}

/// Hyphenation's extra breaks don't use up an area paragraph's passes: text that lays out without
/// hyphenation lays out with it.
#[test]
fn area_hyphenation_hides_no_text_that_fits_without_it() {
    if !has_hyphenation_data() {
        return;
    }
    use photocraft_doc::vector::{Path, Subpath};
    let mut e = TextEngine::new();
    let text = "international communication hyphenation ".repeat(6);
    let text = text.trim_end();
    // Each row: a span too narrow for any word, then a wide one. Every line is planned in the
    // narrow span first and costs a pass to move.
    let path = Path::new(vec![
        Subpath::polygon(&[(0.0, 0.0), (30.0, 0.0), (30.0, 2000.0), (0.0, 2000.0)]),
        Subpath::polygon(&[(60.0, 0.0), (260.0, 0.0), (260.0, 2000.0), (60.0, 2000.0)]),
    ]);
    let off = e.layout(&layer(text, None, TextShape::Area { path: path.clone() }, false), 72.0);
    assert_eq!(off.lines.last().map(|l| l.range.end), Some(text.len()), "{:?}", off.lines);
    let on = e.layout(&layer(text, None, TextShape::Area { path }, true), 72.0);
    assert!((0..on.lines.len()).any(|i| ends_inside_a_word(text, &on, i)), "no word hyphenated: {:?}", on.lines);
    assert_eq!(on.lines.last().map(|l| l.range.end), Some(text.len()), "{:?}", on.lines);
}

/// A box too narrow for a letter and a hyphen leaves no line holding only a soft hyphen: every
/// line has text.
#[test]
fn a_narrow_box_leaves_no_empty_lines() {
    if !has_hyphenation_data() {
        return;
    }
    let mut e = TextEngine::new();
    let text = "international communication hyphenation";
    for width in [10.0, 30.0] {
        let on = e.layout(&layer(text, None, boxed(width), true), 72.0);
        assert!(on.lines.iter().all(|l| l.range.start < l.range.end), "at {width}: {:?}", on.lines);
    }
}
