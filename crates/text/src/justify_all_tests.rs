//! #27105: the last line of a Justify All paragraph fills its box by widening its word spaces.

use photocraft_doc::TextLayer;
use photocraft_doc::text::{CharStyle, Orientation, ParagraphRun, ParagraphStyle, TextAlign, TextDirection, TextRun, TextShape};
use photocraft_doc::vector::{Path, Subpath};

use crate::{TextEngine, TextLayout};

const LENGTH: f32 = 300.0;

fn boxed(text: &str) -> TextLayer {
    let shape = TextShape::Box { x: 0.0, y: 0.0, width: LENGTH, height: LENGTH };
    TextLayer { text: text.into(), font_family: "Inter".into(), size_pt: 20.0, shape, ..Default::default() }
}

fn lay(layer: &TextLayer, align: TextAlign) -> TextLayout {
    let paragraphs = vec![ParagraphRun { len: layer.text.len(), style: ParagraphStyle { align, ..Default::default() } }];
    TextEngine::new().layout(&TextLayer { paragraphs, ..layer.clone() }, 72.0)
}

/// Where the character at each byte starts along its line.
fn starts(l: &TextLayout) -> Vec<f32> {
    l.clusters.iter().map(|c| c.x).collect()
}

#[test]
fn the_last_line_fills_its_box_and_keeps_the_letters_of_each_word_together() {
    let text = "Nova blue sky";
    let words = [0..4, 5..9, 10..13];
    let plain = boxed(text);
    let vertical = TextLayer { orientation: Orientation::Vertical, ..plain.clone() };
    let run =
        |len: usize, size_pt: f32| TextRun { len, style: CharStyle { font_family: "Inter".into(), size_pt, underline: size_pt > 20.0, ..Default::default() } };
    let mixed = TextLayer { runs: vec![run(2, 20.0), run(5, 26.0), run(6, 16.0)], ..plain.clone() };
    let side = f64::from(LENGTH);
    let area = Path::new(vec![Subpath::polygon(&[(0.0, 0.0), (side, 0.0), (side, side), (0.0, side)])]);
    let shape = TextLayer { shape: TextShape::Area { path: area }, ..plain.clone() };
    for (name, layer) in [("box", plain), ("vertical", vertical), ("mixed styles", mixed), ("shape", shape)] {
        for fractional_widths in [true, false] {
            let layer = TextLayer { fractional_widths, ..layer.clone() };
            let (left, all) = (lay(&layer, TextAlign::Left), lay(&layer, TextAlign::JustifyAll));
            let name = format!("{name}, fractional widths {fractional_widths}");
            assert_eq!(all.lines.len(), 1, "{name}");
            assert!((all.lines[0].x1 - LENGTH).abs() < 0.5, "{name}: the line reaches the far edge: {:?}", all.lines[0]);
            let (before, after) = (starts(&left), starts(&all));
            assert!((after[0] - before[0]).abs() < 0.01, "{name}: the line starts where it did");
            // With whole-pixel spacing the two alignments round the letters differently.
            if fractional_widths {
                for word in &words {
                    for i in word.clone() {
                        let (was, is) = (before[i] - before[word.start], after[i] - after[word.start]);
                        assert!((was - is).abs() < 0.01, "{name}: letter {i} is {is} from its word's start, was {was}");
                    }
                }
                let grown = |space: usize| all.clusters[space].advance - left.clusters[space].advance;
                assert!(grown(4) > 1.0 && (grown(4) - grown(9)).abs() < 0.01, "{name}: the word spaces share the slack");
            }
            // The caret and a click follow the moved words.
            for i in words.iter().cloned().flatten() {
                let (x, y0, y1) = all.caret(i);
                assert!((x - after[i]).abs() < 0.01, "{name}: the caret before letter {i} is at {x}, the letter at {}", after[i]);
                assert_eq!(all.hit_test_line(x + 0.5, (y0 + y1) / 2.0), i, "{name}: a click at letter {i}");
            }
        }
    }
}

