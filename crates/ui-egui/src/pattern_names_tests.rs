use super::*;
use crate::i18n::{fixture_lang, with_language};

const FRENCH: &str = "\tGeometric\tGéométrique\n\tDots\tPoints\n";

fn builtin(name: &str) -> Pattern {
    photocraft_engine::pattern_cmds::builtin().into_iter().find(|pattern| pattern.name == name).expect("a built-in pattern")
}

#[test]
fn a_built_in_shows_translated_and_keeps_its_stored_name_and_id() {
    let dots = builtin("Dots");
    let id = dots.id.clone();
    with_language(fixture_lang("fr", FRENCH), || {
        assert_eq!(pattern_label(&dots), "Points");
        assert_eq!(group_label("Geometric"), "Géométrique");
    });
    assert_eq!((dots.name.as_str(), dots.id.as_str()), ("Dots", id.as_str()));
    // A built-in group's stored name is what the engine lists, whatever the language.
    assert!(photocraft_engine::presets::patterns::builtin_groups().iter().any(|group| group.name == "Geometric"));
}

#[test]
fn a_name_the_user_chose_is_shown_as_typed() {
    with_language(fixture_lang("fr", FRENCH), || {
        // A built-in pattern renamed, even to another built-in's name, keeps the user's text.
        let mut renamed = builtin("Dots");
        renamed.name = "Grid".to_string();
        assert_eq!(pattern_label(&renamed), "Grid");
        // The same for a pattern of our own that is called "Dots".
        let mut own = builtin("Bricks");
        own.id = "mine".to_string();
        own.name = "Dots".to_string();
        assert_eq!(pattern_label(&own), "Dots");
        assert_eq!(group_label("My Geometric"), "My Geometric");
    });
}

#[test]
fn english_shows_the_stored_names() {
    assert_eq!(pattern_label(&builtin("Paper Noise")), "Paper Noise");
    assert_eq!(group_label("Textures"), "Textures");
}
