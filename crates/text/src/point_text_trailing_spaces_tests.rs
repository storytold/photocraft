//! #27425: point text counts the whitespace at the end of a line when it is aligned, at its full advance with
//! horizontal scale: a right-aligned line ends its spaces at the anchor, a centred one centres the line with them, and
//! a right-to-left line, whose trailing spaces sit on its left, the same mirrored. Box text keeps hanging them.

use photocraft_doc::TextLayer;
use photocraft_doc::text::{CharStyle, Orientation, ParagraphRun, ParagraphStyle, TextAlign, TextDirection, TextRun, TextShape};

use crate::{TextEngine, TextLayout};

fn layer(text: &str, align: TextAlign, direction: TextDirection, horizontal_scale: f32, shape: TextShape) -> TextLayer {
    let style = CharStyle { font_family: "Inter".into(), size_pt: 40.0, horizontal_scale, ..Default::default() };
    TextLayer {
        text: text.into(),
        runs: vec![TextRun { len: text.len(), style }],
        paragraphs: vec![ParagraphRun { len: text.len(), style: ParagraphStyle { align, direction, ..Default::default() } }],
        shape,
        ..Default::default()
    }
}

/// The left and right ends of the inked clusters, and the advance of the spaces.
fn extent(l: &TextLayout, text: &str) -> (f32, f32, f32) {
    let (mut x0, mut x1, mut spaces) = (f32::MAX, f32::MIN, 0.0);
    for c in &l.clusters {
        if text[c.range.clone()].trim().is_empty() {
            spaces += c.advance;
        } else {
            x0 = x0.min(c.x);
            x1 = x1.max(c.x + c.advance);
        }
    }
    (x0, x1, spaces)
}

fn point(text: &str, align: TextAlign, direction: TextDirection, scale: f32) -> (f32, f32, f32) {
    let mut e = TextEngine::new();
    let l = e.layout(&layer(text, align, direction, scale, TextShape::Point), 72.0);
    extent(&l, text)
}

#[test]
fn right_aligned_point_text_ends_its_spaces_at_the_anchor() {
    for scale in [1.0, 1.5] {
        let (_, plain, _) = point("Ab", TextAlign::Right, TextDirection::Ltr, scale);
        let (_, ink, spaces) = point("Ab   ", TextAlign::Right, TextDirection::Ltr, scale);
        assert!(spaces > 10.0, "three spaces at 40 pt: {spaces}");
        assert!(plain.abs() < 0.5, "without spaces the ink ends at the anchor: {plain}");
        assert!((ink + spaces).abs() < 0.5, "at {scale}: the spaces end at the anchor (ink {ink}, spaces {spaces})");
    }
}

#[test]
fn centred_point_text_centres_the_line_with_its_spaces() {
    let (a, b, _) = point("Ab", TextAlign::Center, TextDirection::Ltr, 1.0);
    let (c, d, spaces) = point("Ab   ", TextAlign::Center, TextDirection::Ltr, 1.0);
    let (plain, with) = ((a + b) / 2.0, (c + d) / 2.0);
    assert!(plain.abs() < 0.5, "{plain}");
    assert!((with + spaces / 2.0).abs() < 0.5, "the ink moves left by half the spaces: {with}, spaces {spaces}");
}

#[test]
fn right_to_left_point_text_is_mirrored() {
    let (a, b, _) = point("Ab", TextAlign::Center, TextDirection::Rtl, 1.0);
    let (c, d, spaces) = point("Ab   ", TextAlign::Center, TextDirection::Rtl, 1.0);
    let (plain, with) = ((a + b) / 2.0, (c + d) / 2.0);
    assert!(plain.abs() < 0.5, "{plain}");
    assert!((with - spaces / 2.0).abs() < 0.5, "the spaces sit on the left, so the ink moves right: {with}, spaces {spaces}");
}

#[test]
fn box_text_keeps_hanging_its_spaces() {
    for align in [TextAlign::Right, TextAlign::Center] {
        let mut e = TextEngine::new();
        let shape = TextShape::Box { x: 500.0, y: 0.0, width: 480.0, height: 200.0 };
        let plain = extent(&e.layout(&layer("Ab", align, TextDirection::Ltr, 1.0, shape.clone()), 72.0), "Ab");
        let with = extent(&e.layout(&layer("Ab   ", align, TextDirection::Ltr, 1.0, shape), 72.0), "Ab   ");
        assert!((plain.1 - with.1).abs() < 0.5 && (plain.0 - with.0).abs() < 0.5, "{align:?}: {plain:?} vs {with:?}");
    }
}

#[test]
fn the_line_extent_stays_the_text_without_its_spaces() {
    for (align, direction) in [(TextAlign::Right, TextDirection::Ltr), (TextAlign::Center, TextDirection::Ltr), (TextAlign::Center, TextDirection::Rtl)] {
        let mut e = TextEngine::new();
        let l = e.layout(&layer("Ab   ", align, direction, 1.0, TextShape::Point), 72.0);
        let (x0, x1, _) = extent(&l, "Ab   ");
        let line = &l.lines[0];
        assert!((line.x0 - x0).abs() < 0.5 && (line.x1 - x1).abs() < 0.5, "{align:?} {direction:?}: {line:?} vs ink {x0}..{x1}");
    }
}

#[test]
fn vertical_point_text_keeps_hanging_its_spaces() {
    for align in [TextAlign::Right, TextAlign::Center] {
        let mut e = TextEngine::new();
        let vertical = |text: &str| TextLayer { orientation: Orientation::Vertical, ..layer(text, align, TextDirection::Ltr, 1.0, TextShape::Point) };
        let plain = e.layout(&vertical("Ab"), 72.0);
        let with = e.layout(&vertical("Ab   "), 72.0);
        let ink = |l: &TextLayout| l.glyphs.iter().take(2).map(|g| (g.x, g.y)).collect::<Vec<_>>();
        assert_eq!(ink(&plain), ink(&with), "{align:?}");
    }
}
