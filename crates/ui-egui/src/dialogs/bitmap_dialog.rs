//! Image › Mode › Bitmap… (#5559), laid out like Photoshop's dialog: Resolution (Input, read-only,
//! and Output, in pixels/inch or pixels/centimeter), Method (Use: 50% Threshold, Pattern Dither,
//! Diffusion Dither, Halftone Screen…, Custom Pattern) with the Custom Pattern picker over the
//! pattern library, live only for Custom Pattern and greyed otherwise (#29013). The Halftone Screen
//! settings (Frequency in lines/inch or lines/centimeter, Angle, Shape) are asked for in a second
//! dialog after OK, as in Photoshop ([`halftone_screen`], #28996), so choosing the method does not
//! change this dialog's size.
//!
//! It is the filter dialog of `image.mode.bitmap` with its own rows ([`params`]): the fields are
//! the command's params (`resolution` in pixels/inch), so OK, the live preview, `ui.dialog.set`
//! and `ui.dialog.confirm` work as for every filter dialog. The Halftone Screen settings are fields
//! without rows ([`defaults`]): the preview of Halftone Screen… shows the last used screen, and
//! OK with that method opens the second dialog on them instead of converting.

use craft::ui::patterns::form_dialogs::{DialogFields, FieldValue, HostedParamDialog, NumberUnit, Param, ParamKind};
use craft::ui::runtime::env::UnitKind;
use craft::ui::runtime::memory::{SaveKey, saved_value, set_saved_value};
use serde_json::Value;

use crate::PhotocraftApp;

pub(crate) mod halftone_screen;

pub(crate) const COMMAND: &str = "image.mode.bitmap";

/// Centimetres per inch.
const CM: f64 = 2.54;
/// The command's Output resolution range (pixels/inch).
const RESOLUTION: (f64, f64) = (1.0, 30_000.0);
/// The command's Halftone Screen frequency range (lines/inch).
const FREQUENCY: (f64, f64) = (1.0, 999.0);

const METHODS: [(&str, &str); 5] = [
    ("threshold", "50% Threshold"),
    ("pattern", "Pattern Dither"),
    ("diffusion", "Diffusion Dither"),
    ("halftone", "Halftone Screen…"),
    ("customPattern", "Custom Pattern"),
];

/// Photoshop's order of the Halftone Screen shapes.
const SHAPES: [(&str, &str); 6] =
    [("round", "Round"), ("diamond", "Diamond"), ("ellipse", "Ellipse"), ("line", "Line"), ("square", "Square"), ("cross", "Cross")];

fn input_resolution(app: &PhotocraftApp) -> f64 {
    app.session.active().map_or(72.0, |d| f64::from(d.doc.resolution_dpi))
}

/// Open defaults: Output starts at the document's resolution (Input, as in Photoshop), Custom
/// Pattern at the Patterns panel's pattern, and the Halftone Screen settings, which have no rows
/// here, at the ones last confirmed in the Halftone Screen dialog.
pub(crate) fn defaults(app: &PhotocraftApp, f: &mut DialogFields) {
    // One draw for this opening: every preview and OK show the same grain, and a recorded step does not keep it.
    let seed = photocraft_engine::filters_ext::fresh_seed();
    f.set(photocraft_engine::mode_cmds::BITMAP_DIALOG_SEED, FieldValue::Number(f64::from(seed)));
    f.set("resolution", FieldValue::Number(input_resolution(app)));
    let (frequency, angle, shape) = halftone_screen::last_used(app.ctx());
    f.set(halftone_screen::FREQUENCY_KEY, FieldValue::Number(frequency));
    f.set(halftone_screen::ANGLE_KEY, FieldValue::Number(angle));
    f.set(halftone_screen::SHAPE_KEY, FieldValue::Text(shape));
    match photocraft_engine::pattern_cmds::resolve(&app.session, "") {
        Some(p) => f.set("pattern", FieldValue::Text(p.id.to_string())),
        None => {
            f.remove("pattern");
        }
    };
}

/// Set while [`opening_recorded_step`] opens an editor.
fn recorded_step_flag() -> egui::Id {
    egui::Id::unique("bitmap recorded step")
}

