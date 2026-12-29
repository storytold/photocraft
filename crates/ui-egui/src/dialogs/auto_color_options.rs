//! Auto Color Correction Options (#25743): the dialog the Levels dialog's Options… button opens over it. It picks
//! the algorithm Auto runs with and the share of the samples each end leaves out; OK hands the options back to the
//! dialog that opened it, which runs Auto with them. The dialog itself changes nothing in the document.
//!
//! The Curves dialog's Options… (#14380) opens the same dialog: it knows nothing about Levels but [`levels_auto`].

use craft::behavior::NumberCodec;
use craft::imaging::ui::adjust::{Levels, ToneChannel, ToneSpace};
use craft::theme::Srgba;
use craft::ui::choice::{Checkbox, Radio, RadioGroup, Swatch};
use craft::ui::contract::{Bind, Props as _, Show as _, ShowContainer as _, TooltipSpec};
use craft::ui::dialog::{Alert, DialogId, DialogResult, DialogStack, StackDialog, dialog_id};
use craft::ui::display::{Shade, Text};
use craft::ui::form::Field;
use craft::ui::layout_components::Row;
use craft::ui::patterns::form_dialogs::FormDialog;
use craft::ui::runtime::env::{Env, UnitKind};
use craft::ui::sections::GroupBox;
use craft::ui::style::TypeRole;
use craft::ui::text::{NumberField, RangeAlert};
use photocraft_algo::tone::auto_levels;
use photocraft_doc::SampleType;
use photocraft_engine::prefs::{AutoAlgorithm as PrefAlgorithm, AutoColorOptions, Preferences};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::adjust_editors::EditorSetup;

/// The key earlier versions kept the saved defaults under in the preferences' dialog values. `dialogs::move_memories`
/// moves such an entry into the preference `autoColorOptions` ([`move_saved`]), which is where the defaults live now
/// (#28047): the engine's Auto Tone and Auto Contrast read its clips too.
pub(crate) const DEFAULTS: &str = "ui.autoColorOptions";
/// The share of the samples each end leaves out, in percent, when nothing else is saved (measured, #25743).
const DEFAULT_CLIP: f64 = 0.1;
/// The Clip fields' range in percent. The reference application's range was not measured (#25743); below 10 % the
/// two ends can never meet.
const CLIP_RANGE: std::ops::RangeInclusive<f64> = 0.0..=9.99;

/// The title of the Clip fields' range alert.
const ALERT_TITLE: &str = "PhotoCraft";

/// The algorithm Auto runs, in the dialog's order.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum AutoAlgorithm {
    /// Enhance Monochromatic Contrast: every channel alike, by the three histograms counted together.
    Monochromatic,
    /// Enhance Per Channel Contrast: each channel by its own histogram.
    PerChannel,
    /// Find Dark & Light Colors.
    DarkLight,
    /// Enhance Brightness and Contrast: what the Auto button runs.
    #[default]
    BrightnessContrast,
}

impl AutoAlgorithm {
    /// The algorithms, top to bottom.
    pub(crate) const ALL: [Self; 4] = [Self::Monochromatic, Self::PerChannel, Self::DarkLight, Self::BrightnessContrast];

    /// The radio button's label.
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Monochromatic => tl!("Enhance Monochromatic Contrast"),
            Self::PerChannel => tl!("Enhance Per Channel Contrast"),
            Self::DarkLight => tl!("Find Dark & Light Colors"),
            Self::BrightnessContrast => tl!("Enhance Brightness and Contrast"),
        }
    }

    /// The preference's name for the algorithm.
    fn to_pref(self) -> PrefAlgorithm {
        match self {
            Self::Monochromatic => PrefAlgorithm::Monochromatic,
            Self::PerChannel => PrefAlgorithm::PerChannel,
            Self::DarkLight => PrefAlgorithm::DarkLight,
            Self::BrightnessContrast => PrefAlgorithm::BrightnessContrast,
        }
    }

    fn from_pref(algorithm: PrefAlgorithm) -> Self {
        match algorithm {
            PrefAlgorithm::Monochromatic => Self::Monochromatic,
            PrefAlgorithm::PerChannel => Self::PerChannel,
            PrefAlgorithm::DarkLight => Self::DarkLight,
            PrefAlgorithm::BrightnessContrast => Self::BrightnessContrast,
        }
    }

    /// Whether the Clip values take part in the algorithm: all but Enhance Brightness and Contrast.
    fn clips(self) -> bool {
        self != Self::BrightnessContrast
    }
}