/// #27236: compare the ink itself, since a full line extent can hide slack spent on trailing blanks.
#[test]
fn only_the_final_field_spreads_its_letters_when_it_has_no_gap() {
    for text in ["HILLTIN", "HILLTIN  ", "HILLTIN\t", "H T\tLN", "H T\tHI\tLN  "] {
        for fractional_widths in [true, false] {
            let layer = TextLayer { fractional_widths, ..boxed(text) };
            let natural = lay(&layer, TextAlign::JustifyLeft);
            let all = lay(&layer, TextAlign::JustifyAll);
            let start = text.trim_end().rfind('\t').map_or(0, |i| i + 1);
            let last = text.trim_end().len() - 1;
            let end = &all.clusters[last];
            assert!((end.x + end.advance - LENGTH).abs() < 0.01, "{text:?}: {end:?}");
            for i in 0..=start {
                assert!((all.clusters[i].x - natural.clusters[i].x).abs() < 0.01, "{text:?}: moved cluster {i}");
            }
            let growth = |j: usize| all.clusters[j].x - natural.clusters[j].x;
            let gap = growth(last) / (last - start) as f32;
            assert!(gap > 1.0);
            if fractional_widths {
                for i in start..last {
                    assert!((growth(i + 1) - growth(i) - gap).abs() < 0.01, "{text:?}: gap at {i}");
                }
            } else {
                // The two whole-pixel layouts round on different baselines (each advance, and each
                // pen position), so compare with the exact spread: half a pixel for the layout's
                // own rounding and half a pixel for the spread's.
                let exact = lay(&TextLayer { fractional_widths: true, ..boxed(text) }, TextAlign::JustifyAll);
                for i in start..=last {
                    let (got, want) = (all.clusters[i].x, exact.clusters[i].x);
                    assert!((got - want).abs() < 1.01, "{text:?}: cluster {i} is at {got}, the exact spread puts it at {want}");
                }
            }
        }
    }
}

#[test]
fn leading_and_no_break_spaces_share_the_slack_without_spreading_letters() {
    let cases: &[(&str, &[usize])] = &[("  HILLTIN", &[0, 1]), ("  HILL TIN LUX", &[0, 1, 6, 10]), ("HI\u{a0}LUX", &[2]), ("H T\t LN  ", &[4])];
    for &(text, gaps) in cases {
        for fractional_widths in [true, false] {
            let layer = TextLayer { fractional_widths, ..boxed(text) };
            let natural = lay(&layer, TextAlign::JustifyLeft);
            let all = lay(&layer, TextAlign::JustifyAll);
            let index = natural.clusters.iter().position(|c| c.range.start == gaps[0]).unwrap();
            let step = all.clusters[index].advance - natural.clusters[index].advance;
            assert!(step > 1.0);
            for (before, after) in natural.clusters.iter().zip(&all.clusters) {
                let expected = if gaps.contains(&before.range.start) { step } else { 0.0 };
                let tolerance = if fractional_widths { 0.01 } else { 1.01 };
                assert!((after.advance - before.advance - expected).abs() < tolerance, "{text:?}: {after:?}");
            }
            let last = all.clusters.iter().find(|c| c.range.end == text.trim_end().len()).unwrap();
            assert!((last.x + last.advance - LENGTH).abs() < 0.01, "{text:?}: {last:?}");
        }
    }
}

