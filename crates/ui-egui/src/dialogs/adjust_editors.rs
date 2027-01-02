//! One editor per adjustment kind, shared by the adjustment-layer Properties panel and the Image › Adjustments
//! dialogs (`adjust_dialog`).
//!
//! Every kind edits an [`AdjustValue`] with its framework editor (`craft::imaging::ui::adjust`, Gradient Map in
//! `craft::draw`). [`editor`] returns the one function a host calls each pass: it shows the editor, writes the edit
//! into the value, and returns the edit's events (Properties reads the phase and gesture of one drag from them) with
//! what the editor asks of the app ([`AdjustAsk`]). The engine's params convert to and from the value in [`values`].
//! Color Lookup keeps its editor in `adjust_ui`.
//!
//! The function reads no input and drains no queue: a second pass in one frame shows the value as the first left it and
//! reports only its own events and asks.

use photocraft_engine::presets::PresetsExt;
use std::sync::Arc;

use craft::behavior::{EditEvent, EditEvents, IconId, Mixed, NumberCodec};
use craft::color_ui::ui::gradient::{ColorStop, GradientStops};
use craft::draw::ui::gradient::{GradientGroup, GradientItem, GradientMap, GradientMapEditor, GradientMapOutput};
use craft::imaging::ui::adjust::{
    AdjustDialogCx, AdjustField, AdjustSliders, AdjustWords, BlackWhite, BrightnessContrast, BrightnessContrastEditor, ChannelMixer, ChannelMixerEditor,
    ColorBalance, ColorBalanceEditor, ColorBalanceTone, CurvesPanel, HueSaturation, HueSaturationEditor, Levels, LevelsClip, LevelsPanel, PhotoFilter,
    PhotoFilterEditor, SelectiveColor, SelectiveColorEditor, ThresholdEditor, ToneChannel, ToneChannels, ToneCurves, ToneSpace,
};
use craft::imaging::ui::histogram::{ChannelColor, HistogramData};
use craft::theme::Srgba;
use craft::ui::buttons::{IconButton, PopupMark, ToggleButton};
use craft::ui::choice::Checkbox;
use craft::ui::contract::{Bind, Entry, FieldLayout, PopupKind, Props as _, Show as _, ShowContainer as _, SideLabel, TooltipSpec, Trigger};
use craft::ui::form::{AfterSlider, Field, FieldGroup, SliderField};
use craft::ui::layout_components::Row;
use craft::ui::menu::Menu;
use craft::ui::runtime::env::{Env, Label, UnitKind, WheelScope, with_env};
use craft::ui::runtime::requests::ColorRequest;
use craft::ui::style::DataChannel;
use craft::ui::text::NumberField;
use craft::ui::value_drag::Slider;
use egui::Ui;
use photocraft_doc::{LayerId, SampleType};
use photocraft_engine::adjust_params::HUE_RANGES;
use photocraft_engine::presets::gradients::StopColor;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::PhotocraftApp;

pub(crate) mod black_white_presets;
pub(crate) mod channel_keys;
mod session;
pub mod values;

#[cfg(test)]
mod curves_preset_menu_tests;

pub(crate) use session::{PropertiesAdjust, controls_below_id, layer_key, show_live};
pub use session::{layer_editor, layer_reset};

/// Kinds with an Image › Adjustments dialog edited here (Color Lookup has its own editor in `adjust_ui`; Invert has
/// none). Grain, a layer only, is edited here in the Properties panel alone.
pub const KINDS: [&str; 14] = [
    "brightnessContrast",
    "levels",
    "curves",
    "exposure",
    "vibrance",
    "hueSaturation",
    "colorBalance",
    "blackWhite",
    "photoFilter",
    "channelMixer",
    "posterize",
    "threshold",
    "gradientMap",
    "selectiveColor",
];

/// Whether `kind` has an editor here.
pub fn has_editor(kind: &str) -> bool {
    KINDS.contains(&kind)
}

/// The request key of Black & White's tint colour well (the framework editor's).
const BLACK_WHITE_TINT_KEY: &str = "blackWhite.tint";
/// The request key of Photo Filter's colour swatch (the framework editor's).
const PHOTO_FILTER_COLOR_KEY: &str = "photoFilter.color";
/// The request key prefix of a Gradient Map stop's colour; the stop's index follows. The stop bar's own key names no
/// stop, so the editor function rewrites it to this.
const GRADIENT_STOP_KEY: &str = "gradientMap.stop.";

/// The value an adjustment editor edits: one struct variant per kind, tagged with the kind's name, so the dialog's
/// automation fields replace one top-level key (`kind` and the variant's fields).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum AdjustValue {
    /// Brightness/Contrast.
    BrightnessContrast {
        /// The value.
        value: BrightnessContrast,
    },
    /// Levels: one per channel of the editor's [`ToneChannels`].
    Levels {
        /// The levels, by channel.
        levels: Vec<Levels>,
    },
    /// Curves: one per channel of the editor's [`ToneChannels`].
    Curves {
        /// The curves, by channel.
        curves: ToneCurves,
    },
    /// Exposure: Exposure, Offset, Gamma Correction.
    Exposure {
        /// The three rows.
        values: Vec<f64>,
    },
    /// Vibrance: Temperature, Tint, Vibrance, Saturation and Use Legacy.
    Vibrance {
        /// The four rows.
        values: Vec<f64>,
        /// Use Legacy (#18837): the older Vibrance and Saturation method.
        #[serde(default)]
        use_legacy: bool,
    },
    /// Posterize: Levels.
    Posterize {
        /// The one row.
        values: Vec<f64>,
    },
    /// Grain: Amount, Size and Roughness ([`values::GRAIN_KEYS`]).
    Grain {
        /// The three rows.
        values: Vec<f64>,
    },
    /// Hue/Saturation.
    HueSaturation {
        /// The value.
        value: HueSaturation,
    },
    /// Color Balance.
    ColorBalance {
        /// The value.
        value: ColorBalance,
    },
    /// Black & White.
    BlackWhite {
        /// The value.
        value: BlackWhite,
    },
    /// Photo Filter.
    PhotoFilter {
        /// The value.
        value: PhotoFilter,
    },
    /// Channel Mixer.
    ChannelMixer {
        /// The value.
        value: ChannelMixer,
    },
    /// Threshold.
    Threshold {
        /// The level, 1..=255.
        level: f64,
    },
    /// Gradient Map.
    GradientMap {
        /// The value.
        value: GradientMap,
    },
    /// Selective Color.
    SelectiveColor {
        /// The value.
        value: SelectiveColor,
    },
    /// Clarity and Dehaze (#22746): Clarity, Dehaze.
    ClarityDehaze {
        /// The two rows.
        values: Vec<f64>,
    },
    /// Light (#6543): Exposure, Contrast, Highlights, Shadows, Whites and Blacks ([`values::LIGHT_KEYS`]).
    Light {
        /// The six rows.
        values: Vec<f64>,
    },
}

