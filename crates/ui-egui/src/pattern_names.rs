//! How the built-in patterns and their folders are named on screen (#18473).
//!
//! The stored names and ids stay English (saved documents, preset files and the automation interface key on
//! them); only what a panel or picker shows goes through the translation catalog. A name the user chose is shown as
//! it is: a folder is translated only while it carries the built-in folder's name, and a pattern only while it is
//! the built-in one (its id and its name are the built-in's).

use std::sync::LazyLock;

use photocraft_doc::Pattern;

/// The id and stored name of each built-in pattern.
static BUILTIN_PATTERNS: LazyLock<Vec<(String, String)>> =
    LazyLock::new(|| photocraft_engine::pattern_cmds::builtin().into_iter().map(|pattern| (pattern.id, pattern.name)).collect());

/// What to show for the pattern folder `name`: the translation of a built-in folder's name, else `name`.
pub(crate) fn group_label(name: &str) -> String {
    match name {
        "Geometric" => tl!("Geometric"),
        "Textures" => tl!("Textures"),
        "Patterns" => tl!("Patterns"),
        _ => name,
    }
    .to_string()
}

/// What to show for `pattern`: the translation of a built-in pattern's name, else its display name.
pub(crate) fn pattern_label(pattern: &Pattern) -> String {
    if !BUILTIN_PATTERNS.iter().any(|(id, name)| *id == pattern.id && *name == pattern.name) {
        return pattern.display_name().to_string();
    }
    match pattern.name.as_str() {
        "Checkerboard" => tl!("Checkerboard"),
        "Diagonal Lines" => tl!("Diagonal Lines"),
        "Dots" => tl!("Dots"),
        "Grid" => tl!("Grid"),
        "Bricks" => tl!("Bricks"),
        "Weave" => tl!("Weave"),
        "Paper Noise" => tl!("Paper Noise"),
        _ => pattern.display_name(),
    }
    .to_string()
}

#[cfg(test)]
#[path = "pattern_names_tests.rs"]
mod tests;