/// A ligature that ends the final field moves as one piece to the box edge, and each spread
/// letter's caret span grows with the gap behind it.
#[test]
fn a_final_ligature_reaches_the_box_edge_and_spread_letters_grow_their_advance() {
    for text in ["A->", "HILL->", "H T\tLN->"] {
        for fractional_widths in [true, false] {
            let layer = TextLayer { fractional_widths, ..boxed(text) };
            let natural = lay(&layer, TextAlign::JustifyLeft);
            let all = lay(&layer, TextAlign::JustifyAll);
            assert!(all.glyphs.len() < all.clusters.len(), "{text:?}: the arrow is one ligature glyph");
            let (owner, part) = (all.clusters.len() - 2, all.clusters.len() - 1);
            let arrow = all.glyphs.len() - 1;
            // The arrow's glyph keeps its place against its owner cluster, which sits at the edge
            // the box line reaches, so the drawn edge follows the reported extent.
            let (was, is) = (natural.glyphs[arrow].x - natural.clusters[owner].x, all.glyphs[arrow].x - all.clusters[owner].x);
            assert!((was - is).abs() < 0.01, "{text:?}: the arrow is {is} from its owner, was {was}");
            assert!(all.clusters[part].x - natural.clusters[part].x > 1.0, "{text:?}");
            let (was, is) = (natural.clusters[part].x - natural.clusters[owner].x, all.clusters[part].x - all.clusters[owner].x);
            assert!((was - is).abs() < if fractional_widths { 0.01 } else { 1.01 }, "{text:?}: the ligature's parts are {is} apart, were {was}");
            let end = &all.clusters[part];
            assert!((end.x + end.advance - LENGTH).abs() < 0.01, "{text:?}: {end:?}");
            // Each cluster's span reaches the next one's start, so a selection has no holes.
            for pair in all.clusters.windows(2).filter(|p| p[0].range.end == p[1].range.start) {
                let tolerance = if fractional_widths { 0.01 } else { 1.01 };
                assert!(pair[0].x + pair[0].advance + tolerance >= pair[1].x, "{text:?}: a gap after {:?}", pair[0]);
            }
        }
    }
}

#[test]
fn a_zero_width_space_after_blanks_keeps_the_last_letter_at_the_edge() {
    for word in ["WORD", "H T\tLN", "TWO WORDS"] {
        for fractional_widths in [true, false] {
            let layer = TextLayer { fractional_widths, ..boxed(&format!("{word} \u{200B}")) };
            let all = lay(&layer, TextAlign::JustifyAll);
            let last = all.clusters.iter().find(|c| c.range.end == word.len()).unwrap();
            assert!((last.x + last.advance - LENGTH).abs() < 0.01, "{word:?}: {last:?}");
            let plain = lay(&TextLayer { fractional_widths, ..boxed(word) }, TextAlign::JustifyAll);
            for (before, after) in plain.glyphs.iter().zip(&all.glyphs) {
                assert!((before.x - after.x).abs() < 0.01, "{word:?}: {after:?}");
            }
        }
    }
}

/// A zero-width character between letters is no gap of its own: the visible letters spread evenly
/// and the last visible letter, not a trailing zero-width one, ends at the box edge.
#[test]
fn zero_width_clusters_take_no_share_of_the_spread() {
    let zwsp = '\u{200B}';
    for text in [format!("AB{zwsp}CD"), format!("AB{zwsp}{zwsp}CD"), format!("{zwsp}ABCD"), format!("ABCD{zwsp}")] {
        let layer = TextLayer { fractional_widths: true, ..boxed(&text) };
        let natural = lay(&layer, TextAlign::JustifyLeft);
        let all = lay(&layer, TextAlign::JustifyAll);
        let letters: Vec<usize> = (0..all.clusters.len()).filter(|&i| text[all.clusters[i].range.clone()].chars().all(|c| c != zwsp)).collect();
        let growth = |i: usize| all.clusters[i].x - natural.clusters[i].x;
        let gap = growth(letters[3]) / 3.0;
        assert!(gap > 1.0, "{text:?}");
        for pair in letters.windows(2) {
            assert!((growth(pair[1]) - growth(pair[0]) - gap).abs() < 0.01, "{text:?}: uneven gap before cluster {}", pair[1]);
        }
        let end = &all.clusters[letters[3]];
        assert!((end.x + end.advance - LENGTH).abs() < 0.01, "{text:?}: the last letter ends at {}", end.x + end.advance);
    }
}

