//! Tsume (#32330) in laid-out text: the blank beside each character, in the line and before it is broken.

use photocraft_doc::TextLayer;
use photocraft_doc::text::{CharStyle, TextRun, TextShape};
use skrifa::MetadataProvider;

use crate::TextEngine;
use crate::layout::TextLayout;

fn layer(text: &str, tsume: f32) -> TextLayer {
    let style = CharStyle { font_family: "Inter".into(), size_pt: 100.0, tsume, ..Default::default() };
    TextLayer { text: text.into(), runs: vec![TextRun { len: text.len(), style }], ..Default::default() }
}

/// The left and right ends of the ink of glyph `i`.
fn ink(layout: &TextLayout, i: usize) -> (f32, f32) {
    let (glyph, face) = (layout.glyphs[i], &layout.faces[0]);
    let font = skrifa::FontRef::from_index(face.font.data.as_ref(), face.font.index).unwrap();
    let coords: Vec<_> = face.coords.iter().map(|&c| skrifa::instance::NormalizedCoord::from_bits(c)).collect();
    let upem = f32::from(font.metrics(skrifa::instance::Size::unscaled(), skrifa::instance::LocationRef::new(&coords)).units_per_em);
    let [left, _, right, _] = crate::optical::ink_bounds(&font, &coords, glyph.id).unwrap().map(|v| v * face.size_px / upem);
    (glyph.x + left, glyph.x + right)
}

/// Each side of a character loses the share the setting names, down to its ink at 100 %; a space keeps its width.
/// Lines are broken at the tightened widths.
#[test]
fn tsume_takes_its_share_of_the_blank_beside_each_character() {
    let mut e = TextEngine::new();
    let [none, half, full] = [0.0, 0.5, 1.0].map(|tsume| e.layout(&layer("HH H", tsume), 72.0));
    let gap = |l: &TextLayout| ink(l, 1).0 - ink(l, 0).1;
    assert!(gap(&none) > 1.0, "the letters have blank between them");
    assert!((gap(&half) - gap(&none) / 2.0).abs() < 0.05, "{} is half of {}", gap(&half), gap(&none));
    assert!(gap(&full).abs() < 0.05, "the ink touches: {}", gap(&full));
    assert!((ink(&full, 0).0 - full.clusters[0].x).abs() < 0.05, "the ink starts where the line does");
    assert!((full.clusters[2].advance - none.clusters[2].advance).abs() < 0.05, "a space keeps its width");

    let width = none.clusters[0].advance * 4.5;
    let mut lines = |tsume| {
        let shape = TextShape::Box { x: 0.0, y: 0.0, width, height: 900.0 };
        let layout = e.layout(&TextLayer { shape, ..layer("HHHHHHHHHH", tsume) }, 72.0);
        assert!(layout.lines.iter().all(|l| l.x1 - l.x0 <= width + 0.5), "every line stays inside the box");
        layout.lines[0].range.len()
    };
    assert!(lines(1.0) > lines(0.0), "a tightened line holds more characters");
}
