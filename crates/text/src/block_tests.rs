//! Dynamic Text, Block layout: every line spans the box, whatever its text.

use photocraft_doc::TextLayer;
use photocraft_doc::text::{
    CharStyle, DynamicLayout, DynamicText, FontBaseline, Orientation, ParagraphRun, ParagraphStyle, TextAlign, TextDirection, TextRun, TextShape,
};
use photocraft_doc::vector::{Knot, Path, Subpath};

use crate::{LineInfo, TextEngine, TextLayout};

/// The paragraphs measured on the reference application, in a box of `width` × `height`.
const LINES: &str = "Dynamic text fits\rinto any box\rnow";
const PROSE: &str = "the quick brown fox jumps over the lazy dog while five wizards box quietly";

fn block(text: &str, width: f32, height: f32) -> TextLayer {
    let style = CharStyle { font_family: "Inter".into(), size_pt: 24.0, ..Default::default() };
    TextLayer {
        text: text.into(),
        runs: vec![TextRun { len: text.len(), style }],
        shape: TextShape::Box { x: 20.0, y: 10.0, width, height },
        dynamic: Some(DynamicText::new(DynamicLayout::Block)),
        ..Default::default()
    }
}

fn aligned(mut t: TextLayer, style: ParagraphStyle) -> TextLayer {
    t.paragraphs = vec![ParagraphRun { len: t.text.len(), style }];
    t
}

fn spans(line: &LineInfo, x0: f32, x1: f32) -> bool {
    (line.x0 - x0).abs() < 0.5 && (line.x1 - x1).abs() < 0.5
}

/// The type size of the largest glyph on each line (px).
fn sizes(l: &TextLayout) -> Vec<f32> {
    let glyphs = || l.glyphs.iter().zip(&l.glyph_ranges);
    let size = |line: &LineInfo| glyphs().filter(|(_, r)| line.range.contains(&r.start)).map(|(g, _)| l.faces[g.face as usize].size_px).fold(0.0, f32::max);
    l.lines.iter().map(size).collect()
}

fn lines<'a>(l: &TextLayout, text: &'a str) -> Vec<&'a str> {
    l.lines.iter().map(|i| &text[i.range.clone()]).collect()
}

#[test]
fn every_line_spans_the_box_at_a_size_of_its_own() {
    let t = block(LINES, 300.0, 300.0);
    let l = TextEngine::new().layout(&t, 72.0);
    assert_eq!(lines(&l, LINES), ["Dynamic text fits", "into any box", "now"]);
    assert!(l.lines.iter().all(|i| spans(i, 20.0, 320.0)), "{:?}", l.lines);
    let s = sizes(&l);
    assert!(s[0] < s[1] && s[1] < s[2], "the fewer letters, the larger: {s:?}");
    assert!(l.lines[0].baseline > 10.0 && l.lines.windows(2).all(|w| w[1].baseline > w[0].baseline));
    // The glyphs are the line's, not only its numbers.
    let right = l.glyphs.iter().zip(&l.glyph_ranges).filter(|(_, r)| r.start < 17).map(|(g, _)| g.x).fold(0.0, f32::max);
    assert!(right > 290.0 && right < 320.0, "{right}");
}

/// The reference application makes the whole block smaller, all lines equally wide, instead of
/// hiding what does not fit.
#[test]
fn text_taller_than_the_box_shrinks_as_a_whole() {
    let mut e = TextEngine::new();
    for align in [TextAlign::Left, TextAlign::Center, TextAlign::Right] {
        let t = aligned(block(LINES, 300.0, 120.0), ParagraphStyle { align, space_after_pt: 10.0, ..Default::default() });
        let l = e.layout(&t, 72.0);
        assert!(!l.overflows(LINES));
        let (x0, x1) = (l.lines[0].x0, l.lines[0].x1);
        assert!(x1 - x0 < 250.0 && l.lines.iter().all(|i| spans(i, x0, x1)), "{:?}", l.lines);
        assert!(l.lines[2].baseline <= 130.5 && l.lines[2].baseline > 100.0, "the block fills the box's height: {:?}", l.lines[2]);
        match align {
            TextAlign::Center => assert!((x0 - 20.0 - (320.0 - x1)).abs() < 1.0, "{x0} {x1}"),
            TextAlign::Right => assert!((x1 - 320.0).abs() < 0.5, "{x1}"),
            _ => assert!((x0 - 20.0).abs() < 0.5, "{x0}"),
        }
    }
}