/// What the dialog edits and OK answers with.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct AutoOptions {
    /// The algorithm.
    pub(crate) algorithm: AutoAlgorithm,
    /// The share of the samples the dark end leaves out, in percent.
    pub(crate) clip_shadows: f64,
    /// The share of the samples the light end leaves out, in percent.
    pub(crate) clip_highlights: f64,
    /// Save as defaults: OK keeps the options for the next opening.
    pub(crate) save_as_defaults: bool,
}

impl Default for AutoOptions {
    fn default() -> Self {
        Self { algorithm: AutoAlgorithm::default(), clip_shadows: DEFAULT_CLIP, clip_highlights: DEFAULT_CLIP, save_as_defaults: false }
    }
}

impl AutoOptions {
    /// The options with the Clip values inside their range; a value that is no number goes back to the default.
    fn normalized(mut self) -> Self {
        for clip in [&mut self.clip_shadows, &mut self.clip_highlights] {
            *clip = if clip.is_finite() { clip.clamp(*CLIP_RANGE.start(), *CLIP_RANGE.end()) } else { DEFAULT_CLIP };
        }
        self
    }

    /// The shares 0..=1 the two ends leave out.
    fn clip_shares(&self) -> [f64; 2] {
        [self.clip_shadows / 100.0, self.clip_highlights / 100.0]
    }
}

/// The red, green and blue histograms of the dialog's target with the rows of its composite, red, green and blue
/// channels, when it edits all of an RGB image and its histograms hold a sample.
struct RgbInput {
    histograms: [[u32; 256]; 3],
    composite: usize,
    channels: [usize; 3],
}

/// The rows and histograms of an RGB image's channels, whether or not the histograms hold a sample.
fn rgb_rows(setup: &EditorSetup) -> Option<RgbInput> {
    let listed = setup.channels.as_slice();
    let at = |wanted: ToneChannel| listed.iter().position(|channel| *channel == wanted);
    let composite = at(ToneChannel::Composite(ToneSpace::Rgb))?;
    let channels = [at(ToneChannel::Red)?, at(ToneChannel::Green)?, at(ToneChannel::Blue)?];
    let of = |row: usize| setup.histograms.get(row).copied();
    let histograms = [of(channels[0])?, of(channels[1])?, of(channels[2])?];
    Some(RgbInput { histograms, composite, channels })
}

fn rgb_input(setup: &EditorSetup) -> Option<RgbInput> {
    rgb_rows(setup).filter(|input| input.histograms.iter().any(Levels::has_samples))
}

/// Whether `setup` shows all of an RGB image that has no pixel to measure (a target or selection without pixels):
/// no algorithm runs then, for another reason than the colour mode.
fn rgb_without_samples(setup: &EditorSetup) -> bool {
    rgb_rows(setup).is_some() && rgb_input(setup).is_none()
}

/// Whether Auto can run `algorithm` over what `setup` shows. The algorithms measure the red, green and blue
/// histograms of an RGB image. Enhance Brightness and Contrast follows #25741, which measured 8-bit documents only,
/// and Find Dark & Light Colors needs the pixels themselves, which the Levels dialog does not hand to Auto yet.
pub(crate) fn supported(setup: &EditorSetup, algorithm: AutoAlgorithm) -> bool {
    rgb_input(setup).is_some()
        && match algorithm {
            AutoAlgorithm::Monochromatic | AutoAlgorithm::PerChannel => true,
            AutoAlgorithm::BrightnessContrast => setup.depth == SampleType::U8,
            AutoAlgorithm::DarkLight => false,
        }
}

