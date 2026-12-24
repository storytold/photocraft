//! Bulleted and numbered paragraph lists (#6725): the marker is drawn before each list item's text
//! and is not part of the text.

use photocraft_doc::TextLayer;
use photocraft_doc::text::{CharStyle, ListStyle, Numbering, Orientation, ParagraphRun, ParagraphStyle, TextAlign, TextDirection, TextRun, TextShape};

use crate::layout::GlyphOrient;
use crate::{TextEngine, TextLayout};

fn layer(paragraphs: &[(&str, Option<ListStyle>)]) -> TextLayer {
    let text = paragraphs.iter().map(|(t, _)| *t).collect::<Vec<_>>().join("\n");
    let style = CharStyle { font_family: "Inter".into(), size_pt: 24.0, ..Default::default() };
    let n = paragraphs.len();
    let runs = paragraphs
        .iter()
        .enumerate()
        // Each paragraph run covers its text and its break.
        .map(|(i, (t, list))| ParagraphRun { len: t.len() + usize::from(i + 1 < n), style: ParagraphStyle { list: list.clone(), ..Default::default() } })
        .collect();
    TextLayer { text: text.clone(), runs: vec![TextRun { len: text.len(), style }], paragraphs: runs, ..Default::default() }
}

/// The glyphs drawn for paragraph text that is not the layer's (direction marks, list markers):
/// those without a character of their own, at the paragraph's start `at`.
fn lead_glyphs(l: &TextLayout, at: usize) -> Vec<u32> {
    l.glyphs.iter().zip(&l.glyph_ranges).filter(|(_, r)| r.is_empty() && r.start == at).map(|(g, _)| g.id).collect()
}

fn numbered() -> Option<ListStyle> {
    Some(ListStyle::numbered(Numbering::Decimal, "."))
}

#[test]
fn a_list_marker_is_drawn_before_the_text_and_is_no_caret_stop() {
    let mut e = TextEngine::new();
    let plain = e.layout(&layer(&[("One", None), ("Two", None)]), 72.0);
    let list = e.layout(&layer(&[("One", Some(ListStyle::default())), ("Two", Some(ListStyle::default()))]), 72.0);
    assert!(list.glyphs.len() > plain.glyphs.len(), "the markers are drawn");
    // The text starts after the marker, and the line is that much wider.
    for (offset, line) in [(0, 0), (4, 1)] {
        assert!(list.caret(offset).0 > plain.caret(offset).0 + 1.0, "paragraph {line}");
        assert!(list.lines[line].x1 - list.lines[line].x0 > plain.lines[line].x1 - plain.lines[line].x0, "paragraph {line}");
    }
    // The carets stop at the text's characters only.
    let ranges = |l: &TextLayout| l.clusters.iter().map(|c| c.range.clone()).collect::<Vec<_>>();
    assert_eq!(ranges(&list), ranges(&plain));
}

#[test]
fn numbered_items_count_up_and_bullets_repeat() {
    let mut e = TextEngine::new();
    let bullets = e.layout(&layer(&[("A", Some(ListStyle::default())), ("B", Some(ListStyle::default()))]), 72.0);
    assert_eq!(lead_glyphs(&bullets, 0), lead_glyphs(&bullets, 2), "every item has the same bullet");
    let three = e.layout(&layer(&[("A", numbered()), ("B", numbered()), ("C", numbered())]), 72.0);
    let (first, second, third) = (lead_glyphs(&three, 0), lead_glyphs(&three, 2), lead_glyphs(&three, 4));
    assert!(first != second && second != third && first != third, "{first:?} {second:?} {third:?}");
    // The second item is numbered as a list that starts at 2.
    let from_two = e.layout(&layer(&[("A", Some(ListStyle { start: 2, ..ListStyle::numbered(Numbering::Decimal, ".") }))]), 72.0);
    assert_eq!(lead_glyphs(&from_two, 0), second);
}

