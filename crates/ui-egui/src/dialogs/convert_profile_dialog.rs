//! Presentation of the profile-conversion command in PhotoCraft's hosted form.

use craft::cms::{Builtin, ColorSpace};
use craft::ui::dialog::StackDialog;
use craft::ui::patterns::form_dialogs::{DialogFields, HostedParamDialog, Param, ParamKind};
use craft::ui::runtime::access::{Politeness, announce};
use craft::ui::runtime::env::Label;
use craft::ui::runtime::memory::{SaveKey, saved_value};
use photocraft_color::ColorMode;
use photocraft_engine::color_cmds::{ColorExt, mode_space};
use photocraft_engine::installed_profiles::InstalledProfile;

use crate::PhotocraftApp;

use super::{CONVERT_DITHER_ENABLED, CONVERT_FLATTEN_ENABLED, CONVERT_PROFILE, convert_profile_option_state};

const WORKING: [(ColorMode, &str); 3] = [(ColorMode::Rgb, "working-rgb"), (ColorMode::Cmyk, "working-cmyk"), (ColorMode::Grayscale, "working-gray")];
const LAB: &str = "lab-d50";
const OTHER: &str = "__otherProfiles";

/// Use the same Preview state as the checkbox and the automation field.
pub(crate) fn preview_shortcut(app: &mut PhotocraftApp, ctx: &egui::Context) {
    let Some(id) = app.top_dialog() else { return };
    let Some(dialog) = app.framework.dialogs.get_by_id::<HostedParamDialog>(id) else { return };
    if dialog.key() != Some(CONVERT_PROFILE) || !ctx.input_mut(|input| input.consume_key(egui::Modifiers::ALT, egui::Key::P)) {
        return;
    }
    let preview = !dialog.is_previewing();
    if app.framework.dialogs.set_json_field(ctx, id, "preview", serde_json::Value::Bool(preview)).is_ok() {
        let message = if preview { tl!("Preview on") } else { tl!("Preview off") };
        announce(ctx, message, Politeness::Polite);
        ctx.request_repaint();
    }
}

pub(super) fn params(app: &PhotocraftApp, spec: &str) -> Vec<Param> {
    let installed = photocraft_engine::installed_profiles::installed();
    // The adjustment-layer answer belongs to the confirmation rather than the form.
    let mut rows = Param::parse_list(spec);
    rows.retain(|row| row.key != "adjustmentLayers");
    let controls_follow_document = convert_profile_option_state(app).is_some();
    let source = app.session.active().map_or_else(
        || tl!("No document").to_owned(),
        |state| {
            if state.doc.mode == ColorMode::Lab {
                tl!("Lab Color").to_owned()
            } else {
                let description = &app.session.color().document_profile(&state.doc).description;
                if description.trim().is_empty() { tl!("Unnamed profile").to_owned() } else { description.to_owned() }
            }
        },
    );
    if let Some(row) = rows.iter_mut().find(|row| row.key == "profile") {
        let default = choice_default(&row.kind);
        *row = destination(default, &working_labels(app), &installed);
    }
    for row in rows.iter_mut() {
        row.label = match row.key.as_str() {
            "intent" => {
                row.kind = ParamKind::choice(
                    [
                        ("perceptual", tl!("Perceptual")),
                        ("saturation", tl!("Saturation")),
                        ("relative", tl!("Relative Colorimetric")),
                        ("absolute", tl!("Absolute Colorimetric")),
                    ]
                    .into_iter()
                    .map(|(id, label)| (id.to_owned(), Label::from(label)))
                    .collect(),
                    choice_default(&row.kind),
                );
                *row = row.clone().choice_submits_on_enter(true);
                tl!("Intent")
            }
            "bpc" => tl!("Use Black Point Compensation"),
            "dither" => {
                if controls_follow_document {
                    row.kind = ParamKind::bool(true);
                    *row = row.clone().enabled_when(CONVERT_DITHER_ENABLED, true);
                }
                tl!("Use Dither")
            }
            "flatten" => {
                if controls_follow_document {
                    *row = row.clone().enabled_when(CONVERT_FLATTEN_ENABLED, true).disabled_value(false);
                }
                tl!("Flatten to Preserve Appearance")
            }
            "rasterizePlaced" => tl!("Rasterize Placed"),
            _ => continue,
        }
        .into();
    }
    if let Some(destination) = rows.iter().position(|row| row.key == "profile") {
        rows.insert(destination + 1, Param::framed(tl!("Conversion Options")));
        rows.insert(destination, Param::framed(tl!("Destination Space")));
        rows.insert(destination, Param::read_only_text("__sourceProfile", tl!("Profile"), source));
        rows.insert(destination, Param::framed(tl!("Source Space")));
    }
    rows
}

