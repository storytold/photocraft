//! What the Glyphs panel's tooltips say of a cell (#30330).

use super::*;

#[test]
fn a_cell_is_described_by_the_glyph_id_and_the_unicode_name() {
    let family = photocraft_text::fonts::DEFAULT_FAMILY;
    let describe = |cell| PhotoGlyphs.describe(family, "Regular", cell);
    let (percent, five) = (describe(GlyphCell::Char('%')), describe(GlyphCell::Char('5')));
    assert_eq!((percent.name.as_deref(), five.name.as_deref()), (Some("PERCENT SIGN"), Some("DIGIT FIVE")));
    assert!(percent.gid.is_some() && five.gid.is_some() && percent.gid != five.gid, "{percent:?} {five:?}");
    assert_eq!(describe(GlyphCell::Char('\u{10FFFD}')).gid, None, "the face maps no such character");
    assert_eq!(describe(GlyphCell::Glyph(1)).gid, Some(1));
}