#[test]
fn spacing_changes_how_tall_the_block_is() {
    let mut e = TextEngine::new();
    let t = block(LINES, 300.0, 120.0);
    let normal = DynamicText::new(DynamicLayout::Block);
    let mut tall = |line_spacing: f32, word_spacing: f32| e.block_extent(&t, DynamicText { line_spacing, word_spacing, ..normal }, 72.0).unwrap();
    let base = tall(0.25, 1.0);
    assert!(tall(0.0, 1.0) < base && base < tall(1.0, 1.0));
    assert!(tall(0.25, 3.0) < base && base < tall(0.25, 0.0), "wider words leave less room to grow");
    // Measured on the reference application: the 0 % block is 0.88 and the 100 % block 1.37 of it.
    assert!((tall(0.0, 1.0) / base - 0.88).abs() < 0.04 && (tall(1.0, 1.0) / base - 1.37).abs() < 0.08);

    // A box as tall as the block says holds it at full width with the same lines.
    for (line_spacing, word_spacing) in [(0.0, 1.0), (1.0, 1.0), (0.25, 3.0), (0.25, 0.0)] {
        let dynamic = DynamicText { line_spacing, word_spacing, ..normal };
        for text in [LINES, PROSE] {
            let before = block(text, 300.0, 120.0);
            let height = e.block_extent(&before, dynamic, 72.0).unwrap();
            let l = e.layout(&TextLayer { dynamic: Some(dynamic), ..block(text, 300.0, height) }, 72.0);
            assert!(l.lines.iter().all(|i| spans(i, 20.0, 320.0)), "{dynamic:?} {:?}", l.lines);
            assert_eq!(lines(&l, text), lines(&e.layout(&before, 72.0), text), "{dynamic:?}");
        }
    }
}

#[test]
fn word_spacing_moves_the_words_and_keeps_the_letters_together() {
    let mut e = TextEngine::new();
    let gap = |l: &TextLayout| {
        let c = |i: usize| l.clusters.iter().find(|c| c.range.start == i).unwrap();
        // "into any": the width of the space against the letter before it.
        assert!((c(4).x - c(3).x - c(3).advance).abs() < 0.5 && (c(5).x - c(4).x - c(4).advance).abs() < 0.5);
        c(4).advance / c(3).advance
    };
    let mut at = |word_spacing: f32, orientation: Orientation| {
        let dynamic = Some(DynamicText { word_spacing, ..DynamicText::new(DynamicLayout::Block) });
        // Too shallow for a second line or column.
        let (w, h) = if orientation == Orientation::Vertical { (110.0, 300.0) } else { (300.0, 110.0) };
        let l = e.layout(&TextLayer { dynamic, orientation, ..block("into any", w, h) }, 72.0);
        assert_eq!(l.lines.len(), 1);
        (gap(&l), l)
    };
    for orientation in [Orientation::Horizontal, Orientation::Vertical] {
        let (narrow, normal, wide) = (at(0.0, orientation).0, at(1.0, orientation).0, at(3.0, orientation).0);
        assert!(narrow < 0.01 && (wide / normal - 3.0).abs() < 0.1, "{narrow} {normal} {wide}");
    }
    let l = at(3.0, Orientation::Horizontal).1;
    let glyph = |i: usize| l.glyphs[l.glyph_ranges.iter().position(|r| r.start == i).unwrap()].x;
    let cluster = |i: usize| l.clusters.iter().find(|c| c.range.start == i).unwrap().x;
    assert!((glyph(5) - cluster(5)).abs() < 1.0, "the glyph stands where its caret is: {} {}", glyph(5), cluster(5));
}

#[test]
fn prose_breaks_into_more_lines_in_a_taller_box() {
    let mut e = TextEngine::new();
    let count = |e: &mut TextEngine, w: f32, h: f32| {
        let l = e.layout(&block(PROSE, w, h), 72.0);
        assert!(l.lines.iter().all(|i| i.baseline <= 10.0 + h + 0.5));
        assert_eq!(l.lines.iter().map(|i| i.range.len()).sum::<usize>(), PROSE.len(), "every word is on a line");
        l.lines.len()
    };
    let (flat, square, tall) = (count(&mut e, 400.0, 60.0), count(&mut e, 300.0, 300.0), count(&mut e, 150.0, 600.0));
    assert!(flat < square && square < tall, "{flat} {square} {tall}");
}

