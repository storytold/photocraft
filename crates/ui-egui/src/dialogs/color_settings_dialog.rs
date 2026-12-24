//! Edit › Color Settings, built as the reference application's dialog (#14227): the four groups
//! Working Spaces, Color Management Policies, Conversion Options and Advanced Controls, paired side
//! by side where the dialog has room, each with the reference's control names and in the reference's order. The controls
//! PhotoCraft's command has no parameter for (an Engine, scene-referred compensation) are left out,
//! not faked.
//!
//! The rows are built here rather than parsed from the command's params doc, so the captions are the
//! dialog's own words and the profile menus name their profiles by description, never by internal id.
//! The command's parameter ids stay what they are: [`crate::filter_dialog`] opens the dialog with these
//! rows in place of the parsed ones, so OK, `ui.dialog.set` and `ui.dialog.confirm`, the remembered
//! values, the Settings menu's bookkeeping (#14229), the policy greying (#14245), Load… and the
//! installed-profile refresh all stay the schema dialog's.
//!
//! Controls the reference dialog has no place for stay below its own: the Reset check box, the Monitor
//! Profile menu and the line naming the profile in use (#569). Engine and Settings-menu values the
//! reference measures in its own way keep today's controls.

use std::sync::{Arc, Mutex, PoisonError};

use craft::ui::contract::{Bind, Props as _, Show as _};
use craft::ui::patterns::form_dialogs::{FieldValue, Param, ParamKind};
use craft::ui::runtime::env::{Env, Label};
use craft::ui::runtime::focus::FocusRequest;
use craft::ui::text::{NumberField, RangeAlert};
use craft::ui::value_drag::SliderScale;
use photocraft_engine::color_cmds::{DEFAULT_MONITOR_DESATURATION, MAX_MONITOR_DESATURATION};
use photocraft_engine::installed_profiles::InstalledProfile;

use crate::PhotocraftApp;
use crate::filter_dialog::{
    COLOR_SETTINGS_COMMAND as COMMAND, color_settings_alert_id, color_settings_preset_row, color_settings_text_gamma_rows, installed_profile_choices,
};

/// The built-in working spaces each menu lists, in the params doc's order. An installed profile of the
/// same space follows them, by description (#6323).
const WORKING_RGB: [&str; 6] = ["srgb", "display-p3", "adobe-rgb-compat", "prophoto-compat", "linear-srgb", "rec2020"];
const WORKING_CMYK: [&str; 2] = ["coated-cmyk", "coated-fogra39"];
const WORKING_GRAY: [&str; 3] = ["dot-gain-20-compat", "sgray", "gray-gamma-2.2"];
/// The monitor profile menu: `auto` is the main display's profile, else a built-in RGB profile.
const MONITOR_PROFILES: [&str; 6] = ["auto", "srgb", "display-p3", "adobe-rgb-compat", "prophoto-compat", "rec2020"];
/// Blend Text Colors Using Gamma's range, as the params doc gives it (#14243); the rows replace it.
const GAMMA_MIN: f64 = 1.0;
const GAMMA_MAX: f64 = 3.0;
const GAMMA_DEFAULT: f64 = 1.45;
/// The Spot working space's dot gain, in percent at a 50 % dot, as the params doc gives it (#6787).
const SPOT_MIN: f64 = 0.0;
const SPOT_MAX: f64 = 49.0;
const SPOT_DEFAULT: f64 = 20.0;

/// A choice list from `(id, label)` pairs whose labels are already translated. Each caption is a
/// `tl!` of its own literal, so `cargo xtask i18n-coverage` lists it.
fn opts(list: Vec<(&'static str, &'static str)>) -> Vec<(String, Label)> {
    list.into_iter().map(|(id, label)| (id.to_owned(), Label::from(label))).collect()
}

/// The rendering intents, in the reference dialog's order; the ids are the command's.
fn intent_options() -> Vec<(String, Label)> {
    opts(vec![
        ("perceptual", tl!("Perceptual")),
        ("saturation", tl!("Saturation")),
        ("relative", tl!("Relative Colorimetric")),
        ("absolute", tl!("Absolute Colorimetric")),
    ])
}

/// The menu of a colour management policy, in the reference dialog's order. Only the last entry names
/// the space the policy converts to, as one whole caption per space so a translation can put its
/// own words in its own order.
fn policy_options(convert_caption: &'static str) -> Vec<(String, Label)> {
    opts(vec![("off", tl!("Off")), ("preserve", tl!("Preserve Embedded Profiles")), ("convert", convert_caption)])
}