impl Default for AdjustValue {
    fn default() -> Self {
        AdjustValue::BrightnessContrast { value: BrightnessContrast::default() }
    }
}

/// What an editor asks of the app in one pass; the host answers it.
#[derive(Clone, Debug, PartialEq)]
pub enum AdjustAsk {
    /// Black & White's Auto: the host finds the weights ([`black_white_auto`]) and writes them with [`answer_auto`].
    Auto,
    /// Gradient Map's Import .GRD: the host opens its file dialog; the value is unchanged.
    ImportGradients,
    /// A colour well was clicked: the host opens the colour picker with the request and writes the answer with
    /// [`answer_color`].
    PickColor(ColorRequest),
    /// The Curves gear menu's row the app must answer (#14379): the host runs the preset command.
    CurvesPreset(CurvesPresetAsk),
    /// The Vibrance Properties' White balance button was toggled (#18838): the host arms (`true`) or disarms its
    /// canvas eyedropper.
    WhiteBalance(bool),
    /// The Levels dialog's Options… (#25743): the host opens Auto Color Correction Options and runs Auto with what
    /// it answers.
    AutoOptions,
    /// The Levels dialog's Auto button set its rows: the host takes the error of an earlier Auto that could not run
    /// out of the status bar (#25743).
    AutoRan,
}

/// Which row of the Curves dialog's gear menu was picked (#14379).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CurvesPresetAsk {
    /// Save Preset…: write the dialog's curves to a file the host asks for.
    Save,
    /// Load Preset…: read a file the host asks for and write its curves into the dialog.
    Load,
    /// Delete Current Preset: drop the current preset from the user list.
    Delete,
}

/// The Curves gear menu's rows (#14379): which row, its label, and whether it runs, top to bottom;
/// [`preset_menu_entries`] puts the separator between the second and the third. Delete is greyed
/// while no user preset is the current one — the Default curve, or a built-in preset, which the
/// Preset dropdown (#9221) adds.
pub fn preset_menu_rows(current: Option<&str>) -> [(CurvesPresetAsk, &'static str, bool); 3] {
    [
        (CurvesPresetAsk::Save, "Save Preset…", true),
        (CurvesPresetAsk::Load, "Load Preset…", true),
        (CurvesPresetAsk::Delete, "Delete Current Preset", current.is_some()),
    ]
}

/// The gear menu's entries as the framework menu gets them (#14379): [`preset_menu_rows`] with a
/// [`Entry::separator`] after the second row, which divides the two rows that ask for a file from
/// the row that only changes the session's list.
pub fn preset_menu_entries(current: Option<&str>) -> Vec<Entry<CurvesPresetAsk>> {
    let rows = preset_menu_rows(current);
    let mut entries: Vec<Entry<CurvesPresetAsk>> = Vec::with_capacity(rows.len() + 1);
    for (at, (row, text, enabled)) in rows.into_iter().enumerate() {
        if at == 2 {
            entries.push(Entry::separator());
        }
        entries.push(Entry::new(row, word(tl!(text))).enabled(enabled));
    }
    entries
}

/// What one pass of an editor reports.
#[derive(Debug, Default)]
pub struct AdjustOut {
    /// What the editor asks of the app this pass.
    pub ask: Option<AdjustAsk>,
    /// The pass's edit events of the value, in order, with their gesture ids and phases.
    pub edit: EditEvents<AdjustValue>,
    /// The tone Color Balance shows after the pass, for a host that keeps it; `None` for the other kinds.
    pub tone: Option<ColorBalanceTone>,
}

/// What the editor function reads, built once when the adjustment opens.
#[derive(Clone, Debug)]
pub struct EditorSetup {
    /// The channels Levels and Curves list ([`values::tone_channels`]).
    pub channels: ToneChannels,
    /// The histograms in channel order ([`values::panel_histograms`]); Threshold draws the first.
    pub histograms: Vec<[u32; 256]>,
    /// The kind has no point pickers in the document's mode (Curves in Lab or CMYK): the picker row is off.
    pub pickers_unavailable: bool,
    /// The gray point picker is off while the black and white ones work (Levels in Lab, #25748; also gray modes, where
    /// the panel greys it anyway).
    pub gray_picker_unavailable: bool,
    /// Gradient Map's presets ([`gradient_presets`]).
    pub gradients: Vec<GradientGroup>,
    /// The current foreground and background colours ([`swatches`]), for the host's colour requests.
    pub swatches: [[f32; 3]; 2],
    /// The tone Color Balance shows, for a host that keeps it (it stores [`AdjustOut::tone`]); `None` leaves the
    /// tone to the editor (Midtones at first).
    pub tone: Option<ColorBalanceTone>,
    /// The Smart Filter the dialog edits is not reachable from the active document: the editor shows no controls.
    pub stale: bool,
    /// The height the Properties panel shows under the editor: Curves sizes its graph to the panel less this.
    pub fill_reserve: Option<f32>,
    /// The last clipping report from the Levels or Curves editor (an Alt-held thumb or end point). It is shared across
    /// the per-pass setup clones so a release report clears the overlay, while a display set from outside (automation)
    /// stays until the editor reports a change.
    pub reported_clipping: Arc<std::sync::Mutex<Option<LevelsClip>>>,
    /// The curve preset the Curves dialog has selected (#14379); `None` is the Default curve, with no preset to delete.
    pub curves_current: Option<String>,
    /// The Vibrance Properties' White balance button (#18838): whether its eyedropper is armed; `None` greys the
    /// button (a document where Temperature and Tint do nothing). The Image › Adjustments dialog has no button.
    pub white_balance: Option<bool>,
    /// The top of the Curves Input and Output fields' scale when it is not 0..=255 (#4657): 32768 in a 16-bit
    /// document ([`curve_field_levels`]).
    pub curve_field_levels: Option<u32>,
    /// The document's bit depth: Levels' Auto follows the default algorithm only at 8 bits, where #25741 measured it
    /// ([`levels_auto_composite`]).
    pub depth: SampleType,
}

impl Default for EditorSetup {
    fn default() -> Self {
        Self {
            channels: ToneChannels::of(ToneSpace::Rgb, false),
            histograms: Vec::new(),
            pickers_unavailable: false,
            gray_picker_unavailable: false,
            gradients: Vec::new(),
            swatches: [[0.0; 3], [1.0; 3]],
            tone: None,
            stale: false,
            fill_reserve: None,
            reported_clipping: Arc::new(std::sync::Mutex::new(None)),
            curves_current: None,
            white_balance: None,
            curve_field_levels: None,
            depth: SampleType::U8,
        }
    }
}

/// The edit events of one editor lifted onto the value.
fn lifted<T>(events: EditEvents<T>, wrap: impl Fn(T) -> AdjustValue) -> AdjustOut {
    AdjustOut { ask: None, edit: events.map(wrap), tone: None }
}

/// The label of a `Set` that applies one of an editor's named presets: Black & White's Preset, Photo Filter's Filter
/// and Gradient Map's preset picker. Properties records such a pick as a History step of its own, whatever the kind.
pub fn preset_pick_label() -> &'static str {
    tl!("Preset")
}