/// The line limit counts the lines the Block layout makes, not only the breaks in the text.
#[test]
fn a_narrow_tall_box_makes_no_more_lines_than_the_limit() {
    let text = "ab ".repeat(3000);
    let l = TextEngine::new().layout(&block(&text, 40.0, 1.0e6), 72.0);
    assert!(l.lines.len() <= 1024, "{}", l.lines.len());
    assert_eq!(l.lines.iter().map(|i| i.range.len()).sum::<usize>(), text.len(), "every word is on a line");
}

/// A paragraph of more words than a line takes used to leave its last word alone on a line, as
/// large as the box is wide.
#[test]
fn a_long_paragraph_leaves_no_giant_last_word() {
    let mut e = TextEngine::new();
    for words in [65, 129, 1500] {
        let text = vec!["word"; words].join(" ");
        let l = e.layout(&block(&text, 600.0, 120.0), 72.0);
        assert!(!l.overflows(&text) && l.lines.iter().all(|i| i.baseline <= 130.5));
        let s = sizes(&l);
        let (small, large) = s.iter().fold((f32::MAX, 0.0f32), |(a, b), v| (a.min(*v), b.max(*v)));
        assert!(words > 1024 || large < 4.0 * small, "{words}: {s:?}");
    }
}

#[test]
fn an_empty_line_keeps_the_size_of_its_own_type() {
    let mut e = TextEngine::new();
    for text in ["Now\u{3}", "Now\r", "Now\r\rthen"] {
        let l = e.layout(&block(text, 300.0, 900.0), 72.0);
        let empty = l.lines.iter().find(|i| i.range.is_empty()).unwrap();
        assert!(spans(&l.lines[0], 20.0, 320.0));
        assert!(empty.ascent + empty.descent < 0.5 * (l.lines[0].ascent + l.lines[0].descent), "{text:?}: {:?}", l.lines);
        assert!((empty.x0 - 20.0).abs() < 0.5);
        // The caret after the break stands on it.
        assert_eq!(l.caret(empty.range.start).2, empty.baseline + empty.descent, "{text:?}");
    }
}

#[test]
fn indents_and_first_line_are_left_free() {
    let t =
        aligned(block(PROSE, 300.0, 400.0), ParagraphStyle { start_indent_pt: 30.0, end_indent_pt: 20.0, first_line_indent_pt: 15.0, ..Default::default() });
    let l = TextEngine::new().layout(&t, 72.0);
    assert!(l.lines.len() > 1 && spans(&l.lines[0], 65.0, 300.0), "{:?}", l.lines);
    assert!(l.lines[1..].iter().all(|i| spans(i, 50.0, 300.0)), "{:?}", l.lines);
}

#[test]
fn a_shape_is_filled_as_its_bounding_rectangle() {
    let knots = [(150.0, 0.0), (300.0, 150.0), (150.0, 300.0), (0.0, 150.0)].map(|(x, y)| Knot::corner(x, y)).to_vec();
    let diamond = Path::new(vec![Subpath { knots, closed: true, ..Default::default() }]);
    let t = TextLayer { shape: TextShape::Area { path: diamond }, ..block(LINES, 1.0, 1.0) };
    let l = TextEngine::new().layout(&t, 72.0);
    assert!(l.lines.len() == 3 && l.lines.iter().all(|i| spans(i, 0.0, 300.0)), "{:?}", l.lines);
}

#[test]
fn vertical_columns_span_the_height_from_the_right_edge() {
    let t = TextLayer { orientation: Orientation::Vertical, ..block("Up\rand down", 300.0, 300.0) };
    let l = TextEngine::new().layout(&t, 72.0);
    // Line space runs down the column: the box from y = 10 to 310.
    assert!(l.lines.len() == 2 && l.lines.iter().all(|i| spans(i, 10.0, 310.0)), "{:?}", l.lines);
    let b = l.bounds().unwrap();
    assert!((b[2] - 320.0).abs() < 1.0 && b[0] >= 19.5, "the first column stands at the right edge: {b:?}");
    let x = |at: usize| l.glyphs[l.glyph_ranges.iter().position(|r| r.start == at).unwrap()].x;
    assert!(x(3) < x(0), "columns advance to the left");
}