/// A built-in profile id as the dialog names it: the profile's description, never the id (#14227).
/// An id no built-in has is a path the command also takes, and its own description came from
/// [`installed_profile_choices`]; a path that is gone shows as it is, so the row keeps the value.
fn profile_label(id: &str) -> Label {
    match craft::cms::Builtin::from_id(id) {
        Some(builtin) => Label::from(builtin.description()),
        None => Label::from(id.to_owned()),
    }
}

/// A menu of the built-in `ids` by description, then the profiles installed in the system that the
/// row `key` lists, by their descriptions too.
fn profile_options(ids: &[&str], key: &str, installed: &[InstalledProfile]) -> Vec<(String, Label)> {
    let mut options: Vec<(String, Label)> = ids.iter().map(|id| ((*id).to_owned(), profile_label(id))).collect();
    options.extend(installed_profile_choices(COMMAND, key, installed).into_iter().map(|(path, description)| (path, Label::from(description))));
    options
}

/// The Monitor Profile menu: `auto` reads as the reference's automatic choice, the rest as
/// [`profile_options`] names them.
fn monitor_options(installed: &[InstalledProfile]) -> Vec<(String, Label)> {
    let mut options = profile_options(&MONITOR_PROFILES, "monitorProfile", installed);
    if let Some((_, label)) = options.iter_mut().find(|(id, _)| id == "auto") {
        *label = Label::from(tl!("Auto"));
    }
    options
}

/// A menu row; `default` is the command's own default, the params doc's first entry.
fn choice(key: &'static str, label: &'static str, options: Vec<(String, Label)>, default: &str) -> Param {
    Param::new(key, label, ParamKind::choice(options, Some(default.to_owned())))
}

/// A check box row with the command's default ticked state.
fn check(key: &'static str, label: &'static str, default: bool) -> Param {
    Param::new(key, label, ParamKind::bool(default))
}

/// The rows of the dialog: the Settings menu on top, then the reference's four groups in its order,
/// then the controls that are PhotoCraft's own. `app` supplies the monitor line's cell.
pub(crate) fn rows(app: &PhotocraftApp) -> Vec<Param> {
    let installed = photocraft_engine::installed_profiles::installed();
    let mut list = vec![
        // The Settings menu (#14229): where the values came from, above the groups, as today.
        color_settings_preset_row(Label::from(tl!("Settings"))),
        Param::section(tl!("Working Spaces")),
        choice("workingRgb", tl!("RGB"), profile_options(&WORKING_RGB, "workingRgb", &installed), WORKING_RGB[0]),
        choice("workingCmyk", tl!("CMYK"), profile_options(&WORKING_CMYK, "workingCmyk", &installed), WORKING_CMYK[0]),
        choice("workingGray", tl!("Gray"), profile_options(&WORKING_GRAY, "workingGray", &installed), WORKING_GRAY[0]),
        // The reference's Spot entry is a menu of dot gains, which PhotoCraft has no list of yet; its
        // dot-gain field stays, under the reference's name for the row.
        Param::new("spotDotGain", tl!("Spot"), ParamKind::range(SPOT_MIN, SPOT_MAX, SPOT_DEFAULT, SliderScale::Linear)),
        Param::section(tl!("Color Management Policies")).beside(),
        choice("policyRgb", tl!("RGB"), policy_options(tl!("Convert to Working RGB")), "preserve"),
        choice("policyCmyk", tl!("CMYK"), policy_options(tl!("Convert to Working CMYK")), "preserve"),
        choice("policyGray", tl!("Gray"), policy_options(tl!("Convert to Working Gray")), "preserve"),
        Param::read_only_text("profileMismatches", Label::Empty, tl!("Profile Mismatches:")).full_width(),
        check("askOnMismatch", tl!("Ask When Opening"), true),
        check("askOnPaste", tl!("Ask When Pasting"), true),
        Param::read_only_text("missingProfiles", Label::Empty, tl!("Missing Profiles:")).full_width(),
        check("askOnMissing", tl!("Ask When Opening"), false),
        Param::section(tl!("Conversion Options")),
        choice("intent", tl!("Intent"), intent_options(), "relative"),
        check("bpc", tl!("Use Black Point Compensation"), true),
        check("dither", tl!("Use Dither (8-bit/channel images)"), true),
        Param::section(tl!("Advanced Controls")).beside(),
    ];
    // Desaturate Monitor Colors By, the first control of the group (#14244).
    list.extend(desaturate_rows());
    list.extend([
        Param::new("blendTextGamma", tl!("Blend Text Colors Using Gamma"), ParamKind::range(GAMMA_MIN, GAMMA_MAX, GAMMA_DEFAULT, SliderScale::Linear)),
        // PhotoCraft's own controls stand under the reference's groups, outside Advanced Controls.
        Param::section_end("photocraftControls"),
        check("reset", tl!("Reset"), false),
        choice("monitorProfile", tl!("Monitor Profile"), monitor_options(&installed), MONITOR_PROFILES[0]),
    ]);
    // The checkbox beside the gamma field, in place of the range row above (#14243).
    color_settings_text_gamma_rows(&mut list);
    // The monitor line: the cell holds the text each frame refreshes, which the build closure cannot read.
    let note = crate::monitor_status::note_cell(app);
    list.push(Param::custom("monitorNote", Label::Empty, move |ui, _, _| {
        let text = note.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).clone();
        ui.label(text)
    }));
    list
}