/// `event` relabelled as a preset pick ([`preset_pick_label`]); any event but a `Set` is unchanged.
fn preset_pick(event: EditEvent<AdjustValue>) -> EditEvent<AdjustValue> {
    match event {
        EditEvent::Set { before, after, doc_key, .. } => EditEvent::set(before, after, Arc::from(preset_pick_label()), doc_key),
        other => other,
    }
}

/// Whether `after` is what the Gradient Map preset picker makes of `before`: only the stops changed, to one of
/// `presets`' colour stops at their locations (the picker drops opacity, midpoints and tags, and keeps at most the
/// first 64). The editor names a pick the same as its stop bar and options, so the value tells them apart.
fn is_gradient_preset_pick(presets: &[GradientGroup], before: &GradientMap, after: &GradientMap) -> bool {
    let rgb = |stop: &ColorStop| (stop.location, stop.color.r, stop.color.g, stop.color.b);
    let picked = &after.stops.color;
    after.reverse == before.reverse
        && after.dither == before.dither
        && *picked != before.stops.color
        && presets.iter().flat_map(|group| &group.items).any(|item| {
            let colors = &item.stops.color;
            colors.len().min(64) == picked.len() && colors.iter().zip(picked).all(|(preset, stop)| rgb(preset) == rgb(stop))
        })
}

/// A button or menu label from a translated string.
fn word(text: &str) -> Label {
    Label::from(text.to_string())
}

/// The Curves dialog's Preset gear (#14379): the button with the small arrow and its menu of
/// [`preset_menu_rows`], with the separator before the last row. It only reports the row picked;
/// the host answers it through the `curves.presets.*` commands, which the CLI, the control channel
/// and MCP run the same way.
fn curves_preset_menu(ui: &mut Ui, setup: &EditorSetup) -> Option<CurvesPresetAsk> {
    let name = word(tl!("Preset options"));
    let entries = preset_menu_entries(setup.curves_current.as_deref());
    let mut picked = None;
    Row::new().show(ui, |ui, _| {
        let button = IconButton::new(IconId::new("settings"))
            .label(name.clone())
            .tooltip(name.clone())
            .popup(PopupKind::Menu)
            .popup_mark(PopupMark::Menu)
            .show(ui)
            .response;
        picked = Menu::new(name.clone()).opened_by(&button, Trigger::Click).pick(ui, &entries).picked;
    });
    picked
}

/// The top of the Curves Input and Output fields' scale in a document of `depth` (#4657): a 16-bit document reads its
/// own 0..=32768 levels; 8-bit and 32-bit documents keep 0..=255.
pub fn curve_field_levels(depth: SampleType) -> Option<u32> {
    (depth == SampleType::U16).then_some(32768)
}

/// Levels' Auto for the composite of an 8-bit RGB document (#25741): the black input, gamma and white input the
/// default algorithm finds from the red, green and blue histograms, written over a row whose outputs stay. `None` for
/// any other shown channel (a channel row, grey, CMYK, Lab, an isolated channel) and for 16-bit and 32-bit documents,
/// which the issue did not measure: those keep the panel's own Auto.
fn levels_auto_composite(setup: &EditorSetup, shown: usize) -> Option<impl Fn(Levels) -> Levels + Copy> {
    let channels = setup.channels.as_slice();
    if setup.depth != SampleType::U8 || !matches!(channels.get(shown), Some(ToneChannel::Composite(ToneSpace::Rgb))) {
        return None;
    }
    let of = |wanted: ToneChannel| channels.iter().position(|channel| *channel == wanted).and_then(|at| setup.histograms.get(at)).copied();
    let found = photocraft_algo::tone::auto_levels::brightness_contrast(&[of(ToneChannel::Red)?, of(ToneChannel::Green)?, of(ToneChannel::Blue)?]);
    // The editor's rows count in levels 0..=255, like the analysis.
    Some(move |mut row: Levels| {
        (row.in_black, row.gamma, row.in_white) = (f64::from(found.in_black), f64::from(found.gamma), f64::from(found.in_white));
        row
    })
}

