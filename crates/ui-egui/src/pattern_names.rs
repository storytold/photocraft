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

/// What to show for the pattern folder `name`: the translation of a built-in folder's name or of one the Legacy
/// Patterns set adds (its "Legacy Patterns", "Legacy Patterns 2"… group and its subgroups), else `name`.
pub(crate) fn group_label(name: &str) -> String {
    match name {
        "Geometric" => tl!("Geometric"),
        "Textures" => tl!("Textures"),
        "Patterns" => tl!("Patterns"),
        "Legacy Patterns" => tl!("Legacy Patterns"),
        "Weaves" => tl!("Weaves"),
        "Surfaces" => tl!("Surfaces"),
        "Halftones" => tl!("Halftones"),
        _ => return legacy_copy_label(name).unwrap_or_else(|| name.to_string()),
    }
    .to_string()
}

/// "Legacy Patterns 2" (a later append's group, numbered by the engine) shown as the translated name and its number.
fn legacy_copy_label(name: &str) -> Option<String> {
    let number = name.strip_prefix(photocraft_engine::presets::patterns::LEGACY_GROUP)?.strip_prefix(' ')?;
    (number.parse::<u32>().is_ok() && !number.starts_with(['+', '0'])).then(|| format!("{} {number}", tl!("Legacy Patterns")))
}

/// What to show for `pattern`: the translation of a built-in pattern's name, else its display name.
pub(crate) fn pattern_label(pattern: &Pattern) -> String {
    if photocraft_engine::presets::patterns::is_legacy_pattern(pattern) {
        return legacy_pattern_label(&pattern.name);
    }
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

/// The translation of the name of a pattern the Legacy Patterns set added.
fn legacy_pattern_label(name: &str) -> String {
    match name {
        "Diamond Lattice" => tl!("Diamond Lattice"),
        "Hexagons" => tl!("Hexagons"),
        "Herringbone" => tl!("Herringbone"),
        "Crosshatch" => tl!("Crosshatch"),
        "Concentric Rings" => tl!("Concentric Rings"),
        "Chevron Waves" => tl!("Chevron Waves"),
        "Pin Stripes" => tl!("Pin Stripes"),
        "Polka Grid" => tl!("Polka Grid"),
        "Twill" => tl!("Twill"),
        "Basket Weave" => tl!("Basket Weave"),
        "Linen" => tl!("Linen"),
        "Burlap" => tl!("Burlap"),
        "Tartan" => tl!("Tartan"),
        "Canvas" => tl!("Canvas"),
        "Stone Grain" => tl!("Stone Grain"),
        "Wood Planks" => tl!("Wood Planks"),
        "Brushed Metal" => tl!("Brushed Metal"),
        "Stucco" => tl!("Stucco"),
        "Slate Tiles" => tl!("Slate Tiles"),
        "Sandstone" => tl!("Sandstone"),
        "Coarse Halftone" => tl!("Coarse Halftone"),
        "Fine Halftone" => tl!("Fine Halftone"),
        "Line Screen" => tl!("Line Screen"),
        "Cross Screen" => tl!("Cross Screen"),
        "Stipple" => tl!("Stipple"),
        "Micro Grid" => tl!("Micro Grid"),
        _ => name,
    }
    .to_string()
}

#[cfg(test)]
#[path = "pattern_names_tests.rs"]
mod tests;
