//! #32333: tate-chu-yoko sets characters side by side in one cell of a vertical column.

use photocraft_doc::TextLayer;
use photocraft_doc::text::{CharStyle, Orientation, TextRun};

use crate::TextEngine;
use crate::layout::TextLayout;

/// "AB12CD" at 40 px down a column, "1" set in `one` and "2" in `two`.
fn layout(e: &mut TextEngine, one: CharStyle, two: CharStyle) -> TextLayout {
    let run = |len, style: CharStyle| TextRun { len, style: CharStyle { font_family: "Inter".into(), ..style } };
    let plain = || run(2, CharStyle { size_pt: 40.0, ..Default::default() });
    let runs = vec![plain(), run(1, one), run(1, two), plain()];
    e.layout(&TextLayer { text: "AB12CD".into(), runs, orientation: Orientation::Vertical, ..Default::default() }, 72.0)
}

/// Measured on the reference application: characters next to each other share one cell, whatever
/// their styles. It is one em of the largest long, centred on the column without the last
/// character's tracking; tracking moves them apart across the column and baseline shift up.
#[test]
fn neighbouring_characters_share_one_cell_of_the_column() {
    let mut e = TextEngine::new();
    let cross = || CharStyle { size_pt: 40.0, tate_chu_yoko: true, ..Default::default() };
    let l = layout(&mut e, cross(), CharStyle { underline: true, ..cross() });
    let [a, b, one, two, c, _] = l.glyphs[..] else { panic!("one glyph per character: {:?}", l.glyphs) };
    let step = b.y - a.y;
    let near = |x: f32, y: f32| (x - y).abs() < 0.5;
    assert!(near(one.y, two.y) && near(one.y - b.y, step) && near(c.y - one.y, step), "one cell: {:?}", l.glyphs);
    assert!(one.x < 0.0 && two.x > one.x && two.x < -one.x, "either side of the column's centre: {one:?} {two:?}");
    assert!(l.clusters.windows(2).all(|w| w[1].x > w[0].x), "a caret for each character: {:?}", l.clusters);

    let tracked = CharStyle { tracking: 500.0, ..cross() };
    let t = layout(&mut e, tracked.clone(), tracked);
    assert!(near(t.glyphs[2].x, one.x - 10.0) && near(t.glyphs[3].x, two.x + 10.0), "half an em between them: {:?}", t.glyphs);
    assert!(near(t.glyphs[4].y, c.y), "the column keeps its length");

    let big = CharStyle { size_pt: 60.0, ..cross() };
    let g = layout(&mut e, big, cross());
    assert!(near(g.glyphs[4].y, c.y + 20.0) && near(g.glyphs[2].y, g.glyphs[3].y), "an em of the largest, one baseline: {:?}", g.glyphs);
}