#[test]
fn right_to_left_lines_read_from_the_right() {
    let t = aligned(block("one two\rno", 300.0, 60.0), ParagraphStyle { direction: TextDirection::Rtl, align: TextAlign::JustifyLeft, ..Default::default() });
    let l = TextEngine::new().layout(&t, 72.0);
    assert!(l.lines.iter().all(|i| (i.x1 - 320.0).abs() < 0.5 && i.x0 > 21.0), "a shrunk block keeps to the right: {:?}", l.lines);
}

#[test]
fn japanese_breaks_between_characters_but_not_before_a_full_stop() {
    let text = "春夏秋冬。東西南北。";
    let l = TextEngine::new().layout(&block(text, 100.0, 400.0), 72.0);
    let lines = lines(&l, text);
    assert!(lines.len() > 2 && lines.iter().all(|s| !s.starts_with('。')), "{lines:?}");
}

#[test]
fn other_layouts_and_point_text_stay_ordinary_type() {
    let mut e = TextEngine::new();
    let plain = e.layout(&TextLayer { dynamic: None, ..block(PROSE, 300.0, 300.0) }, 72.0);
    for layout in [DynamicLayout::Circle, DynamicLayout::Arch, DynamicLayout::Bow] {
        assert_eq!(e.layout(&TextLayer { dynamic: Some(DynamicText::new(layout)), ..block(PROSE, 300.0, 300.0) }, 72.0).lines, plain.lines);
    }
    let point = TextLayer { shape: TextShape::Point, ..block(PROSE, 1.0, 1.0) };
    assert_eq!(e.layout(&point, 72.0).lines.len(), 1);
    assert!(e.block_extent(&point, DynamicText::default(), 72.0).is_none());
}

#[test]
fn hostile_layers_lay_out_finitely() {
    let mut e = TextEngine::new();
    let many = "a ".repeat(16 * 1024);
    let breaks = "\r".repeat(5000);
    let texts = ["", " ", "\r", "\u{3}\u{3}", "   \u{301}a", "a\u{a0}b", "\r\n x \r\n", many.as_str(), breaks.as_str()];
    let boxes = [(300.0, 100.0), (0.0, 0.0), (-5.0, 10.0), (f32::NAN, 10.0), (1e30, 1e30), (f32::INFINITY, 1.0), (1e-9, 1e9)];
    for text in texts {
        for (w, h) in boxes {
            for (size_pt, spacing) in [(24.0, 0.25), (f32::NAN, f32::NAN), (1e30, -0.5), (0.0, 1e30)] {
                if text.len() > 100 && (w, size_pt) != (300.0, 24.0) {
                    continue;
                }
                let mut t = block(text, w, h);
                t.runs[0].style.size_pt = size_pt;
                t.runs[0].style.baseline_shift_pt = spacing;
                t.dynamic = Some(DynamicText { line_spacing: spacing, word_spacing: spacing, ..Default::default() });
                let l = e.layout(&t, 72.0);
                let finite = l.glyphs.iter().all(|g| g.x.is_finite() && g.y.is_finite()) && l.lines.iter().all(|i| i.x0.is_finite() && i.baseline.is_finite());
                assert!(finite || !w.is_finite(), "{text:.10?} {w}x{h} {size_pt} {spacing}");
                assert!(l.lines.iter().all(|i| i.range.end <= text.len()));
            }
        }
    }
}

/// Unicode's line and paragraph separators end a line as a typed break does.
#[test]
fn a_line_separator_starts_a_fitted_line() {
    for brk in ['\u{2028}', '\u{2029}', '\u{3}'] {
        let text = format!("d{brk}dddddddd");
        let l = TextEngine::new().layout(&block(&text, 300.0, 900.0), 72.0);
        assert!(l.lines.len() == 2 && l.lines.iter().all(|i| spans(i, 20.0, 320.0)), "{brk:?}: {:?}", l.lines);
    }
}

