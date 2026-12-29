//! The filter selector is a single alphabetical list. The thumbnail browser still groups by category.

use craft::imaging::ui::filter_gallery::FilterIndex;

use super::{FilterCatalog, PcCatalog};

#[test]
fn filter_choices_are_in_display_order_and_keep_their_keys() {
    let index = FilterIndex::of(&PcCatalog);
    let entries = index.entries();
    assert_eq!(entries.len(), 47);
    let mut names = Vec::new();
    for entry in &entries {
        let key = entry.value().expect("every row is a selectable filter");
        assert_eq!(entry.label(), &index.label(key));
        names.push(entry.label().as_str());
    }
    assert_eq!(&names[..3], ["Accented Edges", "Angled Strokes", "Bas Relief"]);
    assert_eq!(names.last(), Some(&"Watercolor"));
    assert!(names.windows(2).all(|pair| pair[0] < pair[1]), "{names:?}");
    assert_eq!(index.categories(), PcCatalog.categories());
}