/// A final field with one visible letter or ligature, or none, has nothing to spread: it stays on
/// its tab stop, the line ends short of the box edge and nothing before it moves. A field of only
/// zero-width characters is still a field of its own, not part of the tab before it.
#[test]
fn a_final_field_that_cannot_spread_moves_nothing() {
    let zwsp = '\u{200B}';
    let run = |len: usize, horizontal_scale: f32| TextRun {
        len,
        style: CharStyle { font_family: "Inter".into(), size_pt: 20.0, horizontal_scale, ..Default::default() },
    };
    let mut layers: Vec<TextLayer> = ["X", "Name\tX", "A B\tX", "A B\t->"].into_iter().map(boxed).collect();
    layers.push(boxed(&format!("A B\tX{zwsp}")));
    layers.push(boxed(&format!("A B\tX {zwsp}")));
    layers.push(boxed(&format!("A B\t{zwsp}")));
    layers.push(boxed(&format!("A B\t{zwsp}{zwsp}")));
    layers.push(boxed(&format!("A B\t {zwsp}")));
    // A letter at 0 % horizontal scale has no width, like a zero-width space.
    layers.push(TextLayer { runs: vec![run(4, 1.0), run(1, 0.0)], ..boxed("A B\tX") });
    layers.push(TextLayer { runs: vec![run(5, 1.0), run(1, 0.0)], ..boxed("A B\t X") });
    for layer in layers {
        for fractional_widths in [true, false] {
            let layer = TextLayer { fractional_widths, ..layer.clone() };
            let (natural, all) = (lay(&layer, TextAlign::JustifyLeft), lay(&layer, TextAlign::JustifyAll));
            let tolerance = if fractional_widths { 0.01 } else { 1.01 };
            for (was, is) in natural.clusters.iter().zip(&all.clusters) {
                assert!((is.x - was.x).abs() < tolerance && (is.advance - was.advance).abs() < tolerance, "{:?}: {was:?} became {is:?}", layer.text);
            }
            assert!(all.lines[0].x1 < LENGTH - 1.0, "{:?}: {:?}", layer.text, all.lines[0]);
        }
    }
}

#[test]
fn rtl_justify_all_preserves_earlier_tab_fields() {
    for (text, fills) in [("אב גד\tה", false), ("אב גד\tהו", true), ("אב גד\tה ו", true), ("אב\tגד\tהו", true)] {
        for fractional_widths in [true, false] {
            let mut engine = TextEngine::new();
            let layout = |engine: &mut TextEngine, align| {
                let style = ParagraphStyle { align, direction: TextDirection::Rtl, ..Default::default() };
                let paragraphs = vec![ParagraphRun { len: text.len(), style }];
                engine.layout(&TextLayer { paragraphs, fractional_widths, ..boxed(text) }, 72.0)
            };
            let natural = layout(&mut engine, TextAlign::JustifyRight);
            let justified = layout(&mut engine, TextAlign::JustifyAll);
            let tab = text.rfind('\t').unwrap();
            assert_eq!(natural.lines.len(), 1);
            assert_eq!(justified.lines.len(), 1);
            let tab_x = natural.clusters.iter().find(|c| c.range.start == tab).unwrap().x;
            assert!(natural.clusters.iter().filter(|c| c.range.start > tab).all(|c| c.x < tab_x));
            assert_eq!(natural.clusters.len(), justified.clusters.len());
            let tolerance = 0.01;
            for (before, after) in natural.clusters.iter().zip(&justified.clusters) {
                assert_eq!(before.range, after.range);
                if !fills || before.range.start <= tab {
                    assert!(
                        (before.x - after.x).abs() < tolerance && (before.advance - after.advance).abs() < tolerance,
                        "{text:?}: {before:?} became {after:?}"
                    );
                }
            }
            let line = &justified.lines[0];
            assert!((line.x1 - LENGTH).abs() < tolerance, "{text:?}: {line:?}");
            if fills {
                assert!(line.x0.abs() < tolerance, "{text:?}: {line:?}");
            } else {
                assert!(line.x0 > 1.0, "{text:?}: {line:?}");
            }
        }
    }
}