#[test]
fn a_list_ends_at_a_paragraph_that_is_no_item_and_continues_past_deeper_items() {
    let mut e = TextEngine::new();
    let two = e.layout(&layer(&[("A", numbered()), ("B", numbered())]), 72.0);
    let (one, two) = (lead_glyphs(&two, 0), lead_glyphs(&two, 2));
    // A plain paragraph between numbered ones starts the numbering again.
    let broken = e.layout(&layer(&[("A", numbered()), ("B", None), ("C", numbered())]), 72.0);
    assert_eq!(lead_glyphs(&broken, 4), one);
    // A bulleted item of the same tier does too.
    let bulleted = e.layout(&layer(&[("A", numbered()), ("B", Some(ListStyle::default())), ("C", numbered())]), 72.0);
    assert_eq!(lead_glyphs(&bulleted, 4), one);
    // A deeper item doesn't: the outer list goes on to its second item.
    let nested = e.layout(&layer(&[("A", numbered()), ("B", Some(ListStyle { tier: 1, ..ListStyle::default() })), ("C", numbered())]), 72.0);
    assert_eq!(lead_glyphs(&nested, 4), two);
}

#[test]
fn a_lettered_marker_keeps_a_right_to_left_paragraph_right_to_left() {
    let mut e = TextEngine::new();
    let lettered = Some(ListStyle::numbered(Numbering::LowerAlpha, ")"));
    let l = e.layout(&layer(&[("שלום", lettered)]), 72.0);
    let lead: Vec<f32> = l.glyphs.iter().zip(&l.glyph_ranges).filter(|(_, r)| r.is_empty()).map(|(g, _)| g.x).collect();
    let text: Vec<f32> = l.glyphs.iter().zip(&l.glyph_ranges).filter(|(_, r)| !r.is_empty()).map(|(g, _)| g.x).collect();
    assert!(!lead.is_empty() && !text.is_empty());
    // The paragraph reads from the right: its marker is right of its text.
    let lead_right = lead.iter().copied().fold(f32::MIN, f32::max);
    assert!(text.iter().all(|&x| x < lead_right), "marker {lead:?}, text {text:?}");
}

/// The x of the glyphs drawn for the list marker and for the text.
fn marker_and_text_x(l: &TextLayout) -> (Vec<f32>, Vec<f32>) {
    let pick = |marker: bool| l.glyphs.iter().zip(&l.glyph_ranges).filter(|(_, r)| r.is_empty() == marker).map(|(g, _)| g.x).collect();
    (pick(true), pick(false))
}

#[test]
fn a_leading_right_to_left_mark_keeps_a_list_item_right_to_left() {
    let mut e = TextEngine::new();
    // The right-to-left mark is the first strong character, before the Latin letters.
    let l = e.layout(&layer(&[("\u{200F}ABC 123!", numbered())]), 72.0);
    let (marker, text) = marker_and_text_x(&l);
    assert!(!marker.is_empty() && !text.is_empty());
    let marker_left = marker.iter().copied().fold(f32::MAX, f32::min);
    assert!(text.iter().all(|&x| x <= marker_left), "marker {marker:?}, text {text:?}");
}

#[test]
fn the_caret_of_an_empty_right_to_left_list_item_is_on_the_text_side_of_its_marker() {
    let mut e = TextEngine::new();
    let mut t = layer(&[("", Some(ListStyle::default()))]);
    t.paragraphs[0].style.direction = TextDirection::Rtl;
    let l = e.layout(&t, 72.0);
    let (marker, _) = marker_and_text_x(&l);
    assert!(!marker.is_empty(), "the marker is drawn");
    // Right to left, the text goes left of the marker: so does the caret.
    let marker_left = marker.iter().copied().fold(f32::MAX, f32::min);
    assert!(l.caret(0).0 <= marker_left + 0.5, "caret {} marker {marker:?}", l.caret(0).0);
    // Left to right, right of it.
    let l = e.layout(&layer(&[("", Some(ListStyle::default()))]), 72.0);
    let (marker, _) = marker_and_text_x(&l);
    assert!(marker.iter().all(|&x| x < l.caret(0).0), "caret {} marker {marker:?}", l.caret(0).0);
}