/// Keep a destination chosen as "Working" by the old form in the current source mode.
pub(super) fn remembered_working(app: &PhotocraftApp) -> Option<&'static str> {
    let key = SaveKey::named(super::super::params::memory_scope(CONVERT_PROFILE));
    let saved = saved_value::<Option<DialogFields>>(app.ctx(), &key)?;
    (saved.text("profile") == Some("working")).then(|| working_id(app))
}

/// The former generic Working choice resolved against the source document's mode.
pub(crate) fn working_id(app: &PhotocraftApp) -> &'static str {
    let mode = app.session.active().map_or(ColorMode::Rgb, |state| state.doc.mode);
    match mode_space(mode) {
        ColorSpace::Cmyk => "working-cmyk",
        ColorSpace::Gray => "working-gray",
        ColorSpace::Lab => LAB,
        _ => "working-rgb",
    }
}

fn working_labels(app: &PhotocraftApp) -> [Label; 3] {
    std::array::from_fn(|index| {
        let name = [tl!("Working RGB - {profile}"), tl!("Working CMYK - {profile}"), tl!("Working Gray - {profile}")][index];
        let profile = app.session.color().working(WORKING[index].0);
        let description = if profile.description.trim().is_empty() { tl!("Unnamed profile") } else { &profile.description };
        Label::from(crate::i18n::fmt(name, &[("profile", description)]))
    })
}

pub(super) fn refresh_installed(rows: &mut [Param]) {
    let Some(row) = rows.iter_mut().find(|row| row.key == "profile") else { return };
    let ParamKind::Choice { options, .. } = &row.kind else { return };
    let [rgb, cmyk, gray, ..] = options.as_slice() else { return };
    let working = [rgb.1.clone(), cmyk.1.clone(), gray.1.clone()];
    *row = destination(choice_default(&row.kind), &working, &photocraft_engine::installed_profiles::installed());
}

fn choice_default(kind: &ParamKind) -> Option<String> {
    match kind {
        ParamKind::Choice { options, default, .. } => default.clone().or_else(|| options.first().map(|(id, _)| id.clone())),
        _ => None,
    }
}

type Choice = (String, Label);

fn builtins(profiles: impl IntoIterator<Item = Builtin>) -> impl Iterator<Item = Choice> {
    profiles.into_iter().map(|profile| (profile.id().to_owned(), profile.description().into()))
}

fn destination(default: Option<String>, working: &[Label; 3], installed: &[InstalledProfile]) -> Param {
    use Builtin::{AcesCg, AdobeRgbCompat, CoatedCmyk, CoatedFogra39, DisplayP3, LinearSrgb, ProPhotoCompat, Rec2020, SGray, Srgb};

    let mut options: Vec<_> = WORKING.into_iter().zip(working).map(|((_, id), label)| (id.to_owned(), label.clone())).collect();
    let mut separators = Vec::new();
    let mut append = |group: Vec<Choice>| {
        if !group.is_empty() {
            separators.push(options.len());
            options.extend(group);
        }
    };
    append(vec![(LAB.to_owned(), tl!("Lab Color").into())]);
    append(vec![(OTHER.to_owned(), tl!("Other").into())]);
    append(by_description(builtins([AdobeRgbCompat, DisplayP3, ProPhotoCompat, Srgb])));
    append(by_description(builtins([CoatedCmyk, CoatedFogra39])));
    append(builtins(Builtin::GRAY_WORKING_SPACES.into_iter().filter(|profile| *profile != SGray)).collect());

    let by_space = |space| {
        installed
            .iter()
            .filter(move |profile| profile.color_space == space && profile.is_destination())
            .map(|profile| (profile.path.clone(), profile.description.clone().into()))
    };
    append(by_description(builtins([AcesCg, LinearSrgb, Rec2020]).chain(by_space(ColorSpace::Rgb))));
    append(by_description(by_space(ColorSpace::Cmyk)));
    append(by_description(builtins([SGray]).chain(by_space(ColorSpace::Gray))));
    let row = Param::new("profile", tl!("Profile"), ParamKind::choice(options, default)).disabled_options([OTHER]).choice_submits_on_enter(true);
    separators.into_iter().fold(row, Param::separated_at)
}

fn by_description(choices: impl IntoIterator<Item = Choice>) -> Vec<Choice> {
    let mut choices: Vec<_> = choices.into_iter().collect();
    choices.sort_by_cached_key(|(id, name)| (name.as_str().to_lowercase(), id.clone()));
    choices
}

#[cfg(test)]
#[path = "convert_profile_layout_tests.rs"]
mod tests;
