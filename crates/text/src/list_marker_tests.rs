//! List paragraphs (#6725, the part #17396 needs): a paragraph's list marker is drawn before its first line exactly as
//! the same characters typed there would be, numbers and letters count the items in a row, and the marker takes no
//! caret stop.

use photocraft_doc::TextLayer;
use photocraft_doc::text::{ListKind, ParagraphList, ParagraphRun, ParagraphStyle};

use crate::{TextEngine, TextLayout};

fn point(text: &str) -> TextLayer {
    TextLayer { text: text.into(), font_family: "Inter".into(), size_pt: 24.0, ..Default::default() }
}

/// `text` whose paragraphs (each with its break) have the list styles `lists`.
fn listed(text: &str, lists: &[Option<ListKind>]) -> TextLayer {
    let mut t = point(text);
    t.paragraphs = crate::layout::split_paragraphs(text)
        .into_iter()
        .zip(lists)
        .map(|(range, kind)| ParagraphRun {
            len: range.len(),
            style: ParagraphStyle { list: kind.map(|kind| ParagraphList { kind, tier: 0 }), ..Default::default() },
        })
        .collect();
    t
}

/// The x of each line's caret stops.
fn stops(l: &TextLayout, line: usize) -> Vec<f32> {
    l.clusters.iter().filter(|c| c.line == line).map(|c| c.x).collect()
}

#[test]
fn list_markers_are_drawn_like_the_typed_markers_without_caret_stops() {
    let mut engine = TextEngine::new();
    let numbered = Some(ListKind::Numbered);
    for (text, lists, typed) in [
        ("a\nb\nc", vec![numbered; 3], "1. a\n2. b\n3. c"),
        ("x\ny", vec![Some(ListKind::Lettered); 2], "a) x\nb) y"),
        ("x\nz", vec![Some(ListKind::Bullet('*')); 2], "* x\n* z"),
        ("x\nz", vec![Some(ListKind::Bullet('-')); 2], "- x\n- z"),
        // An ordinary paragraph ends the list: the next one counts from 1 again.
        ("a\nm\nb", vec![numbered, None, numbered], "1. a\nm\n1. b"),
    ] {
        let list = engine.layout(&listed(text, &lists), 72.0);
        let plain = engine.layout(&point(typed), 72.0);
        let ids = |l: &TextLayout| l.glyphs.iter().map(|g| g.id).collect::<Vec<_>>();
        assert_eq!(ids(&list), ids(&plain), "{typed:?}: the markers draw the typed glyphs");
        for (a, b) in list.glyphs.iter().zip(&plain.glyphs) {
            assert!((a.x - b.x).abs() < 0.01 && (a.y - b.y).abs() < 0.01, "{typed:?}: a glyph at {:?}, typed at {:?}", (a.x, a.y), (b.x, b.y));
        }
        assert_eq!(list.lines.len(), plain.lines.len(), "{typed:?}");
        for (i, line) in list.lines.iter().enumerate() {
            let (ours, typed_stops) = (stops(&list, i), stops(&plain, i));
            // Each item is one character: its caret stop is where the typed line's last character is.
            assert_eq!(ours.len(), text.split('\n').nth(i).map_or(0, |p| p.chars().count()), "{typed:?}: line {i} has no marker stops");
            assert!(
                ours.iter().zip(typed_stops.iter().rev().take(ours.len()).rev()).all(|(a, b)| (a - b).abs() < 0.01),
                "{typed:?}: line {i} characters at {ours:?}, typed at {typed_stops:?}"
            );
            assert!((line.x1 - plain.lines[i].x1).abs() < 0.01, "{typed:?}: line {i} reaches as far as the typed line");
        }
    }
}