#[test]
fn a_vertical_marker_turns_as_the_text_does() {
    let mut e = TextEngine::new();
    // Upright Roman digits (the default): the marker's digit stands upright too.
    let mut t = layer(&[("1", numbered())]);
    t.orientation = Orientation::Vertical;
    let l = e.layout(&t, 72.0);
    let (text, _) = l.glyphs.iter().zip(&l.glyph_ranges).find(|(_, r)| !r.is_empty()).expect("the text's digit");
    assert_eq!(text.orient, GlyphOrient::Upright, "the text's digit");
    let marker = l.glyphs.iter().zip(&l.glyph_ranges).find(|(g, r)| r.is_empty() && g.id == text.id).map(|(g, _)| g.orient);
    assert_eq!(marker, Some(GlyphOrient::Upright), "the marker's digit");
}

/// Justified to the box (Justify All, and a line a forced break ends), a right-to-left list
/// item's marker moves with the text's right edge, so the text never runs into it; left to right
/// the marker stays before the text.
#[test]
fn a_justified_list_item_keeps_its_marker_clear_of_its_text() {
    let mut e = TextEngine::new();
    for (text, align) in [("שלום עולם", TextAlign::JustifyAll), ("שלום עולם\u{3}טוב", TextAlign::JustifyLeft), ("abc def", TextAlign::JustifyAll)]
    {
        let mut t = layer(&[(text, Some(ListStyle::default()))]);
        t.paragraphs[0].style.align = align;
        let rtl = !text.starts_with('a');
        t.shape = TextShape::Box { x: 0.0, y: 0.0, width: 400.0, height: 200.0 };
        let l = e.layout(&t, 72.0);
        // The direction mark's glyph draws nothing: it is not the marker's.
        let mut plain = layer(&[("x", None)]);
        plain.paragraphs[0].style.direction = if rtl { TextDirection::Rtl } else { TextDirection::Ltr };
        let mark = lead_glyphs(&e.layout(&plain, 72.0), 0);
        // The first line's marker and text glyphs.
        let first: Vec<_> = l.glyphs.iter().zip(&l.glyph_ranges).filter(|(g, _)| (g.y - l.lines[0].baseline).abs() < 1.0).collect();
        let marker: Vec<f32> = first.iter().filter(|(g, r)| r.is_empty() && !mark.contains(&g.id)).map(|(g, _)| g.x).collect();
        let text_x: Vec<f32> = first.iter().filter(|(_, r)| !r.is_empty()).map(|(g, _)| g.x).collect();
        assert!(!marker.is_empty() && !text_x.is_empty(), "{text:?}");
        let (marker_left, marker_right) = (marker.iter().copied().fold(f32::MAX, f32::min), marker.iter().copied().fold(f32::MIN, f32::max));
        // The text's extent, from its caret clusters (the marker has none).
        let clusters: Vec<_> = l.clusters.iter().filter(|c| c.line == 0).collect();
        let text_left = clusters.iter().map(|c| c.x).fold(f32::MAX, f32::min);
        let text_right = clusters.iter().map(|c| c.x + c.advance).fold(f32::MIN, f32::max);
        let line = &l.lines[0];
        assert!(line.x1 - line.x0 > 390.0, "{text:?}: the line is justified: {line:?}");
        if rtl {
            assert!(text_right <= marker_left + 0.5, "{text:?}: marker {marker:?}, text {text_left}..{text_right}");
        } else {
            assert!(marker_right < text_left, "{text:?}: marker {marker:?}, text {text_left}..{text_right}");
            assert!(marker_left < 1.0, "{text:?}: the marker starts the line: {marker:?}");
        }
    }
}

