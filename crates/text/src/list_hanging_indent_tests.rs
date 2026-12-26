//! The wrapped lines of a list item hang under its text (#31460).

use photocraft_doc::TextLayer;
use photocraft_doc::text::{CharStyle, ListStyle, Numbering, ParagraphRun, ParagraphStyle, TextRun, TextShape};

use crate::{TextEngine, TextLayout};

const ITEM: &str = "Wrapped lines of a list item start under the text of its first line, not under its marker.";

/// Two paragraphs of 18 px box text, the first in `list`.
fn layer(list: Option<ListStyle>, char_style: CharStyle) -> TextLayer {
    let text = format!("{ITEM}\n{ITEM}");
    let paragraph = |len, list| ParagraphRun { len, style: ParagraphStyle { list, ..Default::default() } };
    TextLayer {
        runs: vec![TextRun { len: text.len(), style: CharStyle { font_family: "Inter".into(), size_pt: 18.0, ..char_style } }],
        paragraphs: vec![paragraph(ITEM.len() + 1, list), paragraph(ITEM.len(), None)],
        shape: TextShape::Box { x: 0.0, y: 0.0, width: 300.0, height: 400.0 },
        text,
        ..Default::default()
    }
}

/// Where the caret stands at the start of each line of paragraph `paragraph`.
fn line_starts(l: &TextLayout, paragraph: usize) -> Vec<f32> {
    let starts = l.lines.iter().enumerate().filter(|(_, line)| line.paragraph == paragraph);
    starts.filter_map(|(i, _)| l.clusters.iter().filter(|c| c.line == i).map(|c| c.x).reduce(f32::min)).collect()
}

#[test]
fn wrapped_lines_of_a_list_item_start_under_its_text() {
    let mut e = TextEngine::new();
    let plain = CharStyle::default;
    let bullet = || Some(ListStyle::default());
    let number = |start| Some(ListStyle { start, ..ListStyle::numbered(Numbering::Decimal, ".") });
    // The measured distances, where there is one. A long number needs more room than that, and
    // horizontal scale and whole-pixel spacing change the marker's own width.
    let cases = [
        ("bullet", bullet(), plain(), true, Some(24.0)),
        ("number", number(1), plain(), true, Some(34.0)),
        ("long number", number(12345), plain(), true, None),
        ("scaled", number(12345), CharStyle { horizontal_scale: 1.5, ..plain() }, true, None),
        ("whole pixels", number(12345), plain(), false, None),
    ];
    for (name, list, style, fractional_widths, measured) in cases {
        let with = |list| TextLayer { fractional_widths, ..layer(list, style.clone()) };
        let item = e.layout(&with(list), 72.0);
        let starts = line_starts(&item, 0);
        assert!(starts.len() > 1, "{name}: the item wraps");
        assert!(starts.iter().all(|x| (x - starts[0]).abs() < 0.01), "{name}: {starts:?}");
        assert!(measured.is_none_or(|x: f32| (starts[0] - x).abs() < 1.0), "{name}: {starts:?}");
        // The marker still ends before the text, which stays inside the box.
        let marker = item.glyphs.iter().zip(&item.glyph_ranges).filter(|(_, r)| r.is_empty() && r.start == 0);
        assert!(marker.map(|(g, _)| g.x).all(|x| x < starts[0]), "{name}");
        assert!(item.lines.iter().all(|l| l.x1 <= 300.5), "{name}: {:?}", item.lines);
        // The paragraph that is no item stays where it is without the list.
        assert_eq!(line_starts(&item, 1), line_starts(&e.layout(&with(None), 72.0), 1), "{name}");
    }
}