#[test]
fn vertical_scale_makes_room_for_the_taller_letters() {
    let mut t = block("dd", 300.0, 900.0);
    let plain = TextEngine::new().layout(&t, 72.0);
    t.runs[0].style.vertical_scale = 2.0;
    let tall = TextEngine::new().layout(&t, 72.0);
    let below = |l: &TextLayout| l.lines[0].baseline - 10.0;
    assert!(below(&tall) > 1.8 * below(&plain), "{:?} {:?}", tall.lines, plain.lines);
}

#[test]
fn a_flat_box_takes_a_long_paragraph_on_one_line() {
    let text = vec!["word"; 100].join(" ");
    let l = TextEngine::new().layout(&block(&text, 2000.0, 20.0), 72.0);
    assert!(l.lines.len() == 1 && spans(&l.lines[0], 20.0, 2020.0), "{:?}", l.lines);
}

/// Each line's baseline shift is drawn at the line's own size, and its caret goes with it.
#[test]
fn the_caret_and_clicks_keep_to_the_fitted_line() {
    let mut t = block("Dynamic text fits here\rnow\rand here it does as well", 300.0, 900.0);
    t.runs[0].style.baseline_shift_pt = 4.0;
    t.dynamic = Some(DynamicText { line_spacing: 0.0, ..Default::default() });
    let l = TextEngine::new().layout(&t, 72.0);
    let start = l.lines[1].range.start;
    assert_eq!(l.caret_shift(start), l.caret_shift(start + 1));
    assert!(l.caret_shift(start) > 1.5 * l.caret_shift(start - 2));
    // At a soft wrap a pending shift has the scale of the line the caret is shown on.
    let w = TextEngine::new().layout(&block("Dynamic text fits into any box now", 300.0, 400.0), 72.0);
    let at = w.lines[1].range.start;
    let one = |offset, upstream| w.typing_shift(offset, upstream, 1.0, None, false);
    assert_eq!((one(at, true), one(at, false)), (one(at - 2, false), one(at + 1, false)));
    assert_ne!(one(at, true), one(at, false));
    // So has the rise of superscript, whose size comes from the character before the wrap.
    let mut t = block("Dynamic text fits into any box now", 300.0, 400.0);
    t.runs[0].style.baseline = FontBaseline::Superscript;
    let w = TextEngine::new().layout(&t, 72.0);
    let at = w.lines[1].range.start;
    let rise = |offset, upstream| w.typing_shift(offset, upstream, 0.0, None, false);
    assert!((rise(at, false) - rise(at + 1, false)).abs() < 0.01 && (rise(at, true) - rise(at - 2, false)).abs() < 0.01);
    assert!((rise(at, false) - rise(at, true)).abs() > 0.5, "the lines have different scales");
    // The large line's descent covers the top of the small one below it.
    let last = &l.lines[2];
    let y = last.baseline - last.ascent * 0.7;
    assert!(y < l.lines[1].baseline + l.lines[1].descent, "the lines overlap: {:?}", l.lines);
    assert!(l.hit_test_line(150.0, y) >= last.range.start);
}

#[test]
fn baseline_shift_makes_room_above_the_letters() {
    let mut t = block("d", 300.0, 900.0);
    let plain = TextEngine::new().layout(&t, 72.0);
    t.runs[0].style.baseline_shift_pt = 6.0;
    let raised = TextEngine::new().layout(&t, 72.0);
    let lower = raised.lines[0].baseline - plain.lines[0].baseline;
    assert!((lower - raised.caret_shift(1)).abs() < 0.5 && lower > 6.0, "{lower}");
    // The next typed letter would be raised as far as this one.
    assert!((raised.typing_shift(1, false, 6.0, None, false) - raised.caret_shift(1)).abs() < 0.01);
}

/// Latin letters lie on their side in a column, so their height is across it.
#[test]
fn vertical_scale_widens_a_column_of_rotated_letters() {
    let mut t = block("dd dd", 900.0, 300.0);
    t.orientation = Orientation::Vertical;
    let width = |t: &TextLayer| TextEngine::new().block_extent(t, t.dynamic.unwrap(), 72.0).unwrap();
    let plain = width(&t);
    t.runs[0].style.vertical_scale = 2.0;
    assert!(width(&t) > 1.5 * plain, "{} {plain}", width(&t));
}
