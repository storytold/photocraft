//! Define Pattern and Define Brush Preset need a name from the dialog. The engine commands keep
//! their default-name fallbacks for programmatic calls; the dialogs validate the entered names.

use craft::ui::dialog::Alert;
use craft::ui::runtime::env::Label;
use serde_json::{Map, Value};

use crate::PhotocraftApp;

const PATTERN: &str = "edit.definePattern";
const BRUSH_PRESET: &str = "edit.defineBrushPreset";
const PATTERN_ALERT: &str = "You must specify a name for the pattern.";

/// Brush preset dialogs' name limit, in UTF-16 code units (#18231).
pub(super) const BRUSH_NAME_MAX_UTF16_UNITS: usize = 240;
pub(super) const BRUSH_NAME_TOO_LONG: &str = "The brush preset name exceeds 240 UTF-16 code units.";

pub(super) fn brush_name_fits(name: &str) -> bool {
    name.encode_utf16().count() <= BRUSH_NAME_MAX_UTF16_UNITS
}

/// Fit a suggested brush name to the field, reserving room for its short generated suffix.
/// Cut at a character boundary, so an astral character never consumes only one UTF-16 unit.
pub(super) fn fit_brush_name(base: &str, suffix: &str) -> String {
    let budget = BRUSH_NAME_MAX_UTF16_UNITS.saturating_sub(suffix.encode_utf16().count());
    let mut units = 0;
    let end = base
        .char_indices()
        .find_map(|(index, ch)| {
            units += ch.len_utf16();
            (units > budget).then_some(index)
        })
        .unwrap_or(base.len());
    format!("{}{suffix}", base[..end].trim_end())
}

fn blank(fields: &Map<String, Value>) -> bool {
    fields.get("name").is_none_or(|n| n.as_str().is_none_or(|s| s.trim().is_empty()))
}

/// The held-OK check: an empty or blank name keeps the dialog open. Pattern says why in an alert;
/// Brush Preset does nothing visible for blank names and also refuses names longer than its cap.
pub(crate) fn check(app: &mut PhotocraftApp, command: &str, fields: &Map<String, Value>) -> Result<(), Label> {
    if command == BRUSH_PRESET && fields.get("name").and_then(Value::as_str).is_some_and(|name| !brush_name_fits(name)) {
        return Err(Label::from(tl!(BRUSH_NAME_TOO_LONG)));
    }
    if !matches!(command, PATTERN | BRUSH_PRESET) || !blank(fields) {
        return Ok(());
    }
    if command == PATTERN {
        let message = tl!(PATTERN_ALERT).to_owned();
        super::alerts::show(app, Alert::new(tl!("Pattern Name"), message.clone()));
        return Err(Label::from(message));
    }
    Err(Label::from(String::new()))
}
