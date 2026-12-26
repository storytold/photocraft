//! Right-to-left paragraphs of box text with Left alignment are set from the right edge (#31461).

use photocraft_doc::TextLayer;
use photocraft_doc::text::{CharStyle, ListStyle, Numbering, ParagraphRun, ParagraphStyle, TextDirection, TextRun, TextShape};

use crate::{TextEngine, TextLayout};

const WIDTH: f32 = 200.0;

/// Two numbered paragraphs in a box, the first one wrapping, with the default Left alignment.
fn numbered_box(direction: TextDirection) -> TextLayer {
    let text = "aa bb cc dd ee ff gg hh ii jj kk ll\nmm";
    let first = text.find('\n').map_or(text.len(), |i| i + 1);
    let style = ParagraphStyle { direction, list: Some(ListStyle::numbered(Numbering::Decimal, ".")), ..Default::default() };
    TextLayer {
        text: text.into(),
        runs: vec![TextRun { len: text.len(), style: CharStyle { font_family: "Inter".into(), size_pt: 20.0, ..Default::default() } }],
        paragraphs: vec![ParagraphRun { len: first, style: style.clone() }, ParagraphRun { len: text.len() - first, style }],
        shape: TextShape::Box { x: 0.0, y: 0.0, width: WIDTH, height: 400.0 },
        ..Default::default()
    }
}

/// The x of the glyphs of each paragraph's list marker, which have no text of their own.
fn markers(l: &TextLayout) -> [Vec<f32>; 2] {
    let second = l.lines.last().map_or(0, |ln| ln.range.start);
    [0, second].map(|at| l.glyphs.iter().zip(&l.glyph_ranges).filter(|(_, r)| r.is_empty() && r.start == at).map(|(g, _)| g.x).collect())
}

#[test]
fn left_aligned_right_to_left_box_lines_and_list_numbers_stand_at_the_right_edge() {
    let mut e = TextEngine::new();
    let rtl = e.layout(&numbered_box(TextDirection::Rtl), 72.0);
    assert!(rtl.lines.len() >= 3, "the first paragraph wraps: {:?}", rtl.lines);
    for ln in &rtl.lines {
        assert!((ln.x1 - WIDTH).abs() < 0.05 && ln.x0 > 1.0, "{ln:?}");
    }
    let right = |xs: &[f32]| xs.iter().copied().fold(f32::MIN, f32::max);
    let [one, two] = markers(&rtl);
    assert!(!one.is_empty() && !two.is_empty());
    assert!((right(&one) - right(&two)).abs() < 0.05, "the numbers line up: {one:?} {two:?}");
    // The number is right of all the text of its line.
    let text_right = rtl.clusters.iter().filter(|c| c.line == 0).map(|c| c.x + c.advance).fold(f32::MIN, f32::max);
    assert!(right(&one) >= text_right - 0.05, "number {one:?}, text ends at {text_right}");
    // Left to right, the same paragraphs start at the left edge.
    let ltr = e.layout(&numbered_box(TextDirection::Ltr), 72.0);
    assert!(ltr.lines.iter().all(|ln| ln.x0.abs() < 0.05), "{:?}", ltr.lines);
}
