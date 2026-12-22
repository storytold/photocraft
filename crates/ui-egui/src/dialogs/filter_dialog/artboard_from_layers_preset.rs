//! Artboard from Layers' Preset menu (#14575): Custom, then the artboard presets New Artboard offers. Picking one fills
//! Width and Height with its size; changing either afterwards shows Custom again. OK sends the menu's entry as `preset`.
//!
//! [`reconcile`] follows each pass of the dialog host and each `ui.dialog.set`, so a confirm that follows a script's set
//! sends the same values a draw would have shown.

use craft::ui::dialog::dialog_id;
use craft::ui::patterns::form_dialogs::{FieldValue, HostedParamDialog, Param, ParamKind};
use craft::ui::runtime::env::Label;
use photocraft_engine::artboard_cmds::PRESETS;

use crate::PhotocraftApp;

pub(super) const COMMAND: &str = "layer.new.artboardFromLayers";
/// The row's key, and the command param it sends.
pub(crate) const KEY: &str = "preset";
/// The menu entry the Width and Height last took their values from (or showed on opening).
const APPLIED: &str = "__presetApplied";

/// Keeps a selected preset and its dimensions in step for hosted forms that reuse this menu.
/// The same derivation is used by Artboard and Artboard from Layers.
pub(crate) fn derive(fields: &mut craft::ui::patterns::form_dialogs::DialogFields) {
    let preset = fields.text(KEY).unwrap_or_default().to_owned();
    let shown = (fields.int("width"), fields.int("height"));
    let applied = fields.text(APPLIED).unwrap_or_default().to_owned();
    if preset != applied {
        if let Some((w, h)) = size_of(&preset) {
            fields.set("width", FieldValue::Number(w as f64));
            fields.set("height", FieldValue::Number(h as f64));
        }
        fields.set(APPLIED, FieldValue::Text(preset));
    } else if let Some((w, h)) = size_of(&preset)
        && shown != (Some(w), Some(h))
    {
        fields.set(KEY, FieldValue::Text(String::new()));
        fields.set(APPLIED, FieldValue::Text(String::new()));
    }
}

/// The Preset row, in place of the spec's plain text: Custom first, then the presets New Artboard lists, with a
/// separator before each group (#25790).
pub(crate) fn row(label: Label) -> Param {
    let mut options = vec![(String::new(), Label::from(tl!("Custom")))];
    options.extend(PRESETS.iter().map(|p| (p.name.to_owned(), Label::from(crate::i18n::t(p.name).to_owned()))));
    let row = Param::new(KEY, label, ParamKind::choice(options, Some(String::new())));
    // Option 0 is Custom, so preset `i` is option `i + 1`.
    PRESETS.iter().enumerate().filter(|(_, p)| p.starts_group).fold(row, |row, (i, _)| row.separated_at(i + 1))
}

/// The size of the preset named `name`.
fn size_of(name: &str) -> Option<(i64, i64)> {
    PRESETS.iter().find(|p| p.name == name).map(|p| (i64::from(p.width), i64::from(p.height)))
}

/// Keeps Preset and the size fields in step: a newly picked preset fills them, a changed size shows Custom.
pub(crate) fn reconcile(app: &mut PhotocraftApp) {
    let Some(dialog) = app.framework.dialogs.get_mut_by_id::<HostedParamDialog>(dialog_id(COMMAND)) else { return };
    let mut fields = dialog.fields().clone();
    derive(&mut fields);
    for key in ["width", "height", KEY, APPLIED] {
        let changed = fields.get(key) != dialog.fields().get(key);
        if changed && let Some(value) = fields.get(key).cloned() {
            dialog.set_field(key, value);
        }
    }
}

#[cfg(test)]
#[path = "artboard_from_layers_preset_tests.rs"]
mod tests;
