//! The wrapped lines of a list item hang under its text (#31460).

use photocraft_doc::TextLayer;
use photocraft_doc::text::{CharStyle, ListStyle, Numbering, ParagraphRun, ParagraphStyle, TextAlign, TextDirection, TextRun, TextShape};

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
        // The marker (after the direction mark) still starts before the text, which stays in the box.
        let marker: Vec<f32> = item.glyphs.iter().zip(&item.glyph_ranges).filter(|(_, r)| r.is_empty() && r.start == 0).map(|(g, _)| g.x).collect();
        assert!(marker.len() > 1 && marker.iter().all(|&x| x < starts[0]), "{name}: {marker:?}");
        assert!(item.lines.iter().all(|l| l.x1 <= 300.5), "{name}: {:?}", item.lines);
        // The paragraph that is no item stays where it is without the list.
        assert_eq!(line_starts(&item, 1), line_starts(&e.layout(&with(None), 72.0), 1), "{name}");
    }
}

#[test]
fn whole_pixel_lines_that_outgrow_their_width_keep_the_marker_width() {
    let mut e = TextEngine::new();
    let list = Some(ListStyle::default());
    // Rounding every character's spacing makes some lines wider than their room, which are then
    // rounded by pen position: over many widths, all the item's lines must still start together.
    for width in 200..400 {
        for tenths in 0..10 {
            let size = 11.0 + (width % 7) as f32 * 1.3;
            let mut t = TextLayer {
                fractional_widths: false,
                ..layer(list.clone(), CharStyle { size_pt: size, tracking: (tenths * 7) as f32, ..CharStyle::default() })
            };
            t.runs[0].style.size_pt = size;
            t.paragraphs[0].style.start_indent_pt = 36.3;
            t.paragraphs[0].style.first_line_indent_pt = -36.3;
            t.shape = TextShape::Box { x: 0.0, y: 0.0, width: width as f32 + tenths as f32 / 10.0, height: 800.0 };
            let starts = line_starts(&e.layout(&t, 72.0), 0);
            assert!(starts.iter().all(|x| (x - 36.3).abs() < 0.01), "{width}.{tenths}: {starts:?}");
        }
    }
}

#[test]
fn the_distance_grows_with_the_type_and_holds_at_mixed_scales() {
    let mut e = TextEngine::new();
    let mut t = layer(Some(ListStyle::default()), CharStyle::default());
    let starts = line_starts(&e.layout(&t, 72.0), 0);
    t.shape = TextShape::Box { x: 0.0, y: 0.0, width: 600.0, height: 800.0 };
    t.runs[0].style.size_pt *= 2.0;
    let twice = line_starts(&e.layout(&t, 72.0), 0);
    assert!((twice[0] - 2.0 * starts[0]).abs() < 0.01, "{starts:?} {twice:?}");
    // The marker takes the first run's scale, lines break at the largest.
    let style = t.runs[0].style.clone();
    t.runs = vec![TextRun { len: 7, style: style.clone() }, TextRun { len: t.text.len() - 7, style: CharStyle { horizontal_scale: 2.0, ..style } }];
    let mixed = line_starts(&e.layout(&t, 72.0), 0);
    assert!(mixed.len() > 1 && mixed.iter().all(|x| (x - twice[0]).abs() < 0.01), "{mixed:?} {twice:?}");
}

#[test]
fn other_lists_and_own_hanging_indents_keep_their_wrapped_lines() {
    let mut e = TextEngine::new();
    let mut wrapped = |change: &dyn Fn(&mut ParagraphStyle)| {
        let mut t = layer(Some(ListStyle::default()), CharStyle::default());
        change(&mut t.paragraphs[0].style);
        line_starts(&e.layout(&t, 72.0), 0)
    };
    // Not measured in the reference application.
    for starts in [wrapped(&|p| p.align = TextAlign::JustifyLeft), wrapped(&|p| p.list = Some(ListStyle { tier: 1, ..ListStyle::default() }))] {
        assert!(starts.len() > 1 && starts[1..].iter().all(|x| x.abs() < 0.01), "{starts:?}");
    }
    // A left indent with the first line pulled back by it: the text joins the other lines there.
    let own = wrapped(&|p| (p.start_indent_pt, p.first_line_indent_pt) = (36.0, -36.0));
    assert!(own.len() > 1 && own.iter().all(|x| (x - 36.0).abs() < 0.01), "{own:?}");
    // Right-to-left text in a left-to-right item was not measured either.
    let mut t = layer(Some(ListStyle::default()), CharStyle::default());
    t.text = "שלום עולם ".repeat(12);
    t.runs[0].len = t.text.len();
    t.paragraphs.truncate(1);
    t.paragraphs[0].len = t.text.len();
    t.paragraphs[0].style.direction = TextDirection::Ltr;
    let l = e.layout(&t, 72.0);
    assert!(l.lines.len() > 1 && l.lines[1..].iter().all(|line| line.x0.abs() < 0.01), "{:?}", l.lines);
}