/// The panel's events with `row` over channel `shown` of what its Auto `Set` sets. The value before stays the one
/// the panel reported: the rows the document held.
fn levels_auto_events(events: EditEvents<Vec<Levels>>, shown: usize, row: impl Fn(Levels) -> Levels) -> EditEvents<Vec<Levels>> {
    events
        .into_iter()
        .map(|event| match event {
            EditEvent::Set { before, mut after, label, doc_key, .. } if label.as_ref() == "Auto" => {
                if let Some(levels) = after.get_mut(shown) {
                    *levels = row(*levels);
                }
                EditEvent::set(before, after, label, doc_key)
            }
            event => event,
        })
        .collect()
}

fn reset_legacy_toggle(value: BrightnessContrast, previous_legacy: bool, reset: bool) -> BrightnessContrast {
    if reset && value.legacy != previous_legacy { BrightnessContrast::new(0.0, 0.0, value.legacy) } else { value }
}

/// Clarity and Dehaze's rows (#22746): Clarity and Dehaze, −100..100, default 0; keys `clarity`, `dehaze`.
fn clarity_dehaze_fields() -> [AdjustField; 2] {
    [AdjustField::new("clarity", tl!("Clarity").to_string(), -100.0..=100.0, 0.0), AdjustField::new("dehaze", tl!("Dehaze").to_string(), -100.0..=100.0, 0.0)]
}

/// Light's rows (#6543), all 0 by default: Exposure -5.00..5.00 in hundredths, the others -100..100 in whole numbers.
fn light_fields() -> [AdjustField; 6] {
    let labels = [tl!("Exposure"), tl!("Contrast"), tl!("Highlights"), tl!("Shadows"), tl!("Whites"), tl!("Blacks")];
    std::array::from_fn(|i| {
        let (range, step) = if i == 0 { (-5.0..=5.0, 0.01) } else { (-100.0..=100.0, 1.0) };
        AdjustField::new(values::LIGHT_KEYS[i], labels[i].to_string(), range, 0.0).step(step)
    })
}

/// Grain uses whole values and locks the Size and Roughness rows while Amount is zero.
fn grain(ui: &mut Ui, values: &mut [f64]) -> AdjustOut {
    const RANGE: std::ops::RangeInclusive<f64> = 0.0..=100.0;
    let (amount, size, roughness) = photocraft_doc::adjust::GRAIN_DEFAULTS;
    let rows = [(tl!("Amount"), amount), (tl!("Size"), size), (tl!("Roughness"), roughness)];
    let codec = NumberCodec::new(Env::of(ui).units().reader(Some(UnitKind::Percent)), 0);
    let tooltip = TooltipSpec::new(tl!("Minimum: 0, Maximum: 100"));
    let mut events = EditEvents::new();

    with_env(
        ui,
        |scope| scope.wheel = Some(WheelScope::Plain),
        |ui| {
            FieldGroup::new(tl!("Grain")).show(ui, |ui, _| {
                for (index, ((label, default), key)) in rows.into_iter().zip(values::GRAIN_KEYS).enumerate() {
                    let Some(&value) = values.get(index) else { break };
                    let enabled = index == 0 || values[0] > 0.0;
                    let field =
                        Field::new(label).id_salt(key).side(SideLabel::new().layout(FieldLayout::Line).scrub(true)).enabled(enabled).show(ui, |ui, _| {
                            NumberField::named(label, Bind::given(value as f32).reset(default))
                                .range(RANGE)
                                .step(1.0)
                                .commit_decimals(0)
                                .codec(codec.clone())
                                .explicit_plus()
                                .scrub_by_label()
                                .enabled(enabled)
                                .tooltip(tooltip.clone())
                                .show(ui)
                                .edit
                                .events
                        });
                    if enabled && let Some(field) = field.inner {
                        grain_row_events(values, index, field.map(f64::from), &mut events);
                    }
                    let slider = Slider::new(Bind::given(values[index]).reset(f64::from(default)), RANGE)
                        .id_salt((key, "slider"))
                        .label(label)
                        .step(1.0)
                        .pointer_model_step(1.0)
                        .enabled(enabled)
                        .tooltip(tooltip.clone())
                        .show(ui);
                    if enabled {
                        grain_row_events(values, index, slider.events, &mut events);
                    }
                }
            });
        },
    );
    lifted(events, |values| AdjustValue::Grain { values })
}

/// Properties commits the whole adjustment, so carry the other rows through each scalar event.
fn grain_row_events(values: &mut [f64], index: usize, row: EditEvents<f64>, events: &mut EditEvents<Vec<f64>>) {
    for event in row {
        let event = event.map(|value| {
            let mut next = values.to_vec();
            next[index] = value;
            next
        });
        if let Some(landed) = event.landed() {
            values.copy_from_slice(landed);
        }
        events.push(event);
    }
}

/// Sets the clipping display to the Levels or Curves editor's `report` when it differs from the report before. The
/// editor reports `Some` only while an Alt-held thumb or end point moves and `None` as soon as that gesture ends; the
/// previous report lives in the shared setup state, since the setup is cloned for each pass and a per-clone copy loses
/// the release edge.
fn follow_clipping(setup: &EditorSetup, report: Option<LevelsClip>, clipping: &mut Option<LevelsClip>) {
    let changed = setup.reported_clipping.lock().ok().map(|mut previous| std::mem::replace(&mut *previous, report) != report);
    if changed != Some(false) {
        *clipping = report;
    }
}