/// An empty item's caret sits where the next typed character goes: after the marker and its space, not before the space
/// the marker hangs.
#[test]
fn the_caret_of_an_empty_item_is_after_its_marker() {
    let mut engine = TextEngine::new();
    for (text, lists, typed, offset, typed_offset) in [
        ("", vec![Some(ListKind::Numbered)], "1. ", 0, 3),
        ("a\n", vec![Some(ListKind::Numbered); 2], "1. a\n2. ", 2, 8),
        ("", vec![Some(ListKind::Lettered)], "a) ", 0, 3),
        ("", vec![Some(ListKind::Bullet('*'))], "* ", 0, 2),
    ] {
        let list = engine.layout(&listed(text, &lists), 72.0);
        let plain = engine.layout(&point(typed), 72.0);
        let (ours, theirs) = (list.caret(offset), plain.caret(typed_offset));
        assert!((ours.0 - theirs.0).abs() < 0.01, "{typed:?}: caret at {ours:?}, typed at {theirs:?}");
    }
}

/// `layer` with one character style over all of its text.
fn styled(mut layer: TextLayer, style: photocraft_doc::text::CharStyle) -> TextLayer {
    layer.runs = vec![photocraft_doc::text::TextRun { len: layer.text.len(), style }];
    layer
}

/// The marker takes the paragraph's tracking, caps and digits, as the same characters typed there would.
#[test]
fn list_markers_take_the_paragraph_character_style() {
    use photocraft_doc::text::{Caps, CharStyle, Digits};
    let mut engine = TextEngine::new();
    let base = CharStyle { font_family: "Inter".into(), size_pt: 24.0, ..Default::default() };
    for (label, style, kind, text, typed) in [
        ("tracking", CharStyle { tracking: 300.0, ..base.clone() }, ListKind::Numbered, "a\nb", "1. a\n2. b"),
        ("all caps", CharStyle { caps: Caps::AllCaps, ..base.clone() }, ListKind::Lettered, "x\ny", "a) x\nb) y"),
        ("digits", CharStyle { digits: Digits::Devanagari, ..base.clone() }, ListKind::Numbered, "a\nb", "1. a\n2. b"),
    ] {
        let list = engine.layout(&styled(listed(text, &[Some(kind); 2]), style.clone()), 72.0);
        let plain = engine.layout(&styled(point(typed), style), 72.0);
        let ids = |l: &TextLayout| l.glyphs.iter().map(|g| g.id).collect::<Vec<_>>();
        assert_eq!(ids(&list), ids(&plain), "{label}: the marker draws the typed glyphs");
        for (a, b) in list.glyphs.iter().zip(&plain.glyphs) {
            assert!((a.x - b.x).abs() < 0.01 && (a.y - b.y).abs() < 0.01, "{label}: a glyph at {:?}, typed at {:?}", (a.x, a.y), (b.x, b.y));
        }
    }
}

/// A right-to-left paragraph reads right to left whatever its marker: a letter ahead of the text must not decide.
#[test]
fn a_lettered_marker_leaves_the_text_direction_to_the_text() {
    let mut engine = TextEngine::new();
    let hebrew = "\u{5e9}\u{5dc}\u{5d5}\u{5dd}";
    for kind in [ListKind::Numbered, ListKind::Lettered] {
        let l = engine.layout(&listed(hebrew, &[Some(kind)]), 72.0);
        let first = l.clusters.iter().map(|c| c.x).fold(f32::INFINITY, f32::min);
        assert!(first - l.lines[0].x0 < 1.0, "{kind:?}: the marker is at the right, the text starts at the line's left edge");
    }
}