/// A justified right-to-left list item's underline and strikethrough move with its marker, which
/// moves with the text's edge: they still run under the marker.
#[test]
fn a_justified_right_to_left_marker_keeps_its_underline_and_strikethrough() {
    let mut e = TextEngine::new();
    let mut t = layer(&[("שלום עולם", Some(ListStyle::default()))]);
    t.runs[0].style.underline = true;
    t.runs[0].style.strikethrough = true;
    t.paragraphs[0].style.align = TextAlign::JustifyAll;
    t.shape = TextShape::Box { x: 0.0, y: 0.0, width: 400.0, height: 200.0 };
    let l = e.layout(&t, 72.0);
    let mut plain = layer(&[("x", None)]);
    plain.paragraphs[0].style.direction = TextDirection::Rtl;
    let mark = lead_glyphs(&e.layout(&plain, 72.0), 0);
    let marker_right = l.glyphs.iter().zip(&l.glyph_ranges).filter(|(g, r)| r.is_empty() && !mark.contains(&g.id)).map(|(g, _)| g.x).fold(f32::MIN, f32::max);
    assert!(marker_right > f32::MIN, "the marker is drawn");
    // One underline and one strikethrough, or more when the marker is a run of its own.
    assert!(l.decorations.len() >= 2, "{:?}", l.decorations);
    for kind in [true, false] {
        // Underlines lie below the baseline, strikethroughs above it.
        let reach = l.decorations.iter().filter(|d| (d.y0 > l.lines[0].baseline) == kind).map(|d| d.x1).fold(f32::MIN, f32::max);
        assert!(reach > marker_right, "underline {kind}: the decoration ends at {reach}, before the marker at {marker_right}: {:?}", l.decorations);
    }
}

/// A narrow box that fits the marker but not the item's first word: the word starts on the
/// marker's line, which never stands alone.
#[test]
fn a_marker_never_stands_alone_on_a_line() {
    let mut e = TextEngine::new();
    let mut t = layer(&[("wonderful", Some(ListStyle::default()))]);
    t.shape = TextShape::Box { x: 0.0, y: 0.0, width: 60.0, height: 400.0 };
    let l = e.layout(&t, 72.0);
    assert!(!l.lines.is_empty());
    assert!(l.lines.iter().all(|line| !line.range.is_empty()), "a line holds no text: {:?}", l.lines);
}

/// In a box too narrow for the marker and the item's first character, the marker stays on the
/// item's first line with that character and overflows the box, whatever its last character
/// allows a break after (a hyphen or a dash does).
#[test]
fn a_marker_keeps_the_first_character_in_a_box_narrower_than_it() {
    let mut e = TextEngine::new();
    for list in [Some(ListStyle::default()), Some(ListStyle::bullet("-")), Some(ListStyle::bullet("\u{2013}")), Some(ListStyle::bullet("* *")), numbered()] {
        for width in [1.0, 8.0, 20.0, 40.0] {
            let mut t = layer(&[("wonderful", list.clone())]);
            t.shape = TextShape::Box { x: 0.0, y: 0.0, width, height: 2000.0 };
            let l = e.layout(&t, 72.0);
            assert!(!l.lines.is_empty());
            assert!(l.lines.iter().all(|line| !line.range.is_empty()), "{list:?} at {width}: a line holds no text: {:?}", l.lines);
        }
    }
}

/// A marker loaded from a document with a line break or a control character is laid out on the
/// item's lines, as if it had none.
#[test]
fn a_loaded_marker_with_a_line_break_or_control_character_adds_no_line() {
    let mut e = TextEngine::new();
    let plain = e.layout(&layer(&[("a", None), ("b", None)]), 72.0);
    for bullet in ["*\n", "*\u{2028}", "\t*", "*\u{1b}"] {
        let l = e.layout(&layer(&[("a", Some(ListStyle::bullet(bullet))), ("b", Some(ListStyle::bullet(bullet)))]), 72.0);
        assert_eq!(l.lines.len(), plain.lines.len(), "{bullet:?}");
        // The marker's glyphs: the `*` only.
        assert_eq!(lead_glyphs(&l, 0).len(), lead_glyphs(&e.layout(&layer(&[("a", Some(ListStyle::bullet("*")))]), 72.0), 0).len(), "{bullet:?}");
    }
}

/// Right-to-left punctuation that is no letter is still a strong right-to-left character.
#[test]
fn right_to_left_punctuation_starts_a_right_to_left_paragraph() {
    for c in ['\u{5BE}', '\u{61B}', '\u{61F}'] {
        assert!(crate::digits::starts_rtl(&format!("{c}abc")), "{c:?}");
    }
    assert!(!crate::digits::starts_rtl("!abc"));
    // NKo symbols and punctuation are neutral, the end of ayah an Arabic number: neither decides.
    for c in ['\u{7F7}', '\u{7F8}', '\u{7F9}', '\u{6DD}'] {
        assert!(!crate::digits::starts_rtl(&format!("{c}abc")), "{c:?}");
    }
}