#[test]
fn a_final_tab_field_with_a_dropped_marker_keeps_earlier_text_in_place() {
    use skrifa::MetadataProvider as _;

    // Select a face for U+200B that can map it but has no nominal space glyph.
    // HarfRust drops the default-ignorable glyph when it has no space to use.
    let mut bytes = crate::fonts::INTER_REGULAR.to_vec();
    let font = skrifa::FontRef::new(&bytes).unwrap();
    let marker = '\u{200B}';
    let glyph = font.charmap().map(marker).unwrap().to_u32();
    let tables = usize::from(u16::from_be_bytes(bytes[4..6].try_into().unwrap()));
    let cmap = (0..tables).map(|i| 12 + 16 * i).find(|&i| &bytes[i..i + 4] == b"cmap").unwrap();
    let offset = u32::from_be_bytes(bytes[cmap + 8..cmap + 12].try_into().unwrap()) as usize;
    // One Windows full-Unicode format 12 subtable with a single mapping.
    let mut map: Vec<u8> = [0u16, 1, 3, 10].iter().flat_map(|v| v.to_be_bytes()).collect();
    map.extend(12u32.to_be_bytes());
    map.extend([12u16, 0].iter().flat_map(|v| v.to_be_bytes()));
    map.extend([28, 0, 1, u32::from(marker), u32::from(marker), glyph].iter().flat_map(|v| v.to_be_bytes()));
    bytes[offset..offset + map.len()].copy_from_slice(&map);
    let font = skrifa::FontRef::new(&bytes).unwrap();
    assert!(font.charmap().map(' ').is_none());
    assert!(font.charmap().map(marker).is_some());

    let family = "Marker Without Space";
    let mut engine = TextEngine::new();
    assert!(!engine.register_font_data_as(bytes, family).is_empty());
    let before = "A B\t";
    for fractional_widths in [true, false] {
        let layer = TextLayer {
            fractional_widths,
            runs: vec![
                TextRun { len: before.len(), style: CharStyle { font_family: "Inter".into(), size_pt: 20.0, ..Default::default() } },
                TextRun { len: marker.len_utf8(), style: CharStyle { font_family: family.into(), size_pt: 20.0, ..Default::default() } },
            ],
            ..boxed(&format!("{before}{marker}"))
        };
        let control = TextLayer { fractional_widths, runs: vec![layer.runs[0].clone()], ..boxed(before) };
        let layout = |engine: &mut TextEngine, layer: &TextLayer, align| {
            let paragraph = ParagraphRun { len: layer.text.len(), style: ParagraphStyle { align, ..Default::default() } };
            engine.layout(&TextLayer { paragraphs: vec![paragraph], ..layer.clone() }, 72.0)
        };
        let natural = layout(&mut engine, &layer, TextAlign::JustifyLeft);
        let all = layout(&mut engine, &layer, TextAlign::JustifyAll);
        assert_eq!(all.lines.len(), 1);
        assert!(all.lines[0].range.contains(&(before.len() - 1)), "the tab must be on the justified line");
        assert!(all.glyph_ranges.iter().all(|range| range.end <= before.len()), "the marker must be dropped");
        let last_letter = before.len() - 2;
        let end = |layout: &TextLayout| {
            let letter = layout.clusters.iter().find(|c| c.range.contains(&last_letter)).unwrap();
            letter.x + letter.advance
        };
        let tolerance = if fractional_widths { 0.01 } else { 1.01 };
        assert!((end(&all) - end(&natural)).abs() < tolerance, "the earlier field must stay put");
        assert!(all.lines[0].x1 < LENGTH - 1.0);

        let natural_control = layout(&mut engine, &control, TextAlign::JustifyLeft);
        let all_control = layout(&mut engine, &control, TextAlign::JustifyAll);
        assert_eq!(all_control.lines.len(), 1);
        assert!(all_control.lines[0].range.contains(&(before.len() - 1)));
        assert!(end(&all_control) > end(&natural_control) + 2.0, "a bare tab still lets the earlier field stretch");
    }
}