/// Justification moves a right-to-left item's marker with the text edge it stands at: the marker stays at the line's
/// right end, clear of the stretched letters, as a left-to-right one stays at the left end.
#[test]
fn a_justified_right_to_left_item_keeps_its_marker_at_the_right_end() {
    use photocraft_doc::text::TextAlign;
    let mut engine = TextEngine::new();
    let word = "\u{5e9}\u{5dc}\u{5d5}\u{5dd}";
    // The last line of a Justify All paragraph, and a line a forced break ends in a Justify Left one.
    for (text, align) in [(format!("{word} {word} {word}"), TextAlign::JustifyAll), (format!("{word} {word} {word}\u{3}{word}"), TextAlign::JustifyLeft)] {
        let mut t = listed(&text, &[Some(ListKind::Numbered)]);
        t.shape = photocraft_doc::text::TextShape::Box { x: 0.0, y: 0.0, width: 300.0, height: 200.0 };
        t.paragraphs[0].style.align = align;
        let l = engine.layout(&t, 72.0);
        let text_end = l.clusters.iter().filter(|c| c.line == 0).map(|c| c.x + c.advance).fold(f32::NEG_INFINITY, f32::max);
        let marker_start = l.glyphs.iter().filter(|g| l.faces[g.face as usize].size_px > 0.0).map(|g| g.x).fold(f32::NEG_INFINITY, f32::max);
        assert!(marker_start >= text_end - 1.0, "{align:?}: the marker's glyphs start at {marker_start}, the stretched letters end at {text_end}");
    }
}

/// Vertical type sets the marker's characters as it sets the same characters typed: upright roman text stays upright,
/// rotated roman text turns with the column.
#[test]
fn vertical_list_markers_are_set_like_the_typed_markers() {
    use photocraft_doc::text::{CharStyle, Orientation};
    let mut engine = TextEngine::new();
    let base = CharStyle { font_family: "Inter".into(), size_pt: 24.0, ..Default::default() };
    for rotate_roman in [false, true] {
        let style = CharStyle { rotate_roman, ..base.clone() };
        for (kind, typed) in [(ListKind::Numbered, "1. a\n2. b"), (ListKind::Lettered, "a) x\nb) y"), (ListKind::Bullet('*'), "* x\n* y")] {
            let text = if kind == ListKind::Numbered { "a\nb" } else { "x\ny" };
            let vertical = |l: TextLayer| TextLayer { orientation: Orientation::Vertical, ..styled(l, style.clone()) };
            let list = engine.layout(&vertical(listed(text, &[Some(kind); 2])), 72.0);
            let plain = engine.layout(&vertical(point(typed)), 72.0);
            let drawn = |l: &TextLayout| l.glyphs.iter().map(|g| (g.id, g.orient)).collect::<Vec<_>>();
            assert_eq!(drawn(&list), drawn(&plain), "{typed:?} (rotate roman {rotate_roman}): the markers are set like the typed glyphs");
            for (a, b) in list.glyphs.iter().zip(&plain.glyphs) {
                assert!((a.x - b.x).abs() < 0.01 && (a.y - b.y).abs() < 0.01, "{typed:?}: a glyph at {:?}, typed at {:?}", (a.x, a.y), (b.x, b.y));
            }
        }
    }
}

/// Metrics kerning sets a full-width marker on its proportional width, as it sets the same character typed.
#[test]
fn a_full_width_marker_takes_proportional_metrics_like_the_typed_character() {
    use photocraft_doc::text::{CharStyle, Kerning};
    if !crate::CRAFT_FONTS.iter().any(|f| f.family == "Shippori Mincho") {
        eprintln!("skipping: built without craft-fonts (set CRAFT_FONTS_DIR to a craft-fonts checkout)");
        return;
    }
    let mut engine = TextEngine::new();
    let base = CharStyle { font_family: "Shippori Mincho".into(), size_pt: 100.0, ..Default::default() };
    for kerning in [Kerning::Metrics, Kerning::Off] {
        let style = CharStyle { kerning, ..base.clone() };
        let list = engine.layout(&styled(listed("\u{30ab}", &[Some(ListKind::Bullet('\u{3001}'))]), style.clone()), 72.0);
        let plain = engine.layout(&styled(point("\u{3001} \u{30ab}"), style), 72.0);
        let xs = |l: &TextLayout| l.glyphs.iter().map(|g| g.x).collect::<Vec<_>>();
        let (ours, typed) = (xs(&list), xs(&plain));
        assert_eq!(ours.len(), typed.len(), "{kerning:?}");
        assert!(ours.iter().zip(&typed).all(|(a, b)| (a - b).abs() < 0.01), "{kerning:?}: glyphs at {ours:?}, typed at {typed:?}");
    }
}
