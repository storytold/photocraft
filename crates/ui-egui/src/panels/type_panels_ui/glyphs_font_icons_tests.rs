//! The type icons of the Glyphs panel's font list (#30334).

use super::*;

#[test]
fn a_familys_type_comes_from_its_faces_and_a_mixed_family_has_none() {
    let bundled = photocraft_text::fonts::catalog().faces();
    let listed = bundled.iter().find(|f| f.family == photocraft_text::fonts::DEFAULT_FAMILY).expect("the bundled UI font");
    assert!(!listed.variable, "the bundled UI font is static");
    let face = |family: &str, variable: bool| {
        let mut face = listed.clone();
        face.family = family.into();
        face.variable = variable;
        face
    };
    let faces = [face("Still", false), face("sliding", true), face("Mixed", false), face("Mixed", true)];
    let families = ["Mixed", "Served", "Sliding", "Still"].map(String::from);
    assert_eq!(types_of(&families, &["Served".to_owned()], &faces), [None, Some(FontType::Online), Some(FontType::Variable), Some(FontType::OpenType)]);
}
