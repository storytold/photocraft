//! The Glyphs panel's category list follows the font (#30306).

use photocraft_text::fonts::{DEFAULT_FAMILY, MONO_FAMILY};

use super::*;

/// The ids of the list's groups for a bundled face.
fn groups(family: &str) -> Vec<Vec<String>> {
    let words = GlyphsWords::default();
    PhotoGlyphs.category_groups(&words, family, "Regular").into_iter().map(|group| group.into_iter().map(|(id, _)| id).collect()).collect()
}

#[test]
fn scripts_and_features_are_those_of_the_face_and_a_feature_lists_what_it_reaches() {
    let [inter, mono] = [DEFAULT_FAMILY, MONO_FAMILY].map(groups);
    assert_eq!(inter[..2], mono[..2], "the first two groups are the same for every font");
    assert!(inter[2].iter().any(|id| id == "Greek"));
    assert!(!inter[2].iter().any(|id| id == "Arabic"), "the bundled face has no Arabic");
    // Tabular figures are a feature of the proportional face only; both faces have contextual alternates, which are no category.
    assert!(inter[3].iter().any(|id| id == "feature:tnum"));
    assert!(!mono[3].is_empty() && !mono[3].iter().any(|id| id == "feature:tnum"));
    assert!([&inter, &mono].iter().all(|groups| !groups[3].iter().any(|id| id == "feature:calt")));

    let cells = PhotoGlyphs.cells(DEFAULT_FAMILY, "Regular", "feature:tnum");
    assert!(!cells.is_empty() && cells.len() < PhotoGlyphs.cells(DEFAULT_FAMILY, "Regular", CATEGORIES[0]).len());
    assert!(!cells.contains(&GlyphCell::Char('A')));
    assert!(cells.iter().all(|cell| PhotoGlyphs.glyph(DEFAULT_FAMILY, "Regular", *cell, 32).is_some()));
}
