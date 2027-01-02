//! Right-to-left paragraphs of box text with Left alignment are set from the right edge (#31461).

use photocraft_doc::TextLayer;
use photocraft_doc::text::{CharStyle, ListStyle, Numbering, Orientation, ParagraphRun, ParagraphStyle, TextDirection, TextRun, TextShape};
use photocraft_doc::vector::{Path, Subpath};

use crate::{TextEngine, TextLayout};

const WIDTH: f32 = 200.0;
const SIZE: f32 = 20.0;
const TEXT: &str = "aa bb cc dd ee ff gg hh ii jj kk ll\nmm";

fn boxed() -> TextShape {
    TextShape::Box { x: 0.0, y: 0.0, width: WIDTH, height: 400.0 }
}

/// Two paragraphs, the first one wrapping, with the default Left alignment and a hanging indent
/// (the size) for the list number.
fn layer(direction: TextDirection, list: Option<ListStyle>, shape: TextShape) -> TextLayer {
    let first = TEXT.find('\n').map_or(TEXT.len(), |i| i + 1);
    let style = ParagraphStyle { direction, list, start_indent_pt: SIZE, first_line_indent_pt: -SIZE, ..Default::default() };
    TextLayer {
        text: TEXT.into(),
        runs: vec![TextRun { len: TEXT.len(), style: CharStyle { font_family: "Inter".into(), size_pt: SIZE, ..Default::default() } }],
        paragraphs: vec![ParagraphRun { len: first, style: style.clone() }, ParagraphRun { len: TEXT.len() - first, style }],
        shape,
        ..Default::default()
    }
}

/// The glyphs (id, x) at the start of paragraph `p` that are not of the text: list marker and direction mark.
fn lead(l: &TextLayout, p: usize) -> Vec<(u32, f32)> {
    let at = l.lines.iter().find(|ln| ln.paragraph == p).map_or(0, |ln| ln.range.start);
    l.glyphs.iter().zip(&l.glyph_ranges).filter(|(_, r)| r.is_empty() && r.start == at).map(|(g, _)| (g.id, g.x)).collect()
}

#[test]
fn left_aligned_right_to_left_lines_and_list_numbers_stand_at_the_right_edge() {
    let mut e = TextEngine::new();
    let edge = f64::from(WIDTH);
    let area = TextShape::Area { path: Path::new(vec![Subpath::polygon(&[(0.0, 0.0), (edge, 0.0), (edge, 400.0), (0.0, 400.0)])]) };
    for (shape, is_box) in [(boxed(), true), (area, false)] {
        let list = Some(ListStyle::numbered(Numbering::Decimal, "."));
        let rtl = e.layout(&layer(TextDirection::Rtl, list.clone(), shape.clone()), 72.0);
        let ltr = e.layout(&layer(TextDirection::Ltr, list, shape.clone()), 72.0);
        assert!(rtl.lines.len() >= 3, "the first paragraph wraps: {:?}", rtl.lines);
        for (l, right_to_left) in [(&rtl, true), (&ltr, false)] {
            for (i, ln) in l.lines.iter().enumerate() {
                // A paragraph's first line hangs out of the start indent, up to the edge.
                let first = i == 0 || l.lines[i - 1].paragraph != ln.paragraph;
                // #31460: a one-digit numbered LTR box item hangs its wrapped lines at the
                // measured 34 px at 18 px, scaled to the font size; RTL and area keep SIZE.
                let inset = if first {
                    0.0
                } else if !right_to_left && is_box {
                    34.0 / 18.0 * SIZE
                } else {
                    SIZE
                };
                let gap = if right_to_left { WIDTH - ln.x1 } else { ln.x0 };
                assert!((gap - inset).abs() < 0.05, "right to left {right_to_left}, line {i}: {ln:?}");
            }
        }
        // The direction mark draws nothing: leave its glyph out.
        let mark = lead(&e.layout(&layer(TextDirection::Rtl, None, shape), 72.0), 0);
        for p in 0..2 {
            let number = lead(&rtl, p).into_iter().filter(|(id, _)| mark.iter().all(|(m, _)| m != id)).map(|(_, x)| x).fold(f32::MIN, f32::max);
            assert!(number > WIDTH - SIZE && number < WIDTH, "the number of paragraph {p} is at {number}");
        }
    }
    // An unnumbered LTR box item keeps the paragraph's own SIZE hanging indent.
    let unnumbered = e.layout(&layer(TextDirection::Ltr, None, boxed()), 72.0);
    for (i, ln) in unnumbered.lines.iter().enumerate() {
        let first = i == 0 || unnumbered.lines[i - 1].paragraph != ln.paragraph;
        let inset = if first { 0.0 } else { SIZE };
        assert!((ln.x0 - inset).abs() < 0.05, "unnumbered LTR box line {i}: {ln:?}");
    }
    // Vertical type keeps its start edge: this direction was not measured there.
    let vertical = TextLayer { orientation: Orientation::Vertical, ..layer(TextDirection::Rtl, None, boxed()) };
    let l = e.layout(&vertical, 72.0);
    assert!(l.lines.last().is_some_and(|ln| ln.x1 < WIDTH), "{:?}", l.lines);
}

#[test]
fn right_aligned_right_to_left_box_lines_start_at_the_left_edge_in_by_the_end_indent() {
    let mut e = TextEngine::new();
    for (start, end) in [(0.0f32, 0.0f32), (40.0, 0.0), (0.0, 40.0)] {
        let mut l = layer(TextDirection::Rtl, None, boxed());
        for run in &mut l.paragraphs {
            run.style.align = photocraft_doc::text::TextAlign::Right;
            run.style.start_indent_pt = start;
            run.style.end_indent_pt = end;
            run.style.first_line_indent_pt = 0.0;
        }
        let layout = e.layout(&l, 72.0);
        assert!(!layout.lines.is_empty());
        for ln in &layout.lines {
            assert!((ln.x0 - end).abs() < 0.05, "start {start} end {end}: {ln:?}");
        }
        assert_eq!(l.paragraphs[0].style.align, photocraft_doc::text::TextAlign::Right);
    }
    // A first-line indent shifts the first line by -first_line_indent, as point text does.
    let mut l = layer(TextDirection::Rtl, None, boxed());
    for run in &mut l.paragraphs {
        run.style.align = photocraft_doc::text::TextAlign::Right;
        run.style.start_indent_pt = 0.0;
        run.style.end_indent_pt = 0.0;
        run.style.first_line_indent_pt = 20.0;
    }
    let layout = e.layout(&l, 72.0);
    for (i, ln) in layout.lines.iter().enumerate() {
        let first = i == 0 || layout.lines[i - 1].paragraph != ln.paragraph;
        let expected = if first { -20.0 } else { 0.0 };
        assert!((ln.x0 - expected).abs() < 0.05, "line {i} first={first}: {ln:?}");
    }
}