/// The error of an `algorithm` that cannot run for the target.
fn refusal(algorithm: AutoAlgorithm) -> String {
    crate::i18n::fmt(tl!("{algorithm} is not supported here yet."), &[("algorithm", algorithm.label())])
}

/// Whether `status` is the error [`levels_auto`] gives for an algorithm that cannot run.
pub(crate) fn is_refusal(status: &str) -> bool {
    AutoAlgorithm::ALL.into_iter().any(|algorithm| refusal(algorithm) == status)
}

/// The Levels rows Auto sets with `options` over `levels` (one row per channel of `setup`): the algorithm's rows get
/// its inputs, and the inputs of the other rows of the composite, red, green and blue channels go back to
/// 0 / 1.00 / 255, so the result is the algorithm's correction of the image and not that over an earlier Auto. This
/// replaces every input of those four rows, the ones the user set by hand included, and with every algorithm:
/// Enhance Brightness and Contrast here resets the channel rows too, where the Auto button, which runs the same
/// analysis, writes only the shown row. The outputs stay, as with the Auto button. An algorithm that cannot run here is an error and changes nothing.
pub(crate) fn levels_auto(setup: &EditorSetup, options: &AutoOptions, levels: &[Levels]) -> Result<Vec<Levels>, String> {
    let unsupported = || refusal(options.algorithm);
    let input = rgb_input(setup).filter(|_| supported(setup, options.algorithm)).ok_or_else(unsupported)?;
    let mut rows = levels.to_vec();
    let mut set = |row: usize, (black, gamma, white): (f64, f64, f64)| {
        if let Some(levels) = rows.get_mut(row) {
            (levels.in_black, levels.gamma, levels.in_white) = (black, gamma, white);
        }
    };
    const IDENTITY: (f64, f64, f64) = (0.0, 1.0, 255.0);
    let ends = |histograms: &[[u32; 256]]| {
        auto_levels::contrast_ends(histograms, options.clip_shares()).map_or(IDENTITY, |(black, white)| (f64::from(black), 1.0, f64::from(white)))
    };
    let (composite, channels) = match options.algorithm {
        AutoAlgorithm::Monochromatic => (ends(&input.histograms), [IDENTITY; 3]),
        AutoAlgorithm::PerChannel => (IDENTITY, [0, 1, 2].map(|i| ends(&input.histograms[i..=i]))),
        AutoAlgorithm::BrightnessContrast => {
            let found = auto_levels::brightness_contrast(&input.histograms);
            ((f64::from(found.in_black), f64::from(found.gamma), f64::from(found.in_white)), [IDENTITY; 3])
        }
        AutoAlgorithm::DarkLight => return Err(unsupported()),
    };
    set(input.composite, composite);
    for (row, inputs) in input.channels.into_iter().zip(channels) {
        set(row, inputs);
    }
    Ok(rows)
}

/// The options the dialog opens with and Levels › Auto runs with: the saved defaults (the preference
/// `autoColorOptions`), which are the reference application's until Save as defaults keeps others.
pub(crate) fn saved(app: &PhotocraftApp) -> AutoOptions {
    let saved = &app.session.prefs().auto_color_options;
    let options = AutoOptions {
        algorithm: AutoAlgorithm::from_pref(saved.algorithm),
        clip_shadows: saved.clip_shadows,
        clip_highlights: saved.clip_highlights,
        save_as_defaults: false,
    };
    options.normalized()
}

/// The preference that keeps `options` (Save as defaults), the Clip values rounded to two decimals as the fields show
/// them.
fn to_pref(options: &AutoOptions) -> AutoColorOptions {
    let options = options.clone().normalized();
    let two_decimals = |clip: f64| ((clip * 100.0).round() / 100.0).clamp(*CLIP_RANGE.start(), *CLIP_RANGE.end());
    AutoColorOptions {
        algorithm: options.algorithm.to_pref(),
        clip_shadows: two_decimals(options.clip_shadows),
        clip_highlights: two_decimals(options.clip_highlights),
    }
}

