//! #31472: Roman hanging punctuation. The expected places are the reference application's,
//! measured in box text at both edges.

use photocraft_doc::TextLayer;
use photocraft_doc::text::{CharStyle, Orientation, ParagraphRun, ParagraphStyle, TextAlign, TextRun, TextShape};

use crate::{ClusterInfo, TextEngine, TextLayout};

const SIDE: f32 = 1000.0;

fn layer(text: &str, width: f32, align: TextAlign, hanging_punctuation: bool) -> TextLayer {
    let style = ParagraphStyle { align, hanging_punctuation, ..Default::default() };
    TextLayer {
        text: text.into(),
        font_family: "Inter".into(),
        size_pt: 40.0,
        paragraphs: vec![ParagraphRun { len: text.len(), style }],
        shape: TextShape::Box { x: 0.0, y: 0.0, width, height: SIDE },
        ..Default::default()
    }
}

fn lay(e: &mut TextEngine, text: &str, width: f32, align: TextAlign, hanging: bool) -> TextLayout {
    e.layout(&layer(text, width, align, hanging), 72.0)
}

fn end(c: &ClusterInfo) -> f32 {
    c.x + c.advance
}

/// The text of each line, without the spaces it wraps at.
fn lines<'a>(text: &'a str, l: &TextLayout) -> Vec<&'a str> {
    l.lines.iter().map(|line| text[line.range.clone()].trim_end()).collect()
}

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 0.05
}

#[test]
fn the_outermost_mark_hangs_by_its_share_at_either_edge() {
    let mut e = TextEngine::new();
    for (mark, share) in [(".", 1.0), ("\u{201D}", 1.0), (":", 0.5), ("\u{2014}", 0.5), ("!", 0.0), (")", 0.0), ("\u{FF0C}", 0.0)] {
        // Right edge: the mark stands `share` of its advance outside the box.
        let l = lay(&mut e, &format!("nn{mark}"), SIDE, TextAlign::Right, true);
        let c = l.clusters.last().unwrap();
        assert!(near(end(c) - SIDE, c.advance * share), "{mark:?} ends at {}, {} wide", end(c), c.advance);
        // Left edge.
        let l = lay(&mut e, &format!("{mark}nn"), SIDE, TextAlign::Left, true);
        let c = &l.clusters[0];
        assert!(near(-c.x, c.advance * share), "{mark:?} starts at {}, {} wide", c.x, c.advance);
        assert!(near(l.lines[0].x0, c.x), "the line covers its mark");
    }
    // Only the last of several, along the column in vertical type too; a point line keeps its marks in.
    let mut vertical = layer("nn..", SIDE, TextAlign::Right, true);
    vertical.orientation = Orientation::Vertical;
    for t in [layer("nn..", SIDE, TextAlign::Right, true), vertical] {
        let l = e.layout(&t, 72.0);
        assert!(near(l.clusters.last().unwrap().x, SIDE), "{:?}", l.clusters);
    }
    let point = TextLayer { shape: TextShape::Point, ..layer("nn.", SIDE, TextAlign::Right, true) };
    assert!(near(end(e.layout(&point, 72.0).clusters.last().unwrap()), 0.0));
}

#[test]
fn a_hanging_mark_takes_no_room_when_lines_are_broken() {
    let mut e = TextEngine::new();
    let mut width = |text: &str| lay(&mut e, text, SIDE, TextAlign::Left, false).lines[0].x1;
    // Room for the letters and half a period.
    let room = width("nn nn") + width(".") / 2.0;
    let half = width("nn nn") + width(":") / 2.0 + 0.5;
    for (text, room, off, on) in [
        ("nn nn. nn", room, &["nn", "nn.", "nn"][..], &["nn nn.", "nn"][..]),
        (".nn nn nn", room, &[".nn", "nn nn"], &[".nn nn", "nn"]),
        (".nn nn. nn", room, &[".nn", "nn.", "nn"], &[".nn nn.", "nn"]),
        // Half a colon still needs room, and only one period of two hangs.
        ("nn nn: nn", half, &["nn", "nn:", "nn"], &["nn nn:", "nn"]),
        ("nn nn: nn", half - 1.0, &["nn", "nn:", "nn"], &["nn", "nn:", "nn"]),
        ("nn nn.. nn", room, &["nn", "nn..", "nn"], &["nn", "nn..", "nn"]),
        // A forced break after the mark starts the next line's count anew.
        ("nn nn.\u{3}nn nn. nn", room, &["nn", "nn.", "nn", "nn.", "nn"], &["nn nn.", "nn nn.", "nn"]),
    ] {
        for (hanging, want) in [(false, off), (true, on)] {
            assert_eq!(lines(text, &lay(&mut e, text, room, TextAlign::Left, hanging)), want, "{text:?} hanging {hanging}");
        }
    }
    // A word broken because it is wider than the box keeps its first mark inside.
    let l = lay(&mut e, ".nnnnnnnnnnnn", room, TextAlign::Left, true);
    assert!(l.lines.len() > 1 && near(l.clusters[0].x, 0.0), "{:?}", l.lines);
}

#[test]
fn justified_letters_fill_the_box_between_the_hanging_marks() {
    let mut e = TextEngine::new();
    let text = "\u{201C}nn nn nn. nnnnnnnn";
    let natural = lay(&mut e, "nn nn nn", SIDE, TextAlign::Left, false).lines[0].x1;
    let room = natural + 20.0;
    for (align, scale) in [(TextAlign::JustifyLeft, 1.0), (TextAlign::JustifyAll, 1.0), (TextAlign::JustifyLeft, 0.8)] {
        let mut t = layer(text, room, align, true);
        if align == TextAlign::JustifyAll {
            // The last line is filled too.
            t.text = "\u{201C}nn nn nn.".into();
            t.paragraphs[0].len = t.text.len();
        }
        let style = CharStyle { font_family: "Inter".into(), size_pt: 40.0, horizontal_scale: scale, ..Default::default() };
        t.runs = vec![TextRun { len: t.text.len(), style }];
        let l = e.layout(&t, 72.0);
        let first: Vec<_> = l.clusters.iter().filter(|c| c.line == 0 && !t.text[c.range.clone()].trim().is_empty()).collect();
        let (open, stop) = (first[0], first[first.len() - 1]);
        assert_eq!(&t.text[stop.range.clone()], ".", "{align:?} {scale}: {:?}", l.lines);
        assert!(near(end(open), 0.0) && near(stop.x, room), "{align:?} {scale}: {} to {}, box {room}", end(open), stop.x);
    }
}

#[test]
fn a_psd_keeps_the_setting() {
    let text = "One.\rTwo.";
    let mut t = layer(text, SIDE, TextAlign::Left, true);
    t.paragraphs[0].len = 5;
    t.paragraphs.push(ParagraphRun { len: 4, style: ParagraphStyle::default() });
    let back = crate::psd::text_layer_from_tysh(&crate::psd::build_tysh(&t, 72.0, None).unwrap(), 72.0).unwrap();
    assert_eq!(back.paragraphs.iter().map(|p| p.style.hanging_punctuation).collect::<Vec<_>>(), [true, false]);
}
