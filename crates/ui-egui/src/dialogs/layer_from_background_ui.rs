//! Layer › New › Layer from Background… (#14819): the New Layer dialog without its neutral-fill row, as in the
//! reference application. Name and Color, the clipping checkbox (always greyed and off: nothing lies below a
//! Background), Mode and Opacity; OK runs `layer.new.layerFromBackground` with them. The menu entry, the Layers panel's
//! menus and a plain double-click on the Background row open it; ⌥-double-click and the lock icon convert at once.
//! The values are not remembered: each opening starts from the defaults.

use craft::ui::contract::Bind;
use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::{DialogFields, Param, ParamDialog, ParamKind, ParamResult};
use craft::ui::runtime::env::Label;
use photocraft_doc::LabelColor;
use serde_json::{Value, json};

use super::new_layer_ui;
use crate::PhotocraftApp;
use crate::dialogs::params;

/// The command the dialog stands for; it is also the dialog's key.
pub const COMMAND: &str = "layer.new.layerFromBackground";

/// Whether the hosted dialog with `key` is this one.
pub(crate) fn owns(key: &str) -> bool {
    key == COMMAND
}

/// Open the dialog for the active document, with the name the converted Background would get.
pub fn open(app: &mut PhotocraftApp) -> Result<DialogId, String> {
    // Where the command is greyed (no Background) the dialog opens nothing and says why, as the menu entry is greyed.
    if let Some(why) = app.session.disabled_reason(COMMAND) {
        return Err(why);
    }
    let doc = &app.session.active().ok_or("no document open")?.doc;
    // The command's own default: an empty Name gives the same name.
    let name = photocraft_engine::extra_cmds::layer_from_background_name(doc);
    let mode_row = new_layer_ui::layer_mode_param(doc).not_remembered();
    Ok(params::open_param_unsaved(app, COMMAND, DialogFields::new(), Value::Null, move |fields: &mut DialogFields| {
        let rows = vec![
            Param::new("name", tl!("Name:"), ParamKind::text(name.clone())).select_on_focus().beside_next(),
            color_row(),
            Param::new("clipToPrevious", tl!("Use Previous Layer to Create Clipping Mask"), ParamKind::bool(false)).disabled(),
            mode_row.clone(),
            new_layer_ui::layer_opacity_param(),
        ];
        ParamDialog::command(COMMAND, tl!("New Layer"), rows).values(Bind::bound(fields))
    }))
}

/// The Color row: the colour tags, the first reading None with a separator after it, as in the reference
/// application's dialog (the Layers panel's menus name it No Color).
fn color_row() -> Param {
    let options = LabelColor::ALL
        .into_iter()
        .map(|c| (c.id().to_string(), Label::from(if c == LabelColor::None { tl!("None") } else { crate::layer_menu_ui::color_name(c) })))
        .collect();
    Param::new("color", tl!("Color:"), ParamKind::choice(options, Some(LabelColor::None.id().to_string()))).separated_at(1)
}

/// OK: converts the Background with the values the dialog holds.
pub(crate) fn run(app: &mut PhotocraftApp, _ctx: &egui::Context, result: ParamResult) {
    let result = app.run(COMMAND, params(&result.fields));
    super::alerts::report(app, result);
}

/// The `layer.new.layerFromBackground` params the dialog stands for (opacity is a percentage in the dialog). An empty
/// Name is left out, so the command gives its default name.
pub fn params(f: &DialogFields) -> Value {
    let base = new_layer_ui::params(f);
    let mut p = json!({
        "color": f.text("color").and_then(LabelColor::from_id).unwrap_or_default().id(),
        "mode": base["mode"],
        "opacity": base["opacity"],
    });
    if let Some(name) = base.get("name") {
        p["name"] = name.clone();
    }
    p
}

#[cfg(test)]
#[path = "layer_from_background_dialog_tests.rs"]
mod layer_from_background_dialog_tests;