/// Shows the editor of `kind` over `value` for one pass.
fn show(kind: &str, setup: &EditorSetup, ui: &mut Ui, value: &mut AdjustValue, cx: &mut AdjustDialogCx<'_>) -> AdjustOut {
    let context = cx.context;
    match (kind, value) {
        ("brightnessContrast", AdjustValue::BrightnessContrast { value }) => {
            let legacy = value.legacy;
            let out = BrightnessContrastEditor::new("Brightness/Contrast", Bind::bound(&mut *value)).context(context).show(ui);
            let reset = context.is_dialog();
            *value = reset_legacy_toggle(*value, legacy, reset);
            lifted(out.events.map(|value| reset_legacy_toggle(value, legacy, reset)), |value| AdjustValue::BrightnessContrast { value })
        }
        ("levels", AdjustValue::Levels { levels }) => {
            let panel = LevelsPanel::new("Levels", Bind::bound(&mut *levels), setup.channels.clone())
                .histograms(&setup.histograms)
                .channel(Bind::bound(&mut *cx.channel))
                .context(context);
            // The dialog has Auto, Options… (#25743) and the point pickers in its button column (#25727,
            // `adjust_dialog::levels_column`), and the levels in a group box; Properties keeps the pickers in the panel
            // and has no Options… (a Levels layer has it in the Properties menu).
            let mut panel = if context.is_dialog() { panel.footer_auto(cx.pressed == Some(0)).framed() } else { panel.pickers(Bind::bound(&mut *cx.picker)) };
            if let Some(canvas) = cx.canvas {
                panel = panel.canvas(canvas);
            }
            if setup.pickers_unavailable {
                panel = panel.pickers_unavailable();
            }
            if setup.gray_picker_unavailable {
                panel = panel.picker_enabled(craft::imaging::ui::adjust::TonePicker::Gray, false);
            }
            if !context.is_dialog() {
                panel = panel.channel_keys(channel_keys::commands());
            }
            let out = panel.show(ui);
            // Options… is the column's second footer button, read like Auto (the first); Properties shows none.
            let in_dialog = context.is_dialog();
            let options = in_dialog && cx.pressed == Some(1);
            follow_clipping(setup, out.clipping, cx.clipping);
            // Auto on the RGB composite is the default algorithm (#25741), not the panel's 0.1 % clip.
            let auto = out.edit.iter().any(|event| matches!(event, EditEvent::Set { label, .. } if label.as_ref() == "Auto"));
            let composite = auto.then(|| levels_auto_composite(setup, out.channel)).flatten();
            if let (Some(row), Some(shown)) = (composite, levels.get_mut(out.channel)) {
                *shown = row(*shown);
            }
            let edit = match composite {
                Some(row) => levels_auto_events(out.edit, out.channel, row),
                None => out.edit,
            };
            let ask = if options { Some(AdjustAsk::AutoOptions) } else { (auto && in_dialog).then_some(AdjustAsk::AutoRan) };
            AdjustOut { ask, ..lifted(edit, |levels| AdjustValue::Levels { levels }) }
        }
        ("curves", AdjustValue::Curves { curves }) => {
            // The Preset gear at the top of the dialog, where the reference puts it right of the
            // Preset dropdown (#9221 adds that row); the Properties panel has no preset menu.
            let preset = context.is_dialog().then(|| curves_preset_menu(ui, setup)).flatten();
            let mut panel = CurvesPanel::new("Curves", Bind::bound(&mut *curves), setup.channels.clone())
                .histograms(&setup.histograms)
                .sampler(values::curve_sampler)
                .pickers(Bind::bound(&mut *cx.picker))
                .channel(Bind::bound(&mut *cx.channel))
                .context(context)
                // Ctrl+Tab steps through the points, and Delete on an end point deselects it (#14438).
                .tab_steps()
                .end_delete_deselects();
            if let Some(canvas) = cx.canvas {
                panel = panel.canvas(canvas);
            }
            if let Some(point) = cx.select_point {
                panel = panel.select(point);
            }
            if setup.pickers_unavailable {
                panel = panel.pickers_unavailable();
            }
            if let Some(top) = setup.curve_field_levels {
                panel = panel.field_levels(top);
            }
            // In Properties the graph takes the panel's width and the height left under the panel's other controls. The
            // dialog sizes itself to its content, so there it stays square and grows with the dialog's width.
            if let Some(reserve) = setup.fill_reserve {
                panel = panel.fill_height(reserve);
            }
            if !context.is_dialog() {
                panel = panel.channel_keys(channel_keys::commands());
            }
            let out = panel.show(ui);
            follow_clipping(setup, out.clipping, cx.clipping);
            let mut edit = out.edit.map(|curves| AdjustValue::Curves { curves });
            // The panel reports the other mode's icon and leaves the conversion to the engine.
            if let Some(mode) = out.mode {
                let from = AdjustValue::Curves { curves: curves.clone() };
                let mut converted = curves.clone();
                values::set_curves_mode(&mut converted, mode);
                *curves = converted.clone();
                edit.push(EditEvent::set(Mixed::Same(from), AdjustValue::Curves { curves: converted }, Arc::from("Curves Mode"), None));
            }
            AdjustOut { ask: preset.map(AdjustAsk::CurvesPreset), edit, tone: None }
        }
        ("exposure", AdjustValue::Exposure { values }) => {
            let fields = AdjustField::exposure(&Env::of(ui).words::<AdjustWords>());
            let out = AdjustSliders::new("Exposure", &fields, Bind::bound(values)).context(context).show(ui);
            lifted(out.events, |values| AdjustValue::Exposure { values })
        }
        ("vibrance", AdjustValue::Vibrance { values, use_legacy }) => {
            let fields = vibrance_fields(ui, context.is_dialog());
            let out = AdjustSliders::new("Vibrance", &fields, Bind::bound(values)).context(context).show(ui);
            let legacy = *use_legacy;
            let mut out = lifted(out.events, |values| AdjustValue::Vibrance { values, use_legacy: legacy });
            // Use Legacy (#18837) and the White balance eyedropper in one row below the sliders (#18838,
            // #28977), in the Properties panel only: Image › Adjustments › Vibrance always uses the older method.
            if !context.is_dialog() {
                // Wrapped: a panel too narrow for both puts the button on the next line.
                ui.horizontal_wrapped(|ui| {
                    let check = Checkbox::new(Bind::given(legacy)).label(tl!("Use Legacy").to_string()).show(ui);
                    if let Some(&on) = check.events.value()
                        && on != legacy
                    {
                        let from = AdjustValue::Vibrance { values: values.clone(), use_legacy: legacy };
                        *use_legacy = on;
                        out.edit.push(EditEvent::set(
                            Mixed::Same(from),
                            AdjustValue::Vibrance { values: values.clone(), use_legacy: on },
                            Arc::from("Use Legacy"),
                            None,
                        ));
                    }
                    let toggle = ToggleButton::new(tl!("White balance"), Bind::given(setup.white_balance == Some(true)))
                        .icon(IconId::new("eyedropper"))
                        .enabled(setup.white_balance.is_some())
                        .show(ui);
                    if let Some(on) = toggle.value().copied() {
                        out.ask = Some(AdjustAsk::WhiteBalance(on));
                    }
                });
            }
            out
        }
        ("posterize", AdjustValue::Posterize { values }) => {
            let mut fields = AdjustField::posterize(&Env::of(ui).words::<AdjustWords>());
            // The Properties panel's row reads "Levels:", as in the reference (#25888). The shared word stays "Levels":
            // it also names the Levels adjustment.
            if !context.is_dialog() {
                for field in &mut fields {
                    field.label = tl!("Levels:").to_string().into();
                }
            }
            let out = AdjustSliders::new("Posterize", &fields, Bind::bound(values)).context(context).show(ui);
            lifted(out.events, |values| AdjustValue::Posterize { values })
        }
        ("grain", AdjustValue::Grain { values }) => grain(ui, values),
        ("hueSaturation", AdjustValue::HueSaturation { value }) => {
            let out = HueSaturationEditor::new("Hue/Saturation", Bind::bound(value)).adjusted(&values::hue_saturation_adjusted).context(context).show(ui);
            lifted(out.edit.events, |value| AdjustValue::HueSaturation { value })
        }
        ("colorBalance", AdjustValue::ColorBalance { value }) => {
            let mut editor = ColorBalanceEditor::new("Color Balance", Bind::bound(value)).context(context);
            if let Some(tone) = setup.tone {
                editor = editor.tone(tone);
            }
            let out = editor.show(ui);
            AdjustOut { tone: Some(out.tone), ..lifted(out.edit.events, |value| AdjustValue::ColorBalance { value }) }
        }
        ("blackWhite", AdjustValue::BlackWhite { value }) => black_white_presets::show(ui, value, context),
        ("photoFilter", AdjustValue::PhotoFilter { value }) => {
            let out = PhotoFilterEditor::new("Photo Filter", Bind::bound(value)).context(context).show(ui);
            // The editor names a pick from its Filter select after the select.
            let filter = Env::of(ui).words::<AdjustWords>().filter.clone();
            let edit = out
                .edit
                .events
                .into_iter()
                .map(|event| {
                    let picked = matches!(&event, EditEvent::Set { label, .. } if label.as_ref() == filter.as_str());
                    let event = event.map(|value| AdjustValue::PhotoFilter { value });
                    if picked { preset_pick(event) } else { event }
                })
                .collect();
            AdjustOut { ask: out.pick_color.map(AdjustAsk::PickColor), edit, tone: None }
        }
        ("channelMixer", AdjustValue::ChannelMixer { value }) => {
            let out = ChannelMixerEditor::new("Channel Mixer", Bind::bound(value)).context(context).show(ui);
            lifted(out.events, |value| AdjustValue::ChannelMixer { value })
        }
        ("threshold", AdjustValue::Threshold { level }) => {
            let data = setup.histograms.first().map(|counts| HistogramData::tone(&counts[..], ChannelColor::Channel(DataChannel::Luma)));
            let mut editor = ThresholdEditor::new("Threshold", Bind::bound(level)).context(context);
            if let Some(data) = &data {
                editor = editor.histogram(data);
            }
            let out = editor.show(ui);
            lifted(out.events, |level| AdjustValue::Threshold { level })
        }
        ("gradientMap", AdjustValue::GradientMap { value }) => {
            let GradientMapOutput { event, color_requested, import, .. } = GradientMapEditor::new("Gradient Map", &*value).presets(&setup.gradients).show(ui);
            let mut edit = EditEvents::new();
            if let Some(event) = event {
                // The editor reports the edit; it does not write the value.
                let picked = matches!(&event, EditEvent::Set { after, .. } if is_gradient_preset_pick(&setup.gradients, value, after));
                event.apply(value);
                let event = event.map(|value| AdjustValue::GradientMap { value });
                edit.push(if picked { preset_pick(event) } else { event });
            }
            let ask = if import {
                Some(AdjustAsk::ImportGradients)
            } else {
                color_requested.map(|stop| {
                    let mut request = ColorRequest::new(format!("{GRADIENT_STOP_KEY}{}", stop.index), stop.request.color);
                    if let Some(title) = stop.request.title.clone() {
                        request = request.title(title);
                    }
                    AdjustAsk::PickColor(request)
                })
            };
            AdjustOut { ask, edit, tone: None }
        }
        ("selectiveColor", AdjustValue::SelectiveColor { value }) => {
            let out = SelectiveColorEditor::new("Selective Color", Bind::bound(value)).context(context).show(ui);
            lifted(out.edit.events, |value| AdjustValue::SelectiveColor { value })
        }
        ("clarityDehaze", AdjustValue::ClarityDehaze { values }) => {
            let fields = clarity_dehaze_fields();
            let out = AdjustSliders::new(tl!("Clarity and dehaze").to_string(), &fields, Bind::bound(values)).context(context).show(ui);
            lifted(out.events, |values| AdjustValue::ClarityDehaze { values })
        }
        ("light", AdjustValue::Light { values }) => {
            let fields = light_fields();
            let out = AdjustSliders::new(tl!("Light").to_string(), &fields, Bind::bound(values)).context(context).show(ui);
            lifted(out.events, |values| AdjustValue::Light { values })
        }
        // A value of another kind than the editor's: nothing to draw.
        _ => AdjustOut::default(),
    }
}