/// Keeps `options` as the defaults (Save as defaults): the next opening, the next Levels › Auto, and Image › Auto Tone
/// and Auto Contrast use them.
fn save(app: &mut PhotocraftApp, options: &AutoOptions) {
    let kept = to_pref(options);
    app.session.prefs.edit(|prefs| prefs.auto_color_options = kept);
}

/// Moves the defaults an earlier version saved as a dialog memory ([`DEFAULTS`]) into the preference, once, at the
/// start of the app. An entry that does not read leaves the preference as it is; either way the old entry goes.
pub(crate) fn move_saved(prefs: &mut Preferences) {
    let Some(old) = prefs.dialogs.remove(DEFAULTS) else { return };
    if let Ok(options) = serde_json::from_value::<AutoOptions>(old) {
        prefs.auto_color_options = to_pref(&options);
    }
}

/// The saved options Levels › Auto runs with in place of its own analysis (#28047): only an algorithm with Clip values
/// that Auto can run over what `setup` shows. Enhance Brightness and Contrast is what the button runs anyway, and an
/// algorithm that cannot run here leaves the button's result.
pub(crate) fn auto_button_options(app: &PhotocraftApp, setup: &EditorSetup) -> Option<AutoOptions> {
    let options = saved(app);
    (options.algorithm.clips() && supported(setup, options.algorithm)).then_some(options)
}

/// The Auto Color Correction Options dialog.
pub(crate) struct AutoOptionsDialog {
    /// The dialog that opened it and gets its answer.
    parent: DialogId,
    options: AutoOptions,
    /// Which of [`AutoAlgorithm::ALL`] Auto can run for the parent's target.
    available: [bool; 4],
    /// The parent's target is an RGB image without a pixel to measure, which is why nothing is available.
    empty: bool,
    /// A Clip value typed past the range, until the host shows its alert ([`take_range_alert`]).
    range_alert: Option<PastRange>,
}

/// What the range alert of a Clip field says: the number typed, the one kept and the range.
struct PastRange {
    typed: f64,
    kept: f64,
    range: std::ops::RangeInclusive<f64>,
}

impl AutoOptionsDialog {
    fn is_available(&self, algorithm: AutoAlgorithm) -> bool {
        AutoAlgorithm::ALL.iter().zip(self.available).any(|(each, on)| *each == algorithm && on)
    }
}

impl StackDialog for AutoOptionsDialog {
    type Result = (DialogId, AutoOptions);

    fn id(&self) -> DialogId {
        dialog_id("photocraft.autoColorOptions")
    }

    fn show(&mut self, ui: &mut egui::Ui, _stack: &DialogStack) -> Option<DialogResult<Self::Result>> {
        let runs = self.is_available(self.options.algorithm);
        let (available, empty) = (self.available, self.empty);
        let mut form = FormDialog::new(tl!("Auto Color Correction Options").to_string(), Bind::bound(&mut self.options)).alt_resets(false).ok_enabled(runs);
        if !runs {
            form = form.ok_reason(tl!("Choose an algorithm that is available").to_string());
        }
        let mut past_range = None;
        let shown = form.show(ui, |ui, _, options| {
            past_range = body(ui, options, available, empty);
            // OK and Enter wait in the pass a typed Clip value past the range was held to it: the Enter that left the
            // field shows the range alert over the open dialog rather than also answering OK.
            past_range.is_none()
        });
        if let Some(alert) = past_range {
            self.range_alert = Some(PastRange { typed: alert.typed, kept: alert.kept, range: alert.range });
        }
        match (shown.accepted, shown.closed) {
            (Some(options), _) => Some(DialogResult::Ok((self.parent, options.normalized()))),
            (None, Some(_)) => Some(DialogResult::Cancel),
            (None, None) => None,
        }
    }

    fn confirm(&mut self, _ctx: &egui::Context) -> Option<Self::Result> {
        self.is_available(self.options.algorithm).then(|| (self.parent, self.options.clone().normalized()))
    }

