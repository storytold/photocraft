//! #27105: the last line of a Justify All paragraph fills its box by widening its word spaces.

use photocraft_doc::TextLayer;
use photocraft_doc::text::{CharStyle, Orientation, ParagraphRun, ParagraphStyle, TextAlign, TextRun, TextShape};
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

/// A space typed before or after a single word is no word space: the letters still spread.
#[test]
fn a_last_line_without_a_word_space_spreads_its_letters() {
    for text in ["word", "word ", " word", "word\t"] {
        let (left, all) = (lay(&boxed(text), TextAlign::Left), lay(&boxed(text), TextAlign::JustifyAll));
        let (before, after) = (starts(&left), starts(&all));
        let first = text.find('w').unwrap();
        let grown: Vec<f32> = (first..first + 3).map(|i| after[i + 1] - after[i] - (before[i + 1] - before[i])).collect();
        assert!(grown[0] > 1.0 && grown.iter().all(|g| (g - grown[0]).abs() < 0.01), "{text:?}: {grown:?}");
    }
}

/// With no word space behind the last tab, the ones before it fill the line: typing a space in
/// "ab<tab>cd" never leaves the line short of its edge or pulls a word apart.
#[test]
fn a_word_space_before_the_last_tab_fills_the_line_when_none_follows_it() {
    let text = "ab cd\tef";
    for fractional_widths in [true, false] {
        let layer = TextLayer { fractional_widths, ..boxed(text) };
        let (left, all) = (lay(&layer, TextAlign::Left), lay(&layer, TextAlign::JustifyAll));
        assert!((all.lines[0].x1 - LENGTH).abs() < 0.5, "the line reaches the far edge: {:?}", all.lines[0]);
        let (before, after) = (starts(&left), starts(&all));
        for word in [0, 3, 6] {
            let (was, is) = (before[word + 1] - before[word], after[word + 1] - after[word]);
            assert!((was - is).abs() < 0.01, "the letters at {word} are {is} apart, were {was}");
        }
    }
}