/// The editor of `kind` as the function a host calls each pass: it shows the editor over the value and returns the
/// pass's edit events and asks. `setup` is built once when the adjustment opens.
pub fn editor(kind: &str, setup: EditorSetup) -> impl Fn(&mut Ui, &mut AdjustValue, &mut AdjustDialogCx<'_>) -> AdjustOut + Send + 'static {
    let kind = kind.to_owned();
    move |ui: &mut Ui, value: &mut AdjustValue, cx: &mut AdjustDialogCx<'_>| -> AdjustOut { show(&kind, &setup, ui, value, cx) }
}

/// [`editor`] reduced to its asks: the function `HostedAdjustDialog::new` takes.
pub fn dialog_editor(kind: &str, setup: EditorSetup) -> impl Fn(&mut Ui, &mut AdjustValue, &mut AdjustDialogCx<'_>) -> Option<AdjustAsk> + Send + 'static {
    let shown = editor(kind, setup);
    move |ui: &mut Ui, value: &mut AdjustValue, cx: &mut AdjustDialogCx<'_>| -> Option<AdjustAsk> { shown(ui, value, cx).ask }
}

/// The modal Exposure controls use the same field definitions as Properties.
pub(crate) fn exposure_dialog_rows(ui: &mut Ui, value: &mut AdjustValue) -> bool {
    let AdjustValue::Exposure { values } = value else { return false };
    let fields = AdjustField::exposure(&Env::of(ui).words::<AdjustWords>());
    side_dialog_rows(ui, tl!("Exposure"), &fields, values, "exposure")
}

fn vibrance_fields(ui: &Ui, dialog: bool) -> Vec<AdjustField> {
    // The reference app's "Color and vibrance" Properties order (#18836): Temperature,
    // Tint, Vibrance, Saturation; the values vector is in the same order.
    let words = Env::of(ui).words::<AdjustWords>();
    // Temperature and Tint look like the Vibrance rows of the same place (#28974): signed and
    // unitless in Properties, percent in the dialog. So they start from those rows.
    let rows = || if dialog { AdjustField::vibrance(&words) } else { AdjustField::vibrance_properties(&words) };
    let mut fields = rows();
    let names = [("temperature", crate::i18n::t("Temperature").to_string().into()), ("tint", words.tint.clone())];
    for (field, (key, label)) in fields.iter_mut().zip(names) {
        field.key = key;
        field.label = label;
    }
    fields.extend(rows());
    fields
}

pub(crate) fn vibrance_dialog_rows(ui: &mut Ui, value: &mut AdjustValue) -> bool {
    let AdjustValue::Vibrance { values, .. } = value else { return false };
    let fields = vibrance_fields(ui, true);
    let edit = AdjustSliders::new(tl!("Vibrance"), &fields, Bind::bound(values)).show(ui);
    edit.submitted && !edit.unparsed
}

/// The modal Posterize controls: the Levels field and slider, as in Properties.
pub(crate) fn posterize_dialog_rows(ui: &mut Ui, value: &mut AdjustValue) -> bool {
    let AdjustValue::Posterize { values } = value else { return false };
    let fields = AdjustField::posterize(&Env::of(ui).words::<AdjustWords>());
    side_dialog_rows(ui, tl!("Posterize"), &fields, values, "levels")
}

/// The slider rows of a side-button adjustment dialog, in a group named for the adjustment; the `select_key` field
/// selects its text on focus, and focus moves to a row's number field after a slider press, as in the other dialogs.
fn side_dialog_rows(ui: &mut Ui, name: &'static str, fields: &[AdjustField], values: &mut [f64], select_key: &str) -> bool {
    let mut submitted = false;
    with_env(
        ui,
        |scope| scope.wheel = Some(WheelScope::Free),
        |ui| {
            FieldGroup::new(name).show(ui, |ui, _| {
                for (field, value) in fields.iter().zip(values.iter_mut()) {
                    // The row's own step, as `AdjustSliders` takes it: 0.01 for a range 10 wide or less, else 1 (Levels).
                    let step = field.step.unwrap_or(if field.range.end() - field.range.start() <= 10.0 { 0.01 } else { 1.0 });
                    let slider = SliderField::new(field.label.clone(), Bind::bound(value).reset(field.default), field.range.clone())
                        .id_salt(field.key)
                        .step(step)
                        .wheel_step(step.max(0.01))
                        .after_slider(AfterSlider::FocusNumber);
                    let slider = if field.key == select_key { slider.select_on_focus() } else { slider };
                    let edit = slider.show(ui).edit;
                    submitted |= edit.submitted && !edit.unparsed;
                }
            });
        },
    );
    submitted
}

#[cfg(test)]
mod exposure_layout_tests;

#[cfg(test)]
mod levels_dialog_layout_tests;

#[cfg(test)]
mod posterize_layout_tests;

#[cfg(test)]
mod vibrance_layout_tests;

/// Writes the colour a picker answered for the request `key` into `value`; `false` when no field of this value has
/// that key. The key table lives here, beside the editors that issue the requests.
pub fn answer_color(value: &mut AdjustValue, key: &str, color: Srgba) -> bool {
    match value {
        AdjustValue::BlackWhite { value } if key == BLACK_WHITE_TINT_KEY => {
            value.tint_color = color;
            true
        }
        AdjustValue::PhotoFilter { value } if key == PHOTO_FILTER_COLOR_KEY => {
            value.color = color;
            true
        }
        AdjustValue::GradientMap { value } => {
            let stop = key.strip_prefix(GRADIENT_STOP_KEY).and_then(|index| index.parse::<usize>().ok()).and_then(|index| value.stops.color.get_mut(index));
            match stop {
                Some(stop) => {
                    // The map's colours are opaque: the picker's alpha is not the stop's.
                    stop.color = color.with_alpha(stop.color.a);
                    true
                }
                None => false,
            }
        }
        _ => false,
    }
}

/// Writes the weights `image.adjustments.blackWhite.auto` returned ([`black_white_auto`]) into a Black & White value;
/// `false` when `value` is another kind.
pub fn answer_auto(value: &mut AdjustValue, weights: &Value) -> bool {
    let AdjustValue::BlackWhite { value } = value else { return false };
    for (slot, key) in value.weights.iter_mut().zip(HUE_RANGES) {
        if let Some(weight) = weights.get(key).and_then(Value::as_f64) {
            *slot = weight;
        }
    }
    true
}

/// Black & White's Auto (#9269): the weights `image.adjustments.blackWhite.auto` finds for `layer` (an adjustment
/// layer: the image under it; a pixel layer: its pixels; with `filter`, the smart object's pixels below that smart
/// filter). The caller writes them into its value with [`answer_auto`].
pub fn black_white_auto(app: &mut PhotocraftApp, layer: Option<LayerId>, filter: Option<u64>) -> Result<Value, String> {
    let mut params = layer.map_or(json!({}), |id| json!({"layer": id.0}));
    if let Some(index) = filter {
        params["filter"] = json!(index);
    }
    app.run("image.adjustments.blackWhite.auto", params)
}

/// Whether a document of this mode edits Levels/Curves through a single Gray channel.
pub fn is_gray(mode: photocraft_doc::ColorMode) -> bool {
    matches!(mode, photocraft_doc::ColorMode::Grayscale | photocraft_doc::ColorMode::Duotone | photocraft_doc::ColorMode::Bitmap)
}

/// The current foreground and background colours.
pub fn swatches(app: &PhotocraftApp) -> [[f32; 3]; 2] {
    let c = |x: [f32; 4]| [x[0], x[1], x[2]];
    [c(app.session.tools.foreground), c(app.session.tools.background)]
}

/// The session's gradient presets as the Gradient Map picker takes them: colour stops only, the Foreground and
/// Background stops resolved to the current swatches. Converted once when the dialog opens.
pub fn gradient_presets(app: &PhotocraftApp) -> Vec<GradientGroup> {
    let [foreground, background] = swatches(app);
    let resolved = |color: &StopColor| match color {
        StopColor::Foreground => foreground,
        StopColor::Background => background,
        StopColor::Rgb(rgb) => *rgb,
    };
    app.session
        .presets()
        .gradients
        .iter()
        .map(|group| {
            let items = group
                .items
                .iter()
                .map(|preset| {
                    let stops = preset.stops.iter().map(|(at, color)| {
                        let [r, g, b] = resolved(color);
                        ColorStop::new(*at, Srgba::rgb(r, g, b))
                    });
                    GradientItem::new(preset.name.clone(), GradientStops::new(stops.collect()))
                })
                .collect();
            GradientGroup::new(group.name.clone(), items)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::values::{ValueCx, from_params};
    use super::*;
    use photocraft_doc::ColorMode;

    /// The `kind` tag is the key `set_json_field` replaces and the name `KINDS` lists: every kind's value carries its own.
    #[test]
    fn every_kind_converts_to_a_value_tagged_with_its_name() {
        let cx = ValueCx::new(ColorMode::Rgb, json!({}));
        for kind in KINDS {
            let value = from_params(kind, &json!({}), &cx).unwrap_or_else(|e| panic!("{kind}: {e}"));
            assert_eq!(serde_json::to_value(&value).unwrap()["kind"], kind);
            assert!(has_editor(kind));
        }
    }

    /// Answers are written by the key the editor asked with, and refused for a value without the field.
    #[test]
    fn a_colour_answer_lands_in_the_field_its_key_names() {
        let mut tint = AdjustValue::BlackWhite { value: BlackWhite::default() };
        assert!(answer_color(&mut tint, BLACK_WHITE_TINT_KEY, Srgba::rgb(1.0, 0.0, 0.0)));
        assert!(matches!(&tint, AdjustValue::BlackWhite { value } if value.tint_color == Srgba::rgb(1.0, 0.0, 0.0)));
        assert!(!answer_color(&mut tint, PHOTO_FILTER_COLOR_KEY, Srgba::BLACK), "another kind's key");
        let mut map = from_params("gradientMap", &json!({}), &ValueCx::new(ColorMode::Rgb, json!({}))).unwrap();
        assert!(answer_color(&mut map, &format!("{GRADIENT_STOP_KEY}1"), Srgba::rgb(0.0, 1.0, 0.0)));
        assert!(!answer_color(&mut map, &format!("{GRADIENT_STOP_KEY}9"), Srgba::BLACK), "no such stop");
    }

    /// Toggling Use Legacy in the Brightness/Contrast dialog starts both sliders over at 0 in the
    /// new mode; an edit that keeps the mode, and the Properties panel (no reset), keep the values.
    #[test]
    fn toggling_use_legacy_in_the_dialog_resets_brightness_and_contrast() {
        for legacy in [false, true] {
            let toggled = BrightnessContrast::new(40.0, -80.0, !legacy);
            assert_eq!(reset_legacy_toggle(toggled, legacy, true), BrightnessContrast::new(0.0, 0.0, !legacy));
            assert_eq!(reset_legacy_toggle(toggled, legacy, false), toggled, "the Properties panel keeps its values");
            let kept = BrightnessContrast::new(40.0, -80.0, legacy);
            assert_eq!(reset_legacy_toggle(kept, legacy, true), kept, "an edit in the same mode is kept");
        }
    }

    #[test]
    fn levels_clipping_report_survives_the_per_pass_setup_clone() {
        let setup = EditorSetup::default();
        let pass = setup.clone();
        *setup.reported_clipping.lock().unwrap() = Some(LevelsClip::Shadows);
        assert_eq!(*pass.reported_clipping.lock().unwrap(), Some(LevelsClip::Shadows));
    }
}

#[cfg(test)]
#[path = "adjust_vibrance_field_display_tests.rs"]
mod adjust_vibrance_field_display_tests;

#[cfg(test)]
#[path = "adjust_vibrance_temperature_tint_display_tests.rs"]
mod adjust_vibrance_temperature_tint_display_tests;

#[cfg(test)]
mod ui_tests;

#[cfg(test)]
mod curve_point_keys_tests;

#[cfg(test)]
mod curve_field_levels_tests;

#[cfg(test)]
mod hue_saturation_reset_tests;

#[cfg(test)]
#[path = "adjust_vibrance_properties_layout_tests.rs"]
mod adjust_vibrance_properties_layout_tests;