    fn json_fields(&self) -> Option<Value> {
        let mut fields = serde_json::to_value(&self.options).ok()?;
        let names = ["monochromatic", "perChannel", "darkLight", "brightnessContrast"];
        fields["available"] = json!(names.iter().zip(self.available).filter(|(_, on)| *on).map(|(name, _)| *name).collect::<Vec<_>>());
        Some(fields)
    }

    fn set_json_field(&mut self, ctx: &egui::Context, field: &str, value: Value) -> Result<(), String> {
        let mut options = self.options.clone();
        match field {
            "algorithm" => {
                options.algorithm = serde_json::from_value(value).map_err(|_| "`algorithm` is monochromatic, perChannel, darkLight or brightnessContrast")?;
                if !self.is_available(options.algorithm) {
                    return Err(format!("{} is not supported here yet", options.algorithm.label()));
                }
            }
            "clipShadows" | "clipHighlights" => {
                let clip = value.as_f64().filter(|clip| CLIP_RANGE.contains(clip)).ok_or_else(|| format!("`{field}` is a percentage from 0 to 9.99"))?;
                if field == "clipShadows" {
                    options.clip_shadows = clip;
                } else {
                    options.clip_highlights = clip;
                }
            }
            "saveAsDefaults" => options.save_as_defaults = value.as_bool().ok_or("`saveAsDefaults` is true or false")?,
            _ => return Err(format!("the Auto Color Correction Options dialog has no field `{field}`")),
        }
        self.options = options;
        ctx.request_repaint();
        Ok(())
    }
}

/// The dialog's controls, top to bottom, and the range alert of a Clip value typed past its range in this pass.
fn body(ui: &mut egui::Ui, options: &mut AutoOptions, available: [bool; 4], empty: bool) -> Option<RangeAlert> {
    let unsupported = tl!("Not supported yet.");
    GroupBox::new(tl!("Algorithms"), None).show(ui, |ui, _| {
        let group = RadioGroup::new(tl!("Algorithms"), Bind::given(options.algorithm)).show(ui, |ui, _| {
            for (algorithm, on) in AutoAlgorithm::ALL.into_iter().zip(available) {
                Radio::new(algorithm).label(algorithm.label()).enabled(on).tooltip(TooltipSpec::new(algorithm.label()).disabled_text(unsupported)).show(ui);
            }
        });
        if let Some(&picked) = group.output.value() {
            options.algorithm = picked;
        }
        // Snap Neutral Midtones has no algorithm here yet: it stays off and greyed with every algorithm.
        Checkbox::new(Bind::given(false))
            .label(tl!("Snap Neutral Midtones"))
            .enabled(false)
            .tooltip(TooltipSpec::new(tl!("Snap Neutral Midtones")).disabled_text(unsupported))
            .show(ui);
    });

    let clips = options.algorithm.clips();
    let mut past_range = None;
    GroupBox::new(tl!("Target Colors & Clipping"), None).show(ui, |ui, _| {
        let codec = NumberCodec::new(Env::of(ui).units().reader(Some(UnitKind::Percent)), 2);
        // The target colours are shown, not edited: Auto here always aims at black, middle gray and white.
        let mut target = |ui: &mut egui::Ui, label: &'static str, gray: f32, mut clip: Option<(&'static str, &mut f64)>| {
            Row::new().show(ui, |ui, _| {
                Field::new(label).show(ui, |ui, _| {
                    Swatch::new(label, Srgba::from_rgb_array([gray; 3])).enabled(false).tooltip(TooltipSpec::new(label).disabled_text(unsupported)).show(ui)
                });
                if let Some((name, value)) = clip.as_mut() {
                    let name = *name;
                    // The two fields share the caption "Clip:"; each one's name goes on with its end, so they read apart.
                    let shade = if clips { Shade::Muted } else { Shade::Faint };
                    Text::new(tl!("Clip:")).shade(shade).role(TypeRole::Label).show(ui);
                    let field = NumberField::named(name, Bind::given(**value))
                        .id_salt(name)
                        .range(CLIP_RANGE)
                        .step(0.01)
                        .commit_decimals(2)
                        .codec(codec.clone())
                        .enabled(clips)
                        .tooltip(TooltipSpec::new(tl!("Minimum: 0, Maximum: 9.99")))
                        .show(ui);
                    if let Some(alert) = &field.out_of_range {
                        past_range = Some(alert.clone());
                    }
                    if let Some(&typed) = field.value() {
                        **value = typed;
                    }
                }
            });
        };
        target(ui, tl!("Shadows"), 0.0, Some((tl!("Clip shadows"), &mut options.clip_shadows)));
        target(ui, tl!("Midtones"), 0.5, None);
        target(ui, tl!("Highlights"), 1.0, Some((tl!("Clip highlights"), &mut options.clip_highlights)));
    });

    Checkbox::new(Bind::bound(&mut options.save_as_defaults)).label(tl!("Save as defaults")).show(ui);
    let note = if available.iter().any(|on| *on) {
        tl!("Greyed options are not supported yet. OK runs Auto with the chosen algorithm.")
    } else if empty {
        tl!("Auto has nothing to measure: the target has no pixels.")
    } else {
        tl!("Auto can't measure this image: its algorithms need all channels of an RGB image.")
    };
    Text::new(note).shade(Shade::Faint).role(TypeRole::Caption).show(ui);
    past_range
}

