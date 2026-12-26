//! #32424: Warp Text bends the whole box of paragraph text, not only the area its letters fill.

use photocraft_color::PixelFormat;
use photocraft_doc::TextLayer;
use photocraft_doc::text::{CharStyle, TextRun, TextShape, TextWarp};
use photocraft_geom::{Affine, Rect};

use crate::TextEngine;

/// The ink of `text` at 36 pt in a paragraph box 200 px wide and `height` high, flat and under Arc, Bend +50.
fn inks(text: &str, height: f32) -> [Rect; 2] {
    let mut layer = TextLayer {
        text: text.into(),
        runs: vec![TextRun { len: text.len(), style: CharStyle { size_pt: 36.0, ..Default::default() } }],
        shape: TextShape::Box { x: 0.0, y: 0.0, width: 200.0, height },
        transform: Affine::translate(100.0, 386.0),
        ..Default::default()
    };
    let mut e = TextEngine::new();
    let flat = e.render(&layer, 72.0, PixelFormat::RGBA8).1.rect;
    layer.warp = Some(TextWarp { style: "warpArc".into(), value: 50.0, horizontal: true, ..Default::default() });
    [flat, e.render(&layer, 72.0, PixelFormat::RGBA8).1.rect]
}

/// The reference application moves "abc" from 101,394,158,421 to 40,374,129,438 (left, top, right, bottom; the
/// measured font can't ship here, the bundled one is a little wider). Bent over the letters alone the ink stays
/// centred on them.
#[test]
fn arc_bends_the_paragraph_box_not_the_letters() {
    let [flat, arced] = inks("abc", 100.0);
    assert!((flat.x0 - arced.x0 - 61).abs() <= 6 && (flat.x1 - arced.x1 - 29).abs() <= 6, "{flat:?} -> {arced:?}");
    assert!((flat.y0 - arced.y0 - 20).abs() <= 6 && (arced.y1 - flat.y1 - 17).abs() <= 6, "{flat:?} -> {arced:?}");
    // Empty lines that no longer fit hide nothing: the letters stay.
    assert_eq!(inks("abc\n\n\n", 100.0)[1], arced);
    assert_eq!(inks("abc\u{3}\u{3}\u{3}", 100.0)[1], arced);
    // Text that overflows its box was not measured: it still bends over its lines, centred on them.
    let [flat, arced] = inks("abc\ndef", 50.0);
    assert!((flat.x0 + flat.x1 - arced.x0 - arced.x1).abs() <= 6, "overflowing: {flat:?} -> {arced:?}");
}