#[test]
fn rtl_final_blank_before_zero_width_space_hangs_in_text_order() {
    for (text, line_count) in [("אבגד", 1), ("אב גד\tהו", 1), ("אב גד\tה ו", 1), ("אב\tגד\u{3}הו", 2)] {
        for fractional_widths in [true, false] {
            let mut engine = TextEngine::new();
            let family = "Justify RTL Marker";
            assert!(!engine.register_font_data_as(crate::fonts::INTER_REGULAR.to_vec(), family).is_empty());
            let mut layout = |text: &str, marker: Option<usize>| {
                let style = ParagraphStyle { align: TextAlign::JustifyAll, direction: TextDirection::Rtl, ..Default::default() };
                let paragraphs = vec![ParagraphRun { len: text.len(), style }];
                let runs = marker.map_or_else(Vec::new, |start| {
                    let style = |name: &str| CharStyle { font_family: name.into(), size_pt: 20.0, ..Default::default() };
                    vec![TextRun { len: start, style: style("Inter") }, TextRun { len: text.len() - start, style: style(family) }]
                });
                engine.layout(&TextLayer { paragraphs, fractional_widths, runs, ..boxed(text) }, 72.0)
            };
            let trailing = format!("{text} ");
            let plain = layout(&trailing, None);
            let marked = layout(&format!("{trailing}\u{200B}"), Some(trailing.len()));
            assert!(marked.glyph_ranges.iter().any(|range| range.start == trailing.len()), "{text:?}: fixture must shape the zero-width glyph");
            assert_eq!(plain.lines.len(), line_count, "{text:?}");
            assert_eq!(marked.lines.len(), line_count, "{text:?}");
            if let Some((first, _)) = text.split_once('\u{3}') {
                let final_start = first.len() + '\u{3}'.len_utf8();
                assert_eq!(plain.lines[1].range.start, final_start, "{text:?}");
                assert_eq!(marked.lines[1].range.start, final_start, "{text:?}");
                assert_eq!(plain.lines[0].paragraph, plain.lines[1].paragraph, "{text:?}");
                assert_eq!(marked.lines[0].paragraph, marked.lines[1].paragraph, "{text:?}");
            }
            for (before, after) in plain.lines.iter().zip(&marked.lines) {
                assert!((after.x0 - before.x0).abs() < 0.01, "{text:?}: {before:?} became {after:?}");
                assert!((after.x1 - before.x1).abs() < 0.01, "{text:?}: {before:?} became {after:?}");
            }

            for original in plain.clusters.iter().filter(|c| c.range.end <= text.len()) {
                let actual = marked.clusters.iter().find(|c| c.range == original.range).unwrap();
                assert!((actual.x - original.x).abs() < 0.01 && (actual.advance - original.advance).abs() < 0.01, "{text:?}: {original:?} became {actual:?}");
            }
            let glyph_positions = |layout: &TextLayout| {
                layout.glyph_ranges.iter().zip(&layout.glyphs).filter(|(range, _)| range.end <= text.len()).map(|(_, glyph)| glyph.x).collect::<Vec<_>>()
            };
            let (original, drawn) = (glyph_positions(&plain), glyph_positions(&marked));
            assert_eq!(drawn.len(), original.len(), "{text:?}");
            for (expected, actual) in original.into_iter().zip(drawn) {
                assert!((actual - expected).abs() < 0.01, "{text:?}: glyph at {actual}, expected {expected}");
            }
        }
    }
}