/// Opens the dialog over `parent` with the saved defaults, for the algorithms `setup` lets Auto run. The selection
/// opens on the saved algorithm, or the first available one when that cannot run here.
pub(crate) fn open(app: &mut PhotocraftApp, parent: DialogId, setup: &EditorSetup) -> DialogId {
    let available = AutoAlgorithm::ALL.map(|algorithm| supported(setup, algorithm));
    let mut options = saved(app);
    let runs = |wanted: AutoAlgorithm| AutoAlgorithm::ALL.iter().zip(available).any(|(each, on)| *each == wanted && on);
    if !runs(options.algorithm)
        && let Some(first) = AutoAlgorithm::ALL.into_iter().find(|each| runs(*each))
    {
        options.algorithm = first;
    }
    app.framework.dialogs.open_child(AutoOptionsDialog { parent, options, available, empty: rgb_without_samples(setup), range_alert: None }, parent)
}

/// Shows the alert of a Clip value typed past its range, as a child of the options dialog (#28045).
/// The reference words the range as plain numbers with two decimals ("A number between 0.00 and 9.99"), without the
/// percent sign the field shows.
pub(crate) fn take_range_alert(app: &mut PhotocraftApp) {
    let Some(dialog) = app.framework.dialogs.get_mut::<AutoOptionsDialog>() else { return };
    let Some(past) = dialog.range_alert.take() else { return };
    let parent = dialog.id();
    let mut alert = RangeAlert::new(past.typed, past.kept, past.range);
    alert.decimals = 2..=2;
    let ctx = app.ctx().clone();
    let alert = Alert::range(ALERT_TITLE, &alert, &Env::of_root(&ctx));
    // Over the options dialog, which stays open under it.
    let _ = super::alerts::show_under(app, alert, Some(parent));
}

/// The options an OK of the dialog `parent` opened answered with, once; Save as defaults is stored on the way.
pub(crate) fn answer_for(app: &mut PhotocraftApp, parent: DialogId) -> Option<AutoOptions> {
    let open_for_other = app.framework.dialogs.get::<AutoOptionsDialog>().is_some_and(|dialog| dialog.parent != parent);
    if open_for_other {
        return None;
    }
    let DialogResult::Ok((asked, options)) = app.framework.dialogs.take::<AutoOptionsDialog>()? else { return None };
    if options.save_as_defaults {
        save(app, &options);
    }
    (asked == parent).then_some(options)
}

#[cfg(test)]
#[path = "auto_clip_range_alert_tests.rs"]
mod auto_clip_range_alert_tests;
