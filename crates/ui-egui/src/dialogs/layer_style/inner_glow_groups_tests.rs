//! #16723: the Inner Glow page groups its rows under Structure, Elements and Quality. Drawing them, and Source as a
//! Center / Edge radio pair, is craft-libs' own trial (inner_glow_groups_its_rows_and_offers_source_as_a_radio_pair).

use craft::imaging::layer_style::{EffectKind, EffectSpec, FieldKind};

use super::{blend_keys, specs};

/// The Inner Glow page as the dialog gets it from the host.
fn inner_glow_page() -> EffectSpec {
    specs(&blend_keys(), &serde_json::Map::new(), 120.0).into_iter().find(|s| s.kind == EffectKind::InnerGlow).expect("the Inner Glow page")
}

/// Done when: the page has the Structure, Elements and Quality titles over their rows, as the reference application
/// groups them; every row sits under a title. This walks the rows [`specs`] hands the dialog, so it also catches a
/// host-side row move that would pull a row out of its group.
#[test]
fn the_inner_glow_rows_sit_under_structure_elements_and_quality() {
    let spec = inner_glow_page();
    let mut groups: Vec<(String, Vec<String>)> = Vec::new();
    for field in &spec.fields {
        if matches!(field.kind, FieldKind::Group) {
            groups.push((field.label.to_string(), Vec::new()));
        } else {
            let Some((_, rows)) = groups.last_mut() else { panic!("{} sits above the first group title", field.key) };
            rows.push(field.key.to_string());
        }
    }
    let titles: Vec<&str> = groups.iter().map(|(title, _)| title.as_str()).collect();
    assert_eq!(titles, ["Structure", "Elements", "Quality"], "the titles, top to bottom");
    let expected: [(&str, &[&str]); 3] = [
        ("Structure", &["blend", "opacity", "noise", "color"][..]),
        ("Elements", &["technique", "source", "choke", "size"][..]),
        ("Quality", &["contour", "range"][..]),
    ];
    for ((title, rows), (want_title, want_rows)) in groups.iter().zip(expected) {
        assert_eq!(title, want_title);
        for key in want_rows {
            assert!(rows.iter().any(|row| row == key), "{key} sits under {title}: {rows:?}");
        }
    }
    let structure = &groups[0].1;
    let at = |key: &str| structure.iter().position(|row| row == key);
    assert_eq!(at("noise"), at("opacity").map(|i| i + 1), "Noise is right under Opacity: {structure:?}");
}
