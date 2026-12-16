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