/// Runs `open` as the opening of a recorded step's editor: a Bitmap dialog opened in it keeps no method on close, as its
/// method is the step's and not a choice made from the menu.
pub(crate) fn opening_recorded_step<T>(app: &mut PhotocraftApp, open: impl FnOnce(&mut PhotocraftApp) -> T) -> T {
    let ctx = app.ctx().clone();
    ctx.data_mut(|data| data.insert_temp(recorded_step_flag(), true));
    let opened = open(app);
    ctx.data_mut(|data| data.remove::<bool>(recorded_step_flag()));
    opened
}

/// Keeps the chosen method for the next opening however the dialog closes (#28997), except in the editor of a recorded
/// step (see [`opening_recorded_step`]). Only the method: the other values are remembered at OK alone, so it goes into
/// the dialog's saved values beside them.
pub(crate) fn keep_method_on_close(ctx: &egui::Context, dialog: HostedParamDialog) -> HostedParamDialog {
    if ctx.data(|data| data.get_temp::<bool>(recorded_step_flag())).unwrap_or(false) {
        return dialog;
    }
    dialog.on_close_values(|ctx, fields, _| {
        let Some(method) = fields.text("method") else { return };
        let key = SaveKey::named(crate::dialogs::params::memory_scope(COMMAND));
        let mut saved = saved_value::<Option<DialogFields>>(ctx, &key).unwrap_or_default();
        saved.set("method", FieldValue::Text(method.to_owned()));
        set_saved_value::<Option<DialogFields>>(ctx, &key, Some(saved));
    })
}

/// Gives the editor `form` of a recorded step the Halftone Screen settings of the step's `values`, which it has no
/// rows for: the settings the step names, and the command's defaults for the ones it leaves out or names outside what the
/// command accepts (a frequency of 1 to 999, an angle of -180 to 180, a listed shape).
/// The Halftone Screen dialog opens on them when the editor is confirmed.
pub(crate) fn keep_recorded_halftone(form: &mut HostedParamDialog, values: &Value) {
    use halftone_screen::{ANGLE_KEY, FACTORY, FREQUENCY_KEY, SHAPE_KEY};
    // A value the command would refuse or clamp (a hand-made or imported step's) falls back to the command's default.
    form.set_field(FREQUENCY_KEY, FieldValue::Number(halftone_screen::valid_frequency(values).unwrap_or(FACTORY.0)));
    form.set_field(ANGLE_KEY, FieldValue::Number(halftone_screen::valid_angle(values).unwrap_or(FACTORY.1)));
    form.set_field(SHAPE_KEY, FieldValue::Text(halftone_screen::valid_shape(values).unwrap_or(FACTORY.2).to_owned()));
}

/// The dialog's rows. The filter dialog's opener gives the dialog the Custom Pattern rows.
pub(crate) fn params(app: &PhotocraftApp) -> Vec<Param> {
    let input = input_resolution(app);
    let choice = |list: &[(&'static str, &'static str)]| -> Vec<(String, craft::ui::runtime::env::Label)> {
        list.iter().map(|(id, l)| (id.to_string(), tl!(l).into())).collect()
    };

    vec![
        Param::section(tl!("Resolution")),
        Param::read_only_text("inputResolution", tl!("Input:"), format!("{input} {}", tl!("Pixels/Inch"))),
        Param::number_with_units(
            "resolution",
            tl!("Output:"),
            input,
            1.0,
            3,
            vec![
                NumberUnit::new("ppi", UnitKind::PixelsPerInch, tl!("Pixels/Inch"), 1.0),
                NumberUnit::new("ppcm", UnitKind::PixelsPerCentimetre, tl!("Pixels/Centimeter"), CM),
            ],
        )
        .bounds(Some(RESOLUTION.0), Some(RESOLUTION.1)),
        Param::section(tl!("Method")),
        Param::new("method", tl!("Use:"), ParamKind::choice(choice(&METHODS), Some("diffusion".to_string()))),
        // Always in the dialog, as in the reference application: live only for Custom Pattern, greyed for the other methods
        // (#29013).
        Param::new("pattern", tl!("Custom Pattern:"), ParamKind::pattern(None)).enabled_when_in("method", ["customPattern"]),
    ]
}

#[cfg(test)]
mod cancel_memory_tests;
#[cfg(test)]
mod halftone_dialog_tests;
#[cfg(test)]
mod tests;

#[cfg(test)]
mod pattern_picker_tests;
