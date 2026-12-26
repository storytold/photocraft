//! The per-text entries of Type › Language Options (#32323): the digit styles and Standard Vertical Roman Alignment. They
//! set the selected characters while typing, else every selected type layer, else the next type's style, as the
//! Character panel does. The submenu's other entries have no setting yet, so they are no commands and stay greyed.

use photocraft_doc::text::{Digits, Orientation};
use serde_json::{Value, json};

use super::{PhotocraftApp, defaults, values};
use crate::panels::type_panels_ui::style_options::digit_name;

const ROMAN: &str = "standardVerticalRomanAlignment";

/// The digit style the entry `key` (its id after `type.languageOptions.`) sets.
fn digits(key: &str) -> Option<Digits> {
    Some(match key {
        "ltrArabicDigits" => Digits::Western,
        "hindiDigits" => Digits::ArabicIndic,
        "farsiDigits" => Digits::Persian,
        _ => return None,
    })
}

pub(crate) fn handles(key: &str) -> bool {
    key == ROMAN || digits(key).is_some()
}

/// Whether the submenu's entry `key` is available: the app-wide ones always, a digit style with a document, the roman
/// alignment with a vertical type layer.
pub(crate) fn is_enabled(app: &PhotocraftApp, key: &str) -> bool {
    if key == ROMAN {
        return defaults::target_text(app).is_some() && values::language_marks(app).1.vertical;
    }
    digits(key).is_none() || app.session.active().is_some()
}

pub(crate) fn checked(app: &PhotocraftApp, key: &str) -> Option<bool> {
    if key == ROMAN {
        return Some(values::language_marks(app).1.upright);
    }
    digits(key).map(|style| values::language_marks(app).0 == style)
}

/// Runs the entry `key`; `on` sets the roman alignment instead of switching it.
pub(crate) fn run(app: &mut PhotocraftApp, key: &str, on: Option<bool>) -> Result<Value, String> {
    if app.session.active().is_none() {
        return Err(tl!("No document is open.").into());
    }
    if let Some(style) = digits(key) {
        let name = digit_name(style);
        defaults::apply_to_layers(app, json!({ "digits": name }), None, |_| true)?;
        return Ok(json!({ "digits": name }));
    }
    if !is_enabled(app, key) {
        return Err(tl!("No vertical type layer is selected.").into());
    }
    let upright = on.unwrap_or(!values::language_marks(app).1.upright);
    set_upright_roman(app, upright)?;
    Ok(json!(upright))
}

/// Stands the roman text of the targeted vertical type upright, one character per em, or turns it along the column.
pub(super) fn set_upright_roman(app: &mut PhotocraftApp, upright: bool) -> Result<(), String> {
    defaults::apply_to_layers(app, json!({ "rotateRoman": !upright }), None, |t| t.orientation == Orientation::Vertical)
}

/// What the entries' checks read besides the document and the text edit: the next type's own settings, and whether a
/// chosen preset shows them in place of the selected layer's.
pub(crate) fn menu_facts(app: &PhotocraftApp) -> (Option<&str>, Option<bool>, bool) {
    let set = &app.ui.tool_options.type_style_defaults;
    (set.get("digits").and_then(Value::as_str), set.get("rotateRoman").and_then(Value::as_bool), super::chosen_preset::in_force(app))
}