/// Desaturate Monitor Colors By's checkbox and field.
const DESATURATE_ON: &str = "desaturateMonitorColorsOn";
const DESATURATE: &str = "desaturateMonitorColors";

/// Where the move of the focus into the Desaturate field stands since the dialog opened.
#[derive(Clone, Copy)]
enum FieldFocus {
    /// The field is to take the focus at its next real draw.
    Pending,
    /// The field took the focus in this pass; the dialog's opening focus can still move it after the row draws.
    HeldSince(u64),
    /// No move to make.
    Done,
}

/// Desaturate Monitor Colors By (#14244): a checkbox (off by default) with a whole-percent field beside it (20 by
/// default) and "%". The field stays editable while the box is off, and a value typed into it checks the box. A value
/// typed past 0 to 100 is held to the closest end with the range alert ("An integer between 0 and 100 is required.
/// Closest value inserted."), a fraction rounds to the nearest whole percent and an emptied field puts its value
/// back. The field has the keyboard focus when the dialog opens.
fn desaturate_rows() -> [Param; 2] {
    let (max, default) = (f64::from(MAX_MONITOR_DESATURATION), f64::from(DEFAULT_MONITOR_DESATURATION));
    let label = Label::from(tl!("Desaturate Monitor Colors By"));
    let on = Param::new(DESATURATE_ON, label.clone(), ParamKind::bool(false)).beside_next();
    let focus = Arc::new(Mutex::new(FieldFocus::Pending));
    let field = Param::custom(DESATURATE, Label::Empty, move |ui, fields, _| {
        let value = fields.number(DESATURATE).filter(|v| v.is_finite()).unwrap_or(default);
        let mut focus = focus.lock().unwrap_or_else(PoisonError::into_inner);
        // A measuring run draws the row too but moves no focus: only a real draw asks for it.
        let take = !craft::ui::runtime::measure::active(ui.ctx()) && !matches!(*focus, FieldFocus::Done);
        let shown = ui
            .horizontal(|ui| {
                let field = NumberField::new(label.clone(), Bind::given(Some(value))).commit_decimals(0).range(0.0..=max).step(1.0);
                let shown = if take { field.request_focus(FocusRequest::Take) } else { field }.show(ui);
                ui.label(tl!("%"));
                shown
            })
            .inner;
        if take {
            let pass = ui.ctx().cumulative_pass_nr();
            *focus = match *focus {
                _ if !craft::ui::runtime::focus::is_focused(ui.ctx(), shown.edit.response.id) => FieldFocus::Pending,
                FieldFocus::HeldSince(since) if since < pass => FieldFocus::Done,
                FieldFocus::HeldSince(since) => FieldFocus::HeldSince(since),
                _ => FieldFocus::HeldSince(pass),
            };
        }
        if let Some(alert) = shown.out_of_range.clone() {
            ui.ctx().data_mut(|d| d.insert_temp::<Option<(RangeAlert, Env)>>(color_settings_alert_id(), Some((alert, Env::of(ui)))));
        }
        if let Some(v) = shown.edit.value().copied().flatten().filter(|v| v.is_finite()) {
            fields.set(DESATURATE, FieldValue::Number(v.round().clamp(0.0, max)));
            fields.set(DESATURATE_ON, FieldValue::Bool(true));
        }
        shown.edit.response.clone()
    })
    .opens_with(FieldValue::Number(default));
    [on, field]
}

#[cfg(test)]
#[path = "color_settings_desaturate_tests.rs"]
mod desaturate_tests;

#[cfg(test)]
#[path = "color_settings_layout_tests.rs"]
mod layout_tests;
