//! Modal Image › Adjustments dialogs (Levels, Curves, Hue/Saturation, …): a framework `HostedAdjustDialog` over an
//! [`AdjustValue`], with the kind's editor from `adjust_editors` (the editors the adjustment-layer Properties panel
//! uses too).
//!
//! The dialog host keeps the value and the parameters it converts over ([`DialogValue`]), so the dialog lists the
//! command's parameters itself. What the app keeps beside it is [`OpenAdjust`] (`app.adjust_open`): the command and
//! target the dialog opened with. While it is open the canvas previews the
//! settings as a temporary adjustment layer clipped to the target (`adjust_preview`, composited on the GPU); where
//! that can't match the command, the *real command* runs on the proxy document through the filter-preview machinery.
//! OK runs the command once (one history step) and Cancel drops the preview, leaving the document untouched.
//!
//! [`take`] is the one entry the result pump calls each pass: it answers the editor's asks, follows a retarget, and
//! turns the host's OK or Cancel into the command, the Actions step hooks and the remembered settings.

use std::ops::{Deref, DerefMut};
use std::sync::{Arc, Mutex};

use craft::imaging::ui::adjust::{
    AdjustDialogCx, ColorBalanceTone, CurvesPanel, HostedAdjustDialog as FrameworkDialog, LevelsPanel, ToneChannels, TonePicker, TonePickerRow,
};
use craft::theme::Srgba;
use craft::ui::choice::Checkbox;
use craft::ui::contract::{Bind, Props as _, Sampler as _, Show as _, pressed};
use craft::ui::dialog::{ButtonPlace, DialogId, DialogResult, DialogStack, HeldAnswer, HeldOk, StackDialog};
use craft::ui::patterns::form_dialogs::FormDialog;
use craft::ui::runtime::access::{Politeness, announce};
use craft::ui::runtime::env::Label;
use craft::ui::runtime::focus::Initial;
use craft::ui::runtime::memory::{SaveKey, saved_value, set_saved_value};
use photocraft_doc::ColorMode;
use photocraft_engine::adjust_params::{gradient_map_default_source, gradient_map_swatches, supply_gradient_map_source};
use photocraft_engine::channel_cmds::ToneTarget;
use photocraft_engine::presets::PresetsExt;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::PhotocraftApp;
use crate::adjust_editors::values::{self, ValueCx};
use crate::adjust_editors::{self, AdjustAsk, AdjustValue, EditorSetup, PresetAsk};
use crate::tone::{self, HistSource};

const PREFIX: &str = "image.adjustments.";

/// The shared adjustment host, with a side-button form for Exposure, Posterize and Vibrance.
pub(crate) struct HostedAdjustDialog {
    inner: FrameworkDialog<DialogValue, AdjustAsk>,
    side: Option<SideForm>,
    /// Session memory for an ordinary Selective Color opening.
    preview_key: Option<egui::Id>,
    /// Alt+P toggles the shared form's Preview, announced as Exposure's (#25745): Levels.
    alt_p_preview: bool,
}

struct SideForm {
    kind: &'static str,
    title: String,
    rows: fn(&mut egui::Ui, &mut AdjustValue) -> bool,
    open: bool,
    held: HeldAnswer<DialogValue>,
    comparing: bool,
    canvas: Option<egui::Id>,
    setup: Arc<Mutex<EditorSetup>>,
}

impl Deref for HostedAdjustDialog {
    type Target = FrameworkDialog<DialogValue, AdjustAsk>;

    fn deref(&self) -> &Self::Target {
        &self.inner
    }
}

impl DerefMut for HostedAdjustDialog {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.inner
    }
}

impl HostedAdjustDialog {
    // A change and Cancel can arrive together. Once the host closes the dialog, take() cannot read its checkbox.
    fn remember_preview(&self, ctx: &egui::Context, before: bool) {
        if let Some(key) = self.preview_key
            && self.inner.is_previewing() != before
        {
            ctx.data_mut(|data| data.insert_temp(key, self.inner.is_previewing()));
        }
    }

    pub(crate) fn is_comparing(&self) -> bool {
        self.side.as_ref().map_or_else(|| self.inner.is_comparing(), |form| form.comparing)
    }

    fn take_ok(&mut self) -> Option<DialogValue> {
        match &mut self.side {
            Some(form) => form.held.take(),
            None => self.inner.take_ok(),
        }
    }

    fn answer_ok(&mut self, answer: Result<(), Label>) {
        match &mut self.side {
            Some(form) => {
                form.held.answer(answer);
            }
            None => self.inner.answer_ok(answer),
        }
    }
}

impl StackDialog for HostedAdjustDialog {
    type Result = DialogValue;

    fn id(&self) -> DialogId {
        self.inner.id()
    }

    fn key(&self) -> Option<&str> {
        self.inner.key()
    }

    fn confirm(&mut self, ctx: &egui::Context) -> Option<Self::Result> {
        let Some(form) = &mut self.side else { return self.inner.confirm(ctx) };
        if form.held.is_accepted() {
            return form.held.finish();
        }
        if !form.held.is_waiting() {
            form.held.file(self.inner.value().clone());
        }
        None
    }

    fn held_state(&self) -> Option<HeldOk> {
        match &self.side {
            Some(form) => form.held.state(),
            None => self.inner.held_state(),
        }
    }

    fn json_fields(&self) -> Option<Value> {
        self.inner.json_fields()
    }

    fn set_json_field(&mut self, ctx: &egui::Context, field: &str, value: Value) -> Result<(), String> {
        let before = self.inner.is_previewing();
        self.inner.set_json_field(ctx, field, value)?;
        self.remember_preview(ctx, before);
        Ok(())
    }

    fn cancelled(&mut self, ctx: &egui::Context) {
        self.inner.cancelled(ctx);
    }

    fn show(&mut self, ui: &mut egui::Ui, stack: &DialogStack) -> Option<DialogResult<Self::Result>> {
        if self.alt_p_preview && stack.top() == Some(self.inner.id()) && ui.input_mut(|i| i.consume_key(egui::Modifiers::ALT, egui::Key::P)) {
            let preview = !self.inner.is_previewing();
            let _ = self.inner.set_json_field(ui.ctx(), "preview", Value::Bool(preview));
            let announcement = if preview { tl!("Preview on").to_string() } else { tl!("Preview off").to_string() };
            announce(ui.ctx(), announcement, Politeness::Polite);
        }
        let Some(form) = &mut self.side else {
            let before = self.inner.is_previewing();
            let result = self.inner.show(ui, stack);
            self.remember_preview(ui.ctx(), before);
            return result;
        };
        let mut preview = self.inner.is_previewing();
        if stack.top() == Some(self.inner.id()) && ui.input_mut(|i| i.consume_key(egui::Modifiers::ALT, egui::Key::P)) {
            preview = !preview;
            let announcement = if preview { tl!("Preview on").to_string() } else { tl!("Preview off").to_string() };
            announce(ui.ctx(), announcement, Politeness::Polite);
        }

        let before = self.inner.value();
        let mut value = before.clone();
        let mut comparing = false;
        let reset = reset_target(form.kind.into(), None);
        let (title, rows) = (form.title.clone(), form.rows);
        let stale = form.setup.lock().map_or(true, |setup| setup.stale);
        let shown = FormDialog::new(title, Bind::bound(&mut value))
            .opened(Bind::bound(&mut form.open))
            .button_place(ButtonPlace::Side)
            .shaped(|dialog| dialog.initial_focus(Initial::FirstField))
            .reset_with(|current, opening, _| reset(opening, current))
            .held(&mut form.held)
            .footer_extra(|ui| {
                let shown = Checkbox::new(Bind::bound(&mut preview)).label(tl!("Preview (Alt+P)").to_string()).show(ui);
                comparing = preview && pressed(&shown.response);
            })
            .show(ui, |ui, cx, value| {
                if let Some(canvas) = form.canvas {
                    cx.keep_view_open(canvas);
                }
                if stale {
                    ui.label(tl!("The adjustment target is missing or unavailable.").to_string());
                } else if rows(ui, &mut value.value) {
                    cx.accept();
                }
                true
            });
        form.comparing = comparing;
        if &value != before {
            *self.inner.value_mut() = value;
        }
        if preview != self.inner.is_previewing() {
            let _ = self.inner.set_json_field(ui.ctx(), "preview", Value::Bool(preview));
        }
        shown.accepted.map(DialogResult::Ok).or(shown.closed.map(|_| DialogResult::Cancel))
    }
}

/// What the hosted dialog holds: the editor's value and the context it converts to the command's parameters in, so
/// the dialog lists its own parameters. The context is not the user's to edit: an opening or a retarget seeds it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct DialogValue {
    #[serde(flatten)]
    pub(crate) value: AdjustValue,
    /// The parameters the dialog was opened with, addressing included, and the value's conversion context.
    #[serde(skip)]
    pub(crate) cx: ValueCx,
}

impl DialogValue {
    /// The command's parameters: the value over the parameters the dialog opened with ([`values::to_params`]).
    pub(crate) fn params(&self, edited: bool) -> Value {
        values::to_params(&self.value, &self.cx, edited)
    }
}

/// The dialog's automation fields: the command's parameters.
fn json_form(value: &DialogValue, edited: bool) -> Map<String, Value> {
    match value.params(edited) {
        Value::Object(params) => params,
        _ => Map::new(),
    }
}

/// The open adjustment dialog's context in the app: what it was opened for, not what it shows (the value is the host's).
pub(crate) struct OpenAdjust {
    /// The dialog's id on the host.
    pub(crate) id: DialogId,
    /// The adjustment kind (`levels`, `curves`, …).
    pub(crate) kind: String,
    /// The command OK runs (`image.adjustments.<kind>`).
    pub(crate) command: String,
    /// The colour mode the dialog seeds and parses in: a mask, saved channel or Quick Mask holds gray levels whatever
    /// the document's mode, so its curve is a neutral one and carries no Lab or CMYK records (#5335).
    pub(crate) mode: ColorMode,
    /// The layer and isolated plane the dialog edits.
    pub(crate) target: ToneTarget,
    /// A captured Smart Filter's index and target: the dialog edits that filter's settings, in document colour.
    pub(crate) smart_filter: Option<(usize, Value)>,
    /// The target did not resolve at open: the dialog shows defaults and seeds again once it does.
    pub(crate) unresolved: bool,
    /// The parameters before the armed point picker's last sample, which a second sample of the same picker replaces.
    pub(crate) picker_base: Option<Value>,
    /// The picker and parameters its last sample produced: the sample is the latest edit while the parameters still match.
    picked: Option<(TonePicker, Value)>,
    /// What the editor reads: histograms, channels, swatches. Rebuilt only when the target changes.
    pub(crate) setup: Arc<Mutex<EditorSetup>>,
    /// The recorded parameters the value was seeded from, for seeding again when an unresolved target resolves.
    recorded: Value,
    /// Only normal openings of Color Balance and Selective Color remember these interactive choices.
    remember_choices: bool,
    /// The captured parameters a Smart Filter edit lays over the recorded ones through the engine's normal form.
    normalized: Option<Value>,
}

/// The conversion context of a value in `mode` with the parameters `base` and the isolated plane `isolated`.
fn value_cx(mode: ColorMode, isolated: Option<photocraft_engine::channel_cmds::IsolatedCurveChannel>, base: Value) -> ValueCx {
    let mut cx = ValueCx::new(mode, base);
    cx.isolated = isolated;
    cx
}

/// The command parameters of the open adjustment dialog `id`: its value over the parameters it opened with, as OK runs
/// them ([`mark_serialized_curves`]), or `null` when `id` is not the open adjustment dialog.
pub fn command_params(app: &PhotocraftApp, id: DialogId) -> Value {
    let Some(open) = open_value(app).filter(|open| open.id == id) else { return Value::Null };
    let Some(mut params) = open_params(app) else { return Value::Null };
    mark_serialized_curves(open, &mut params);
    params
}

/// The dialog's curve is one the engine wrote (an eyedropper's anchor at hundredths of a level, a 17th point it
/// placed) with the points the editor adds held to 16: the command keeps it rather than refusing or truncating it.
/// Only a curve the command's own rules would change is marked, so whole-level curves of up to 16 points keep the
/// params a script would write.
fn mark_serialized_curves(open: &OpenAdjust, params: &mut Value) {
    let Some(object) = params.as_object_mut().filter(|_| open.smart_filter.is_none() && open.kind == "curves") else { return };
    let wide = object.values().filter_map(Value::as_array).any(|curve| {
        // A pencil map is an array of numbers, not of points, and keeps its own reader.
        let points: Vec<&Vec<Value>> = curve.iter().filter_map(Value::as_array).collect();
        points.len() > photocraft_engine::adjust_params::MAX_CURVE_PARAM_POINTS
            || points.iter().flat_map(|point| point.iter()).any(|v| v.as_f64().is_some_and(|level| level.fract() != 0.0))
    });
    if wide {
        object.insert(photocraft_engine::adjust_params::SERIALIZED_CURVES.into(), json!(true));
    }
}

/// The open dialog's context, while the host still holds that dialog.
pub(crate) fn open_value(app: &PhotocraftApp) -> Option<&OpenAdjust> {
    let open = app.adjust_open.as_ref()?;
    app.framework.dialogs.get_by_id::<HostedAdjustDialog>(open.id).map(|_| open)
}

/// The hosted dialog `id` names.
pub(crate) fn hosted(app: &PhotocraftApp, id: DialogId) -> Option<&HostedAdjustDialog> {
    app.framework.dialogs.get_by_id::<HostedAdjustDialog>(id)
}

#[cfg(test)]
/// The hosted dialog `id` names, for tests and automation that arm its picker or edit its value.
///
/// # Panics
/// When no adjustment dialog with this id is open.
pub(crate) fn hosted_mut(app: &mut PhotocraftApp, id: DialogId) -> &mut HostedAdjustDialog {
    app.framework.dialogs.get_mut_by_id::<HostedAdjustDialog>(id).expect("the adjustment dialog is open")
}

/// The open dialog's engine parameters: its value over the parameters it opened with.
pub(crate) fn open_params(app: &PhotocraftApp) -> Option<Value> {
    let open = open_value(app)?;
    let dialog = hosted(app, open.id)?;
    Some(dialog.value().params(dialog.edited()))
}

/// Whether `command` opens an adjustment dialog (when run without params).
pub fn has_dialog(command: &str) -> bool {
    command.strip_prefix(PREFIX).is_some_and(adjust_editors::has_editor)
}

/// The Levels/Curves dialog's target from panel state or explicit parameters, including filter masks.
/// Re-editing a captured Smart Filter always exposes its document-colour controls.
fn target_context(app: &PhotocraftApp, smart: Option<&(usize, Value)>, params: &Value) -> photocraft_engine::Result<ToneTarget> {
    if let Some((_, filter)) = smart {
        let (layer, _) = crate::smart_filter_dialog::validate_target(app, filter).map_err(photocraft_engine::EngineError::Other)?;
        return Ok(ToneTarget { layer: Some(layer), channel: None });
    }
    let mut params = params.clone();
    if params.get("target").is_none()
        && app.filter_mask_targeted()
        && let Some(object) = params.as_object_mut()
    {
        object.insert("target".into(), json!("filterMask"));
    }
    photocraft_engine::channel_cmds::resolve_tone_target(&app.session, app.layer_mask_targeted(), &params)
}

/// The colour mode the Levels/Curves dialog seeds and parses in (see [`OpenAdjust::mode`]).
fn curve_mode(app: &PhotocraftApp, kind: &str, target: &ToneTarget) -> ColorMode {
    let mode = app.session.active().map_or(ColorMode::Rgb, |s| s.doc.mode);
    if matches!(kind, "levels" | "curves") && target.channel.as_ref().is_some_and(|c| c.gray.is_some()) { ColorMode::Grayscale } else { mode }
}

/// Whether `picker` works for the dialog of `kind` in a document (or plane) of `mode`: all three in RGB, Black and
/// White in Grayscale. Levels also takes all three in CMYK, and Black and White in Lab (#25748, measured).
fn picker_supported(kind: &str, picker: TonePicker, mode: ColorMode) -> bool {
    match mode {
        ColorMode::Cmyk if kind == "levels" => true,
        ColorMode::Lab if kind == "levels" => picker != TonePicker::Gray,
        _ => picker.supported(mode == ColorMode::Rgb, adjust_editors::is_gray(mode)),
    }
}

/// Whether the armed `picker` can sample for the open dialog now: a resolved target in a mode the picker works in.
pub(crate) fn picker_applies(app: &PhotocraftApp, open: &OpenAdjust, picker: TonePicker) -> bool {
    matches!(open.kind.as_str(), "levels" | "curves")
        && app.session.active().is_some()
        && hosted(app, open.id).is_some_and(|dialog| target_context(app, open.smart_filter.as_ref(), &dialog.value().cx.base).is_ok())
        && picker_supported(&open.kind, picker, open.mode)
}

/// The Curves eyedropper of the engine for a tone picker.
fn eyedropper_of(picker: TonePicker) -> Option<(photocraft_engine::adjust_params::CurvesEyedropper, &'static str)> {
    use photocraft_engine::adjust_params::CurvesEyedropper;
    match picker {
        TonePicker::Black => Some((CurvesEyedropper::Black, "black")),
        TonePicker::Gray => Some((CurvesEyedropper::NeutralGray, "gray")),
        TonePicker::White => Some((CurvesEyedropper::White, "white")),
        _ => None,
    }
}

/// Edits the open dialog from engine parameters (automation's sets, a picker's sample, Auto): the addressing keys
/// (`target`, `layer`, `document`) retarget it, the rest become its value. An unresolved dialog that is retargeted seeds
/// again from the new address when it resolves. Refused parameters leave the value as it is.
pub fn apply_params(app: &mut PhotocraftApp, id: DialogId, params: &Value) -> bool {
    set_params(app, id, params, Change::Edit)
}

/// Edits the open dialog to a loaded preset's parameters as [`apply_params`] does, replacing its values outright: the
/// preset's own Master and Colorize sets are taken as they are, never swapped as a Colorize toggle swaps them, even
/// when its active values happen to match the shown ones.
fn replace_params(app: &mut PhotocraftApp, id: DialogId, params: &Value) -> bool {
    set_params(app, id, params, Change::Replace)
}

/// Seeds the open dialog from engine parameters as [`apply_params`] sets them, without counting as an edit: the
/// settings an opening restores.
fn seed_params(app: &mut PhotocraftApp, id: DialogId, params: &Value) -> bool {
    set_params(app, id, params, Change::Seed)
}

/// Whether a change of the dialog's value is the user's edit, an edit that replaces every value (a loaded preset), or
/// the value the dialog opens at.
#[derive(Clone, Copy, PartialEq)]
enum Change {
    Edit,
    Replace,
    Seed,
}

fn set_params(app: &mut PhotocraftApp, id: DialogId, params: &Value, change: Change) -> bool {
    let Some(open) = app.adjust_open.as_mut().filter(|open| open.id == id) else { return false };
    let Some(dialog) = app.framework.dialogs.get_mut_by_id::<HostedAdjustDialog>(id) else { return false };
    let mut shown = dialog.value().clone();
    let mut retargeted = false;
    for (key, address) in addressing(params) {
        if shown.cx.base.get(&key) != Some(&address) {
            retargeted = true;
            for held in [&mut shown.cx.base, &mut open.recorded] {
                if let Some(object) = held.as_object_mut() {
                    object.insert(key.clone(), address.clone());
                }
            }
        }
    }
    let mut read = if retargeted && open.unresolved { None } else { values::from_params(&open.kind, params, &shown.cx).ok() };
    let taken = read.is_some();
    let switch_only = change == Change::Edit && switches_colorize_only(&shown, params);
    if taken
        && open.kind == "gradientMap"
        && let Some(base) = shown.cx.base.as_object_mut()
    {
        if let Some(source) = params.get("source") {
            base.remove("stops");
            base.insert("source".into(), source.clone());
        } else if params.get("stops").is_some_and(|stops| !stops.is_null()) {
            base.remove("source");
        }
    }
    // The Hue/Saturation editor holds the active set only; the hidden one goes out through the
    // base (#14747). Named sets the parameters give (a loaded preset, #14756) replace the ones the
    // dialog opened with, so a stale hidden set does not come back with them.
    if taken
        && open.kind == "hueSaturation"
        && let Some(base) = shown.cx.base.as_object_mut()
    {
        for key in ["masterValues", "colorizeValues"] {
            if let Some(set) = params.get(key) {
                base.insert(key.into(), set.clone());
            }
        }
    }
    if switch_only && let Some(value) = read.as_mut() {
        values::switch_hue_saturation_set(&shown.value, value, &mut shown.cx.base);
    }
    match read {
        Some(value) if change != Change::Seed => *dialog.value_mut() = DialogValue { value, ..shown },
        Some(value) => dialog.seed(DialogValue { value, ..shown }),
        // The address is the dialog's context, not a setting: a refused value keeps the retarget.
        None if retargeted => dialog.seed(shown),
        None => {}
    }
    taken || (retargeted && open.unresolved)
}

/// Whether `params` change nothing of the shown Hue/Saturation's sets: an automation set of `colorize` sends the
/// dialog's parameters back with only that flag switched, which swaps the sets as the checkbox does. A loaded preset
/// brings its own sets and replaces them instead ([`replace_params`] never asks this).
fn switches_colorize_only(shown: &DialogValue, params: &Value) -> bool {
    let AdjustValue::HueSaturation { value } = &shown.value else { return false };
    let same = |key: &str, now: f64| params.get(key).and_then(Value::as_f64) == Some(now);
    same("hue", value.hue)
        && same("saturation", value.saturation)
        && same("lightness", value.lightness)
        && ["masterValues", "colorizeValues"].iter().all(|key| params.get(*key) == shown.cx.base.get(*key))
}

/// The parameter keys that address the command (not settings): they stay when parameters are replaced.
fn addressing(params: &Value) -> Map<String, Value> {
    params
        .as_object()
        .map(|p| p.iter().filter(|(key, _)| matches!(key.as_str(), "target" | "layer" | "document")).map(|(k, v)| (k.clone(), v.clone())).collect())
        .unwrap_or_default()
}

/// Sample the committed colour composite or targeted grayscale plane and set the armed Levels or Curves point on the
/// open dialog's value. Returns true when an armed picker consumed the pointer event, even if the point was outside
/// the image, transparent or in a mode the picker does not work in: nothing changes then and the picker stays armed.
///
/// The sample replaces the picker's own previous one: it is laid over the parameters from before that sample while
/// they are still the dialog's latest edit, so a second click with one picker moves its point instead of adding one.
pub(crate) fn pick(app: &mut PhotocraftApp, at: [f64; 2]) -> bool {
    let Some(open) = open_value(app) else { return false };
    let id = open.id;
    let Some(picker) = hosted(app, id).and_then(|dialog| dialog.picker()) else { return false };
    if !matches!(open.kind.as_str(), "levels" | "curves") {
        return false;
    }
    let (kind, mode) = (open.kind.clone(), open.mode);
    let gray = open.target.channel.as_ref().is_some_and(|c| c.gray.is_some());
    let base = hosted(app, id).map_or(Value::Null, |dialog| dialog.value().cx.base.clone());
    let resolved = target_context(app, open.smart_filter.as_ref(), &base).err().map(|error| error.to_string());
    let current = open_params(app).unwrap_or(Value::Null);
    let base = match open.picked.as_ref() {
        Some((last, result)) if *last == picker && *result == current => open.picker_base.clone().unwrap_or_else(|| current.clone()),
        _ => current,
    };
    if let Some(error) = resolved {
        app.ui.status = error;
        return true;
    }
    let Some((eyedropper, point)) = eyedropper_of(picker) else { return true };
    if !picker_supported(&kind, picker, mode) {
        return true;
    }
    let adjustment = if gray {
        // Off the image nothing changes, as for the colour composite; a gray plane has no transparency to miss.
        let inside = |v: f64, end: u32| v >= 0.0 && v < f64::from(end);
        if !app.session.active().is_some_and(|s| inside(at[0], s.doc.size.width) && inside(at[1], s.doc.size.height)) {
            return true;
        }
        let mut params = app.with_mask_target(&format!("{PREFIX}{kind}"), base.clone());
        let Some(object) = params.as_object_mut() else {
            app.ui.status = "Invalid eyedropper parameters".into();
            return true;
        };
        object.insert("eyedropper".into(), json!({"point": point, "at": at, "size": app.ui.tool_options.eyedropper.size.pixels()}));
        photocraft_engine::adjust_params::destructive_eyedropper(&app.session, &kind, &params)
            .and_then(|a| a.ok_or_else(|| photocraft_engine::EngineError::Other("missing eyedropper adjustment".into())))
    } else if kind == "levels" && matches!(mode, ColorMode::Cmyk | ColorMode::Lab) {
        // The ink and Lab rows take the document's own channel values at the click, which the command's `at` reads
        // (#25748); a display colour only approximates them. Off the image or on transparency nothing changes, as in RGB.
        if crate::canvas::composite_color(app, at[0], at[1]).is_none() {
            return true;
        }
        // The Lab points move Lightness alone, the CMYK ones the colour inks: on a colour set without them nothing changes either.
        let addressed = hosted(app, id).map_or(Value::Null, |dialog| dialog.value().cx.base.clone());
        let colors = photocraft_engine::color_channels::target(&app.session, &addressed).ok().flatten();
        if mode == ColorMode::Lab && colors.is_some_and(|colors| !colors.indices().any(|k| k == 0)) {
            return true;
        }
        // The CMYK points set the cyan, magenta and yellow rows only: with just the black ink targeted nothing changes.
        if mode == ColorMode::Cmyk && colors.is_some_and(|colors| photocraft_engine::adjust_params::check_cmyk_pick_target(colors).is_err()) {
            return true;
        }
        let mut params = if base.is_object() { base.clone() } else { json!({}) };
        if let Some(object) = params.as_object_mut() {
            let size = app.ui.tool_options.eyedropper.size.pixels();
            object.insert("eyedropper".into(), json!({"point": point, "at": at, "size": size, "zoom": f64::from(app.current_zoom())}));
        }
        photocraft_engine::adjust_params::eyedropper_from_params(&app.session, &kind, &params)
            .and_then(|a| a.ok_or_else(|| photocraft_engine::EngineError::Other("missing eyedropper adjustment".into())))
    } else {
        let Some(sample) = crate::canvas::composite_color(app, at[0], at[1]) else { return true };
        photocraft_engine::adjust_params::adjustment_eyedropper(&kind, &base, eyedropper, sample, mode)
    };
    let adjustment = match adjustment {
        Ok(adjustment) => adjustment,
        Err(error) => {
            app.ui.status = error.to_string();
            return true;
        }
    };
    // Scalar samples retain their native precision. The colour picker keeps its existing hundredth-level
    // curve-point convention, independently of source sample depth.
    let mut params =
        if gray { photocraft_engine::adjust_params::to_dialog_params(&adjustment) } else { photocraft_engine::adjust_params::to_params(&adjustment) };
    if let (Value::Object(object), Some(dialog)) = (&mut params, hosted(app, id)) {
        object.extend(addressing(&dialog.value().cx.base));
    }
    // A Lab colour set keeps its combined record apart from Lightness, which the picked rows' root aliases: carry the
    // dialog's combined record over the pick (#25748).
    if !gray
        && mode == ColorMode::Lab
        && base.get("__combinedLab").and_then(Value::as_bool) == Some(true)
        && let Value::Object(object) = &mut params
    {
        for key in ["inBlack", "gamma", "inWhite", "outBlack", "outWhite"] {
            match base.get(key) {
                Some(value) => object.insert(key.into(), value.clone()),
                None => object.remove(key),
            };
        }
        object.insert("__combinedLab".into(), json!(true));
    }
    if !apply_params(app, id, &params) {
        return true;
    }
    let result = open_params(app).unwrap_or(Value::Null);
    if let Some(open) = app.adjust_open.as_mut() {
        open.picker_base = Some(base);
        open.picked = Some((picker, result));
    }
    true
}

/// The curve's output at each whole input level 0..=255, in levels, through the engine's interpolation of `points`
/// (levels): the sampler `CurvesPanel` draws and inserts points with.
fn curve_levels(points: &[[f32; 2]]) -> Vec<f32> {
    let curve: Vec<_> = points.iter().map(|q| photocraft_doc::adjust::CurvePoint { input: q[0] / 255.0, output: q[1] / 255.0 }).collect();
    let lut = photocraft_compose::adjust::curve_lut(&curve);
    let last = lut.len().saturating_sub(1) as f32;
    (0..256).map(|level| lut.get((level as f32 / 255.0 * last).round() as usize).map_or(level as f32, |output| (output * 255.0).round())).collect()
}

/// ⌘/Ctrl-click on the image with Curves open (#7325): a point on the curve shown in the dialog at the clicked pixel's
/// tone, at the output the curve gives there rounded to a whole level, so the image barely changes (where the curve is
/// clipped at 0 or 255 the point re-shapes it, as a click on the graph there does); with `every_channel` (Shift) one on
/// each colour channel instead, at that channel's value. The pixel comes from the same merged composite as the
/// eyedroppers. Returns true when Curves is open: the click is the dialog's even when nothing is added (pencil curve,
/// Lab or CMYK, a mask or saved channel target, outside the image, a full curve).
pub(crate) fn add_point(app: &mut PhotocraftApp, at: [f64; 2], every_channel: bool) -> bool {
    let Some(open) = open_value(app).filter(|open| open.kind == "curves") else { return false };
    let id = open.id;
    let Some(base) = hosted(app, id).map(|dialog| &dialog.value().cx.base) else { return false };
    let names_plane =
        base.get("target").is_some_and(|target| matches!(target.as_str(), Some("mask" | "filterMask" | "quickMask")) || target.get("channel").is_some());
    // A mask, saved channel or Quick Mask holds its own gray levels, not the composite's.
    let gray_plane = open.target.channel.as_ref().is_some_and(|c| c.gray.is_some());
    let isolated = open.target.channel.clone();
    if names_plane {
        return true;
    }
    let Some(mode) = app.session.active().map(|s| s.doc.mode) else { return true };
    if !matches!(mode, ColorMode::Rgb | ColorMode::Grayscale) {
        app.ui.status = tl!("Unavailable in this color mode").into();
        return true;
    }
    if gray_plane {
        return true;
    }
    let Some(sample) = crate::canvas::composite_color(app, at[0], at[1]) else { return true };
    let Some(dialog) = app.framework.dialogs.get_mut_by_id::<HostedAdjustDialog>(id) else { return true };
    let channels = values::tone_channels(photocraft_engine::adjust_params::default_space(mode), adjust_editors::is_gray(mode), isolated.as_ref());
    let shown = dialog.channel();
    let mut value = dialog.value().clone();
    let AdjustValue::Curves { curves, .. } = &mut value.value else { return true };
    let added = CurvesPanel::add_point_from_sample(curves, &channels, shown, Srgba::from_rgb_array(sample), every_channel, &curve_levels);
    if let Some(index) = added {
        *dialog.value_mut() = value;
        dialog.select_point(index);
        // The next sample of a picker starts from the curve with this point.
        if let Some(open) = app.adjust_open.as_mut() {
            open.picker_base = None;
            open.picked = None;
        }
    }
    true
}

/// Settings an adjustment dialog keeps from its last OK although it opens at its neutral ones:
/// the reference application's Photo Filter reopens at Warming Filter (85) and 25 % every time,
/// but with Preserve Luminosity as last confirmed (measured 2026-11-08, #9879). ⌥ still reopens
/// at all the last settings ([`open_last`]).
const KEEPS_LAST: &[(&str, &str)] = &[("photoFilter", "preserveLuminosity")];
const COLOR_BALANCE_PREVIEW: &str = "ui.colorBalancePreview";

// Selective Color keeps these two choices only for this session (#26546). The full saved settings still serve Open Last.
fn selective_method() -> egui::Id {
    egui::Id::unique("selective-color-method")
}

fn selective_preview() -> egui::Id {
    egui::Id::unique("selective-color-preview")
}

/// The saved-tier key of the settings last confirmed in the dialog of `kind`.
pub fn last_key(kind: &str) -> SaveKey {
    SaveKey::named(format!("photocraft.adjust.last.{kind}"))
}

/// The settings last confirmed in the dialog of `kind`, if any.
fn last_confirmed(app: &PhotocraftApp, kind: &str) -> Option<Value> {
    saved_value::<Option<Value>>(app.ctx(), &last_key(kind))
}

/// A normal Color Balance dialog shares just Preserve Luminosity with the engine's layer commands.
fn dialog_start_params(app: &PhotocraftApp, command: &str) -> Value {
    if command == "image.adjustments.colorBalance" {
        json!({"preserveLuminosity": app.session.edit_state.color_balance_preserve_luminosity.unwrap_or(true)})
    } else {
        json!({})
    }
}

/// Opens the dialog for `command` at the kind's neutral settings, except the settings the dialog
/// remembers and the shared Color Balance choice.
pub fn open(app: &mut PhotocraftApp, command: &str) -> Result<DialogId, String> {
    let kind = command.strip_prefix(PREFIX).unwrap_or_default();
    let remember_choices = matches!(kind, "colorBalance" | "selectiveColor");
    let id =
        open_on_target(app, command, &dialog_start_params(app, command), remember_choices).map_err(|reason| reason.unwrap_or_else(|| refusal(app, command)))?;
    let last = last_confirmed(app, kind);
    let mut kept: Map<String, Value> = KEEPS_LAST
        .iter()
        .filter(|(k, _)| *k == kind)
        .filter_map(|(_, key)| last.as_ref()?.get(*key).filter(|v| v.is_boolean()).map(|v| ((*key).to_owned(), v.clone())))
        .collect();
    if kind == "selectiveColor"
        && let Some(method) = app.ctx().data(|data| data.get_temp::<craft::imaging::ui::adjust::SelectiveMethod>(selective_method()))
    {
        kept.insert("method".into(), json!(method));
    }
    if !kept.is_empty()
        && let Some(Value::Object(mut params)) = open_params(app)
    {
        params.extend(kept);
        seed_params(app, id, &Value::Object(params));
    }
    Ok(id)
}

/// Why `command` has no dialog to open when the editor gave no reason of its own: no document, or no adjustment of
/// that name.
fn refusal(app: &PhotocraftApp, command: &str) -> String {
    if app.session.active().is_none() { "no document".to_string() } else { format!("{command} has no dialog") }
}

/// Why a dialog did not open: `Some` is the editor's refusal of these parameters, to show the user (a CMYK Channel
/// Mixer, #8047); `None` means there is no dialog for them.
pub(crate) type Refused = Option<String>;

/// Opens a neutral adjustment dialog using the current edit target.
pub fn open_neutral(app: &mut PhotocraftApp, command: &str) -> Option<DialogId> {
    open_with_params(app, command, &json!({}))
}

/// Seed an Action's dialog only after resolving its recorded target, so document-space
/// defaults cannot overwrite the target's neutral grayscale values.
pub(crate) fn open_with_params(app: &mut PhotocraftApp, command: &str, params: &Value) -> Option<DialogId> {
    open_with_params_checked(app, command, params).ok()
}

/// [`open_with_params`], with the reason it did not open.
pub(crate) fn open_with_params_checked(app: &mut PhotocraftApp, command: &str, params: &Value) -> Result<DialogId, Refused> {
    open_on_target(app, command, params, false)
}

fn open_on_target(app: &mut PhotocraftApp, command: &str, params: &Value, remember_choices: bool) -> Result<DialogId, Refused> {
    let mut params = if params.is_null() { json!({}) } else { Value::Object(params.as_object().ok_or(None)?.clone()) };
    if command == "image.adjustments.gradientMap" {
        supply_gradient_map_source(&mut params, || gradient_map_default_source(gradient_map_swatches(&app.session.tools)));
    }
    let params = complete_params(app, command, &params).unwrap_or(params);
    let mut params = app.with_mask_target(command, params);
    if params.get("target").is_none()
        && let Some(colors) = photocraft_engine::color_channels::selected(&app.session)
        && let Some(object) = params.as_object_mut()
    {
        object.insert("target".into(), colors.params());
    }
    open_hosted(app, command, params, None, None, remember_choices)
}

/// [`open_smart_filter_checked`] without the reason (the tests' form).
#[cfg(test)]
pub(crate) fn open_smart_filter(app: &mut PhotocraftApp, command: &str, params: &Value, target: Value) -> Option<DialogId> {
    open_smart_filter_checked(app, command, params, target).ok()
}

/// Reopen a captured Smart Filter with document-colour defaults, independent of channel targeting.
/// Only the caller's validated snapshot may supply the Smart Filter target. When it does not open, the reason: the
/// Layers panel shows an editor's refusal (#8047).
pub(crate) fn open_smart_filter_checked(app: &mut PhotocraftApp, command: &str, params: &Value, target: Value) -> Result<DialogId, Refused> {
    let completed = complete_params(app, command, params);
    let mut recorded = completed.as_ref().unwrap_or(params).as_object().cloned().unwrap_or_default();
    recorded.retain(|key, _| !key.starts_with("__"));
    let index = target.get("index").and_then(Value::as_u64).and_then(|i| usize::try_from(i).ok()).ok_or(None)?;
    open_hosted(app, command, Value::Object(recorded), Some((index, target)), Some(params.clone()), false)
}

/// What an opening seeds: the value, its conversion context and the target it resolved.
struct Seeded {
    value: AdjustValue,
    cx: ValueCx,
    target: ToneTarget,
    mode: ColorMode,
    unresolved: bool,
}

/// Seed the dialog from `recorded`: defaults for the kind and mode, the recorded parameters over them, the gray alias
/// resolved before the defaults (Levels' alias would otherwise override visible control edits, while Curves' default
/// points would hide the alias entirely), an invalid gray alias kept for the engine to refuse at OK, Selective Color's
/// `colors` row kept. With `normalized` (a Smart Filter edit: the captured parameters) those then replace the parameters
/// through the engine's own reading of them, so a Lab `lightness` default cannot be read over recorded `points`. An
/// unresolved Levels/Curves target opens with defaults and seeds again in [`take`] once it resolves.
fn seed(app: &PhotocraftApp, kind: &str, recorded: &Value, smart: Option<&(usize, Value)>, normalized: Option<&Value>) -> Result<Seeded, Refused> {
    let resolved = target_context(app, smart, recorded);
    let valid_target = !matches!(kind, "levels" | "curves") || resolved.is_ok();
    let target = resolved.unwrap_or_else(|_| ToneTarget { layer: app.session.active().and_then(|s| s.active_layer), channel: None });
    let mode = curve_mode(app, kind, &target);
    let defaults = if valid_target { Some(photocraft_engine::adjust_params::default_for(kind, mode).map_err(|_| None)?) } else { None };
    let tone_kind = matches!(kind, "levels" | "curves");
    let gray_target = tone_kind && target.channel.as_ref().is_some_and(|c| c.gray.is_some());
    let color_set = if tone_kind { target.channel.as_ref().and_then(|c| c.components) } else { None };
    let supplied = recorded.as_object().cloned().unwrap_or_default();
    let mut supplied = if gray_target {
        photocraft_engine::adjust_params::gray_tone_params(&Value::Object(supplied)).as_object().cloned().unwrap_or_default()
    } else {
        supplied
    };
    if valid_target && tone_kind && supplied.contains_key("gray") {
        let params = Value::Object(supplied.clone());
        let canonical = if let Some(colors) = color_set {
            photocraft_engine::color_channels::tone_dialog_params(kind, &params, mode, colors)
        } else {
            photocraft_engine::adjust_params::from_params(kind, &params, None, mode).map(|a| photocraft_engine::adjust_params::to_dialog_params(&a))
        };
        if let Ok(Value::Object(canonical)) = canonical {
            supplied = photocraft_engine::adjust_params::gray_tone_params(&params).as_object().cloned().unwrap_or_default();
            supplied.remove("gray");
            supplied.remove("smooth"); // Already applied by parsing; never smooth a second time.
            supplied.extend(canonical);
            // A Lab set's canonical parameters carry the true combined record, which the editor reads only when flagged.
            if color_set.is_some() && mode == ColorMode::Lab {
                supplied.insert("__combinedLab".into(), json!(true));
            }
        }
    }
    let mut params = Map::new();
    let mut defaults_only = Map::new();
    if let Some(defaults) = defaults
        && let Value::Object(mut p) = photocraft_engine::adjust_params::to_params(&defaults)
    {
        defaults_only = p.clone();
        // An invalid gray alias must reach engine validation: seeded identity points would
        // otherwise override it. Valid aliases were already canonicalized above.
        if kind == "curves" && supplied.get("gray").is_some_and(|v| !v.is_null()) && supplied.get("points").is_none_or(Value::is_null) {
            p.remove("points");
        }
        if kind == "gradientMap" && supplied.get("source").is_some_and(Value::is_object) {
            p.remove("stops");
        }
        params.extend(p);
    }
    params.extend(supplied);
    if let Some(captured) = normalized
        && let Ok(adjustment) = photocraft_engine::adjust_params::from_params(kind, captured, None, mode)
        && let Value::Object(mut settings) = photocraft_engine::adjust_params::to_dialog_params(&adjustment)
    {
        // Selective Color's chosen row is editor state, absent from the normalized adjustment.
        if kind == "selectiveColor"
            && let Some(colors) = captured.get("colors")
        {
            settings.insert("colors".into(), colors.clone());
        }
        // The normalized pencil maps already include any recorded smoothing: replacing the parameters drops the old count.
        params.retain(|key, _| matches!(key.as_str(), "target" | "layer" | "document"));
        params.extend(settings);
    }
    let base = Value::Object(params);
    let cx = value_cx(mode, target.channel.clone(), base.clone());
    // A CMYK Channel Mixer has no framework editor yet (#8047): no dialog, rather than RGB sliders over its inks. Checked
    // before the defaults fallback too, which in an RGB or Lab document reads (RGB defaults) and would open the RGB
    // editor over a Smart Filter's ink keys.
    let value = match values::from_params(kind, &base, &cx) {
        Err(err) if err == values::CMYK_MIXER_UNAVAILABLE => return Err(Some(err)),
        read => read.or_else(|_| values::from_params(kind, &Value::Object(defaults_only), &cx)),
    };
    let value = match value {
        Ok(value) => value,
        Err(err) if err == values::CMYK_MIXER_UNAVAILABLE => return Err(Some(err)),
        Err(_) => AdjustValue::default(),
    };
    Ok(Seeded { value, cx, target, mode, unresolved: !valid_target })
}

/// Whether the kind's editor shows a histogram.
fn needs_histogram(kind: &str) -> bool {
    matches!(kind, "levels" | "curves" | "threshold")
}

/// Whether the dialog shows a gray document or plane.
fn gray_context(app: &PhotocraftApp, kind: &str, target: &ToneTarget) -> bool {
    let plane = matches!(kind, "levels" | "curves") && target.channel.as_ref().is_some_and(|c| c.gray.is_some());
    plane || app.session.active().is_some_and(|s| adjust_editors::is_gray(s.doc.mode))
}

/// What the kind's editor reads, built from the app once per opening and again when the target changes: the
/// histograms of the target's pixels (a mask or saved channel's curve edits that plane's own levels, so its histogram
/// describes it, not the colour layers beneath, #5335), the tone channels (none for an `unresolved` target), swatches and gradient presets.
fn build_setup(app: &mut PhotocraftApp, kind: &str, target: &ToneTarget, mode: ColorMode, unresolved: bool) -> EditorSetup {
    let space = photocraft_engine::adjust_params::default_space(mode);
    let gray_plane = if matches!(kind, "levels" | "curves") { target.channel.as_ref().and_then(|c| c.gray) } else { None };
    let gray = gray_context(app, kind, target);
    let histograms = match target.layer {
        Some(layer) if needs_histogram(kind) => {
            let source = match gray_plane {
                Some(surface) => HistSource::Channel { layer, surface },
                None => match target.channel.as_ref().and_then(|c| c.components) {
                    Some(colors) => HistSource::Colors { layer, colors },
                    None => HistSource::Layer(layer),
                },
            };
            let scope = if kind == "threshold" && matches!(source, HistSource::Layer(_)) { tone::HistScope::Selection } else { tone::HistScope::WholeInput };
            let counted = tone::histograms_with_scope(app, source, space, scope);
            values::panel_histograms(&counted, space, gray, target.channel.as_ref())
        }
        _ => Vec::new(),
    };
    let pickers_unavailable = ![TonePicker::Black, TonePicker::Gray, TonePicker::White].iter().any(|picker| picker_supported(kind, *picker, mode));
    EditorSetup {
        // An unresolved Action target has no channels to show: the panel draws no Channel select.
        channels: if unresolved && matches!(kind, "levels" | "curves") {
            ToneChannels::listed(Vec::new())
        } else {
            values::tone_channels(space, gray, target.channel.as_ref())
        },
        histograms,
        pickers_unavailable,
        gray_picker_unavailable: !pickers_unavailable && !picker_supported(kind, TonePicker::Gray, mode),
        gradients: if kind == "gradientMap" { adjust_editors::gradient_presets(app) } else { Vec::new() },
        swatches: if kind == "gradientMap" { gradient_map_swatches(&app.session.tools) } else { adjust_editors::swatches(app) },
        tone: None,
        stale: false,
        reported_clipping: Arc::new(Mutex::new(None)),
        curves_current: (kind == "curves").then(|| app.session.presets().curves_preset.clone()).flatten(),
        white_balance: None,
        curve_field_levels: app.session.active().and_then(|st| adjust_editors::curve_field_levels(st.doc.depth)),
        depth: app.session.active().map_or(photocraft_doc::SampleType::U8, |st| st.doc.depth),
    }
}

/// The kind's editor over a setup the app can replace when the target changes.
fn shared_editor(
    kind: String,
    setup: Arc<Mutex<EditorSetup>>,
    selective_opening: Option<u64>,
) -> impl for<'b> Fn(&mut egui::Ui, &mut DialogValue, &mut AdjustDialogCx<'b>) -> Option<AdjustAsk> + Send + 'static {
    move |ui, value, cx| {
        let setup = {
            let mut shared = setup.lock().ok()?;
            let pass = shared.clone();
            // Supply a reset tone for one pass, then let the editor remember later radio picks.
            shared.tone = None;
            pass
        };
        if setup.stale {
            ui.label(tl!("The adjustment target is missing or unavailable.").to_string());
            return None;
        }
        if setup.tone == Some(ColorBalanceTone::Midtones) {
            announce(ui.ctx(), tl!("Color Balance reset. Midtones selected.").to_string(), Politeness::Polite);
        }
        let before = (kind == "hueSaturation").then(|| value.value.clone());
        // The editor keeps its range picker in widget memory. Give each normal opening
        // a fresh scope so it starts on Reds, but keep that scope through Alt-Reset.
        let draw = |ui: &mut egui::Ui| adjust_editors::dialog_editor(&kind, setup)(ui, &mut value.value, cx);
        let ask = match selective_opening {
            Some(pass) => ui.push_id(pass, draw).inner,
            None => draw(ui),
        };
        if let Some(before) = before {
            values::switch_hue_saturation_set(&before, &mut value.value, &mut value.cx.base);
        }
        ask
    }
}

/// The Levels dialog's button column (#25727, measured): OK, Cancel, Auto, Options… (#25743), the three point pickers in
/// one row, then Preview. Auto is the first footer button, whose press the Levels editor reads as
/// `AdjustDialogCx::pressed == Some(0)`, and Options… the second (`Some(1)`).
/// The pickers follow the setup of the pass, as the editor does, so a retarget or a mode change reaches them too.
fn levels_column(dialog: FrameworkDialog<DialogValue, AdjustAsk>, setup: Arc<Mutex<EditorSetup>>) -> FrameworkDialog<DialogValue, AdjustAsk> {
    let pickers = setup.clone();
    dialog
        .button_place(ButtonPlace::Side)
        .footer_button(move |ui, _, channel| {
            // A missing target shows no editor: there is nothing for Auto to measure.
            let histograms = setup.lock().ok().filter(|setup| !setup.stale).map(|setup| setup.histograms.clone()).unwrap_or_default();
            // The panel clamps the stored channel to the ones it lists; Auto follows the channel it shows.
            LevelsPanel::auto_button(ui, &histograms, channel.min(histograms.len().saturating_sub(1)))
        })
        // Options… follows Auto (#25743): its press is the second footer button's, `AdjustDialogCx::pressed == Some(1)`.
        .footer_button(|ui, _, _| LevelsPanel::auto_options_button(ui))
        .side_controls(move |ui, cx| {
            let Ok(setup) = pickers.lock().map(|setup| (setup.stale, setup.pickers_unavailable, setup.gray_picker_unavailable, setup.channels.is_gray()))
            else {
                return;
            };
            let (stale, unavailable, no_gray, gray_channels) = setup;
            let mut row = TonePickerRow::new(Bind::bound(&mut *cx.picker)).uncaptioned();
            // A missing target has no point to set: an armed picker lets no canvas press through the dialog then.
            if let Some(canvas) = cx.canvas.filter(|_| !stale) {
                row = row.canvas(canvas);
            }
            if unavailable {
                row = row.unavailable();
            }
            // A grey document has no Neutral Gray point; a missing target has no point to set at all.
            for picker in TonePicker::ALL {
                let off = stale || (picker == TonePicker::Gray && (no_gray || gray_channels || cx.context.is_gray()));
                row = row.enabled_picker(picker, !off);
            }
            let _ = row.show(ui);
        })
}

/// Alt+Cancel (Reset) restores engine defaults for the kind and the dialog's mode. The host passes the live value first
/// and the opening value second.
fn reset_target(kind: String, gradient_map: Option<Arc<Mutex<EditorSetup>>>) -> impl Fn(&DialogValue, &DialogValue) -> DialogValue + Send + 'static {
    move |live, opened| {
        let (mode, isolated) = (opened.cx.mode, opened.cx.isolated.clone());
        let mut reset_context = opened.cx.clone();
        // Reset forgets Hue/Saturation's hidden set, as the Properties panel's Reset does (#14747): the
        // Colorize box then carries the reset values over, and a saved preset holds no stale set.
        if kind == "hueSaturation"
            && let Some(base) = reset_context.base.as_object_mut()
        {
            base.remove("masterValues");
            base.insert("colorizeValues".into(), Value::Null);
        }
        let params = if let Some(setup) = &gradient_map {
            let Ok(setup) = setup.lock() else { return opened.clone() };
            let source = gradient_map_default_source(setup.swatches);
            if let Some(base) = reset_context.base.as_object_mut() {
                base.remove("stops");
                base.insert("source".into(), source.clone());
            }
            json!({"source": source})
        } else {
            let Ok(defaults) = photocraft_engine::adjust_params::default_for(&kind, mode) else { return opened.clone() };
            let mut params = photocraft_engine::adjust_params::to_params(&defaults);
            // Photo Filter's Reset leaves Preserve Luminosity as the user left it (#25857).
            if let (AdjustValue::PhotoFilter { value }, Some(object)) = (&live.value, params.as_object_mut()) {
                object.insert("preserveLuminosity".into(), json!(value.preserve_luminosity));
            }
            params
        };
        let cx = value_cx(mode, isolated, params.clone());
        let value = values::from_params(&kind, &params, &cx).unwrap_or_else(|_| opened.value.clone());
        DialogValue { value, cx: reset_context }
    }
}

/// Opens the dialog for `command` over `recorded` parameters (and a captured Smart Filter's `smart` index and target).
fn open_hosted(
    app: &mut PhotocraftApp,
    command: &str,
    recorded: Value,
    smart: Option<(usize, Value)>,
    normalized: Option<Value>,
    remember_choices: bool,
) -> Result<DialogId, Refused> {
    let kind = command.strip_prefix(PREFIX).filter(|k| adjust_editors::has_editor(k)).ok_or(None)?.to_owned();
    let spec = photocraft_engine::commands::find(command).ok_or(None)?;
    let seeded = seed(app, &kind, &recorded, smart.as_ref(), normalized.as_ref())?;
    // A dialog this one replaces on the host ends its Actions step with it.
    if let Some(previous) = app.adjust_open.take()
        && hosted(app, previous.id).is_some()
        && let Some(token) = crate::actions::token_of(app, previous.id)
    {
        crate::actions::abandoned(app, token);
    }
    let setup = Arc::new(Mutex::new(build_setup(app, &kind, &seeded.target, seeded.mode, seeded.unresolved)));
    let gray = gray_context(app, &kind, &seeded.target);
    let dynamic = app.session.prefs().interface.dynamic_color_sliders;
    let selective_opening = (remember_choices && kind == "selectiveColor").then(|| app.ctx().cumulative_pass_nr());
    let value = DialogValue { value: seeded.value, cx: seeded.cx };
    let mut dialog = FrameworkDialog::new(
        format!("photocraft.adjust.{kind}"),
        super::filter_dialog::title_of(spec.label),
        value,
        shared_editor(kind.clone(), setup.clone(), selective_opening),
    )
    .context(dynamic, gray)
    .json_form(json_form)
    .held_ok();
    if kind == "colorBalance" {
        let setup = setup.clone();
        dialog = dialog.reset_with(move |current, _| {
            // Reset the shifts on the live value so Preserve Luminosity stays as the user left it.
            let mut reset = current.clone();
            if let AdjustValue::ColorBalance { value } = &mut reset.value {
                value.reset();
                if let Ok(mut shared) = setup.lock() {
                    shared.tone = Some(ColorBalanceTone::Midtones);
                }
            }
            reset
        });
    } else if selective_opening.is_some() {
        // Only a normal opening keeps Method on Reset. The editor owns the range picker.
        dialog = dialog.reset_with(|live, opened| {
            let mut reset = opened.clone();
            if let AdjustValue::SelectiveColor { mut value } = live.value {
                value.ranges = Default::default();
                reset.value = AdjustValue::SelectiveColor { value };
            }
            reset
        });
    } else {
        dialog = dialog.reset_with(reset_target(kind.clone(), (kind == "gradientMap").then(|| setup.clone())));
    }
    let canvas = app.session.active_index().map(|idx| crate::canvas::document_display::CanvasHost::primary(app, idx).canvas_id());
    if let Some(canvas) = canvas {
        dialog = dialog.canvas(canvas);
    }
    let preview_key = selective_opening.map(|_| selective_preview());
    if let Some(key) = preview_key {
        dialog = dialog.preview(app.ctx().data(|data| data.get_temp::<bool>(key)).unwrap_or(true));
    } else if kind == "colorBalance" && smart.is_none() {
        let preview = app.session.prefs().dialogs.get(COLOR_BALANCE_PREVIEW).and_then(Value::as_bool).unwrap_or(true);
        dialog = dialog.preview(preview);
    }
    if kind == "curves" {
        dialog = dialog.resizable(true).remember(SaveKey::new("photocraft.adjust.curves"));
    }
    if kind == "levels" {
        dialog = levels_column(dialog, setup.clone());
    }
    let side = match kind.as_str() {
        "exposure" => Some(("exposure", tl!("Exposure").to_string(), adjust_editors::exposure_dialog_rows as fn(&mut egui::Ui, &mut AdjustValue) -> bool)),
        "posterize" => Some(("posterize", tl!("Posterize").to_string(), adjust_editors::posterize_dialog_rows as fn(&mut egui::Ui, &mut AdjustValue) -> bool)),
        "vibrance" => Some(("vibrance", tl!("Vibrance").to_string(), adjust_editors::vibrance_dialog_rows as fn(&mut egui::Ui, &mut AdjustValue) -> bool)),
        _ => None,
    }
    .map(|(kind, title, rows)| SideForm { kind, title, rows, open: true, held: HeldAnswer::new(), comparing: false, canvas, setup: setup.clone() });
    let id = app.framework.dialogs.open(HostedAdjustDialog { inner: dialog, side, preview_key, alt_p_preview: kind == "levels" });
    app.adjust_open = Some(OpenAdjust {
        id,
        kind,
        command: command.to_owned(),
        mode: seeded.mode,
        target: seeded.target,
        smart_filter: smart,
        unresolved: seeded.unresolved,
        picker_base: None,
        picked: None,
        setup,
        recorded,
        remember_choices,
        normalized,
    });
    Ok(id)
}

/// Sync the swatches an open Gradient Map will use if Reset is pressed on this pass.
pub(super) fn feed_gradient_map_reset(app: &PhotocraftApp) {
    if let Some(open) = app.adjust_open.as_ref().filter(|open| open.kind == "gradientMap")
        && let Ok(mut setup) = open.setup.lock()
    {
        setup.swatches = gradient_map_swatches(&app.session.tools);
    }
}

/// Sync the document depth an open Levels dialog's Auto follows (#25741), before the host renders the dialog: a
/// conversion under the open dialog (the control channel, the CLI) changes the rule the next Auto uses, even when
/// that Auto comes in the pass right after the conversion.
pub(super) fn feed_levels_depth(app: &PhotocraftApp) {
    if let Some(open) = app.adjust_open.as_ref().filter(|open| open.kind == "levels")
        && let Some(depth) = app.session.active().map(|st| st.doc.depth)
        && let Ok(mut shared) = open.setup.lock()
        && shared.depth != depth
    {
        shared.depth = depth;
    }
}

/// Opens the dialog for `command` at the settings last confirmed in it (Photoshop's ⌥ plus the
/// adjustment's shortcut, ⌥⌘L / ⌥⌘M, #8900), or at the neutral ones when there are none or they
/// don't fit the current colour mode.
pub fn open_last(app: &mut PhotocraftApp, command: &str) -> Result<DialogId, String> {
    let params = dialog_start_params(app, command);
    let id = open_with_params_checked(app, command, &params).map_err(|reason| reason.unwrap_or_else(|| refusal(app, command)))?;
    let kind = command.strip_prefix(PREFIX).unwrap_or_default();
    let Some(open) = app.adjust_open.as_ref().filter(|open| open.id == id) else { return Ok(id) };
    if matches!(kind, "levels" | "curves") && open.unresolved {
        return Ok(id);
    }
    let mode = open.mode;
    let Some(mut last) = last_confirmed(app, kind) else { return Ok(id) };
    // Last-settings recall still uses the shared Color Balance checkbox rather than its older dialog value.
    if kind == "colorBalance"
        && let Some(object) = last.as_object_mut()
    {
        object.insert("preserveLuminosity".into(), params["preserveLuminosity"].clone());
    }
    // Recall settings in the current plane's space, independently of the target they came from.
    if matches!(kind, "levels" | "curves") && mode == ColorMode::Grayscale {
        last = photocraft_engine::adjust_params::gray_tone_params(&last);
    }
    let Ok(adjustment) = photocraft_engine::adjust_params::from_params(kind, &last, None, mode) else { return Ok(id) };
    if matches!(
        &adjustment,
        photocraft_doc::Adjustment::Levels { space, .. } | photocraft_doc::Adjustment::Curves { space, .. }
            if *space != photocraft_engine::adjust_params::default_space(mode)
    ) {
        return Ok(id);
    }
    let mut restored = photocraft_engine::adjust_params::to_dialog_params(&adjustment);
    // The target `open` captured, as `remember` reads it: a viewed layer mask wins over the
    // Channels panel's colour set, so its settings are restored as saved.
    let Some(base) = hosted(app, id).map(|dialog| dialog.value().cx.base.clone()) else { return Ok(id) };
    let captured_set = combined_lab_target(&base);
    if mode == ColorMode::Lab && matches!(kind, "levels" | "curves") && captured_set {
        // The parser validates all records, but ordinary Lab serialization aliases the master
        // to Lightness. A partial set keeps the separately saved combined record.
        let neutral = photocraft_engine::adjust_params::default_for(kind, ColorMode::Grayscale)
            .ok()
            .map(|a| photocraft_engine::adjust_params::to_params(&a))
            .unwrap_or(Value::Null);
        let flagged = last.get("__combinedLab").and_then(Value::as_bool) == Some(true);
        let combined = if flagged { &last } else { &neutral };
        // The editor reads the combined record only when flagged, as the colour-set seed flags it.
        restored["__combinedLab"] = json!(flagged);
        for key in ["points", "inBlack", "inWhite", "gamma", "outBlack", "outWhite"] {
            if let Some(value) = combined.get(key) {
                restored[key] = value.clone();
            }
        }
    }
    if let Value::Object(object) = &mut restored {
        object.extend(addressing(&base));
    }
    seed_params(app, id, &restored);
    Ok(id)
}

/// `params` of the adjustment `command` with the keys the dialog would otherwise fill in wrongly:
/// a recorded Photo Filter that names only its `filter` gets that preset's `color`, not the
/// dialog's neutral one. Every recorded value is kept as it was (a round trip through the engine
/// would rewrite them: float colours as hex, a pencil curve smoothed again). `None` when nothing
/// needs adding, or for params the engine rejects.
pub(crate) fn complete_params(app: &PhotocraftApp, command: &str, params: &Value) -> Option<Value> {
    let kind = command.strip_prefix(PREFIX).filter(|k| *k == "photoFilter")?;
    // A `null` colour reads as none, as the engine reads it.
    let recorded = params.as_object().filter(|p| p.contains_key("filter") && p.get("color").is_none_or(Value::is_null))?;
    let adjustment = photocraft_engine::adjust_params::from_params(kind, params, None, app.session.active().map_or(ColorMode::Rgb, |s| s.doc.mode)).ok()?;
    let color = photocraft_engine::adjust_params::to_params(&adjustment).get("color").cloned()?;
    let mut done = recorded.clone();
    done.insert("color".into(), color);
    Some(Value::Object(done))
}

/// Whether the dialog's captured target is a set of several Lab components, whose Levels and
/// Curves settings are kept as a separate combined record.
fn combined_lab_target(params: &Value) -> bool {
    photocraft_engine::color_channels::explicit(params, 3).ok().flatten().is_some_and(|c| c.len() > 1)
}

/// Remember an adjustment dialog's settings after a successful OK, for [`open_last`]: the engine parameters without
/// the addressing keys, in the saved tier. Editing a smart filter's settings is not a use of the dialog's own.
fn remember(app: &PhotocraftApp, ctx: &egui::Context, open: &OpenAdjust, cx: &ValueCx, params: &Value) {
    if open.smart_filter.is_some() {
        return;
    }
    let mut settings = params.clone();
    if let Some(object) = settings.as_object_mut() {
        for key in ["target", "layer", "document"] {
            object.remove(key);
        }
    }
    if app.session.active().is_some_and(|st| st.doc.mode == ColorMode::Lab)
        && combined_lab_target(&cx.base)
        && matches!(open.kind.as_str(), "levels" | "curves")
    {
        settings["__combinedLab"] = json!(true);
    }
    set_saved_value(ctx, &last_key(&open.kind), Some(settings));
}

/// Validate tone edits before the Smart Filter renderer uses them for preview or commit: the parameters the edit
/// sends, or the engine's refusal of them. `edited` is the dialog's [`edited`](FrameworkDialog::edited).
pub(crate) fn smart_filter_params(app: &PhotocraftApp, open: &OpenAdjust, value: &DialogValue, edited: bool) -> Result<Value, String> {
    let params = value.params(edited);
    if matches!(open.kind.as_str(), "levels" | "curves") {
        photocraft_engine::adjust_params::from_params(&open.kind, &params, None, curve_mode(app, &open.kind, &open.target))
            .map_err(|error| error.to_string())?;
    }
    Ok(params)
}

/// The editor's asks since the last pass, answered in order. Auto reads the layer (or the smart filter's input) the
/// dialog edits and writes the weights into the value; a colour well opens the Color Picker as the dialog's child; the
/// colour it answers with goes into the value.
fn answer_asks(app: &mut PhotocraftApp, id: DialogId) {
    let Some(asks) = app.framework.dialogs.get_mut_by_id::<HostedAdjustDialog>(id).map(|dialog| dialog.take_asks()) else { return };
    for ask in asks {
        match ask {
            AdjustAsk::Auto => {
                let Some(open) = app.adjust_open.as_ref().filter(|open| open.id == id) else { continue };
                // A Smart Filter's Auto reads what that filter edits, not the filtered result.
                let (layer, filter) = (open.target.layer, open.smart_filter.as_ref().and_then(|(index, _)| u64::try_from(*index).ok()));
                match adjust_editors::black_white_auto(app, layer, filter) {
                    Ok(Value::Object(weights)) => {
                        let mut params = open_params(app).unwrap_or(Value::Null);
                        if let Some(object) = params.as_object_mut() {
                            object.extend(weights);
                        }
                        apply_params(app, id, &params);
                    }
                    Ok(_) => {}
                    Err(error) => app.ui.status = error,
                }
            }
            AdjustAsk::ImportGradients => crate::preset_files_ui::import_gradients_dialog(app),
            AdjustAsk::CurvesPreset(row) => {
                let r = curves_preset_ask(app, id, row);
                preset_report(app, r);
            }
            AdjustAsk::HueSaturationPreset(row) => {
                let r = hue_saturation_preset_ask(app, id, row);
                preset_report(app, r);
            }
            AdjustAsk::PickColor(request) => {
                crate::color_picker_ui::open_for_request(app, id, request);
            }
            // The dialog shows no White balance button.
            AdjustAsk::WhiteBalance(_) => {}
            AdjustAsk::AutoRan => clear_auto_error(app),
            AdjustAsk::AutoOptions => {
                // The request can come in the pass right after a conversion, before the dialog followed it: the
                // options dialog keeps what it opens with.
                follow_target(app, id);
                feed_levels_depth(app);
                if let Some(setup) = levels_setup(app, id) {
                    super::auto_color_options::open(app, id, &setup);
                }
            }
        }
    }
    if let Some(options) = super::auto_color_options::answer_for(app, id) {
        levels_auto_with(app, id, &options);
    }
    while let Some((key, color)) = crate::color_picker_ui::answer_for(app, id) {
        if let Some(dialog) = app.framework.dialogs.get_mut_by_id::<HostedAdjustDialog>(id) {
            adjust_editors::answer_color(&mut dialog.value_mut().value, &key, color);
        }
    }
}

/// What the open Levels dialog `id` shows: its channels and their histograms.
fn levels_setup(app: &PhotocraftApp, id: DialogId) -> Option<EditorSetup> {
    let open = app.adjust_open.as_ref().filter(|open| open.id == id && open.kind == "levels")?;
    open.setup.lock().ok().map(|setup| setup.clone())
}

/// Auto Color Correction Options' OK over the Levels dialog `id` (#25743): Auto runs again with `options` over the
/// histograms the dialog shows and its rows go into the dialog's value, as the Auto button's do. An algorithm that
/// cannot run for this target is reported and leaves the value as it is. The target is the document as it is now: after
/// a conversion to another colour mode under the dialog, the histograms counted before it are not used, and a target
/// that is gone is reported like an algorithm that cannot run.
fn levels_auto_with(app: &mut PhotocraftApp, id: DialogId, options: &super::auto_color_options::AutoOptions) {
    // The answer can come in the pass right after a conversion, before the dialog followed it, or with no pass in
    // between (two control requests in a row): the depth the algorithms are judged by is read now.
    follow_target(app, id);
    feed_levels_depth(app);
    let Some(setup) = levels_setup(app, id) else { return };
    // A target that does not resolve now (a Smart Filter's document left the front, automation addressed a layer that
    // is not there) has no histograms: the ones the dialog kept were counted on another target.
    let gone = app.adjust_open.as_ref().is_none_or(|open| target_context(app, open.smart_filter.as_ref(), &open.recorded).is_err());
    let Some(dialog) = app.framework.dialogs.get_mut_by_id::<HostedAdjustDialog>(id) else { return };
    let AdjustValue::Levels { levels } = &dialog.value().value else { return };
    let found = if gone || setup.stale { Err(target_unavailable()) } else { super::auto_color_options::levels_auto(&setup, options, levels) };
    match found {
        Ok(levels) => {
            dialog.value_mut().value = AdjustValue::Levels { levels };
            clear_auto_error(app);
        }
        Err(error) => {
            app.ui.status = error;
            app.ui.status_error = true;
        }
    }
}

/// The error of an Auto whose target is gone, in the words the dialog shows in place of its rows.
fn target_unavailable() -> String {
    tl!("The adjustment target is missing or unavailable.").to_string()
}

/// An Auto that ran (the Auto button's, or one with options) answers an earlier one that could not: its error leaves
/// the status bar. Any other message stays.
fn clear_auto_error(app: &mut PhotocraftApp) {
    if app.ui.status_error && (super::auto_color_options::is_refusal(&app.ui.status) || app.ui.status == target_unavailable()) {
        app.ui.status.clear();
        app.ui.status_error = false;
    }
}

/// The Curves gear menu's three rows (#14379), answered through the engine's preset commands so the
/// CLI, the control channel and MCP run the same three things: Save Preset… writes the dialog's
/// curves to a file the user names, Load Preset… reads a `.pcrv` file and writes its curves into
/// the dialog, and Delete Current Preset drops the current preset from the session's user list —
/// the file on disk is the user's and stays.
fn curves_preset_ask(app: &mut PhotocraftApp, id: DialogId, row: PresetAsk) -> Result<Value, String> {
    match row {
        PresetAsk::Save => save_curve_preset(app, id),
        PresetAsk::Load => load_curve_preset(app, id),
        PresetAsk::Delete => {
            let r = app.run("curves.presets.delete", json!({}));
            follow_preset_list(app, id);
            r
        }
    }
}

/// The open dialog's values without its addressing keys: what a preset file holds.
fn preset_values(app: &PhotocraftApp) -> Option<Value> {
    let mut params = open_params(app)?;
    if let Some(object) = params.as_object_mut() {
        for key in ["target", "layer", "document"] {
            object.remove(key);
        }
    }
    Some(params)
}

/// Save Preset…: ask where to write, get the preset's bytes from `curves.presets.save` without
/// recording anything (`record: false`), lay them at the chosen path through the app's writer, and
/// only then let the command add the preset to the user's list — the order the Layer Style contour
/// library uses, so a file the user cannot write leaves no preset behind.
fn save_curve_preset(app: &mut PhotocraftApp, id: DialogId) -> Result<Value, String> {
    let curves = preset_values(app).ok_or("the Curves dialog closed")?;
    app.pick_save("Curves.pcrv", move |app, path| {
        let name = std::path::Path::new(&path).file_stem().map(|s| s.to_string_lossy().trim().to_string()).filter(|s| !s.is_empty());
        let mut asked = json!({ "curves": curves, "record": false });
        if let Some(name) = &name {
            asked["name"] = json!(name);
        }
        let preview = app.run("curves.presets.save", asked)?;
        let bytes = preview["data"].as_str().and_then(photocraft_engine::paint::tile::b64_decode).ok_or("the preset command returned no bytes")?;
        let write = app.services.write.as_mut().ok_or("no writer configured")?;
        if let Err(e) = write(&path, &bytes) {
            follow_preset_list(app, id);
            return Err(e);
        }
        let mut params = json!({ "curves": curves });
        if let Some(name) = preview["name"].as_str() {
            params["name"] = json!(name);
        }
        let saved = app.run("curves.presets.save", params)?;
        follow_preset_list(app, id);
        app.ui.status_error = false;
        let template = "Saved curve preset {name} to {file}";
        app.ui.status =
            crate::i18n::fmt(tl!(template), &[("name", saved["name"].as_str().unwrap_or_default()), ("file", &crate::file_open::display_name(&path))]);
        Ok(json!({ "path": path, "name": saved["name"] }))
    })
}

/// What the open dialog edits of a curve, as `curves.presets.load` spells it: the colour mode, and
/// when the Channels panel has aimed the dialog at part of the image, the curves its channel list
/// shows - the selected components, and their combined entry where the panel lists one (aimed at a
/// single component it lists that component alone, so that dialog holds no composite curve of its
/// own). A gray document, or a mask or saved channel holding its own gray levels, edits its tone in
/// the composite curve alone - the editor draws no channel curves for it - and is named `gray`. The
/// preset's curves are checked against this, so a preset the dialog would quietly lose on the way to
/// OK is refused instead.
fn dialog_target(app: &PhotocraftApp, id: DialogId) -> Option<(&'static str, Option<Vec<&'static str>>, bool)> {
    let open = app.adjust_open.iter().find(|open| open.id == id)?;
    if gray_context(app, "curves", &open.target) {
        return Some(("gray", None, false));
    }
    let tone = photocraft_engine::adjust_params::default_space(open.mode);
    let space = match tone {
        photocraft_doc::adjust::ToneSpace::Rgb => "rgb",
        photocraft_doc::adjust::ToneSpace::Cmyk => "cmyk",
        photocraft_doc::adjust::ToneSpace::Lab => "lab",
    };
    let Some(isolated) = open.target.channel.as_ref() else {
        return Some((space, None, false));
    };
    if let Some(colors) = isolated.components {
        // A colour set: the panel lists the set's combined entry, which edits the composite curve,
        // and each selected component. The components it left out have no place in this dialog.
        let keys: Vec<&'static str> = colors.indices().filter_map(|at| photocraft_engine::adjust_params::channel_keys(tone).get(at).copied()).collect();
        if keys.is_empty() {
            return Some((space, None, false));
        }
        return Some((space, Some(keys), true));
    }
    if isolated.key.is_empty() {
        return Some((space, None, false));
    }
    Some((space, Some(vec![isolated.key]), false))
}

/// The open dialog's parameters, only when `id` is still the Curves dialog that is open: the file
/// picker can answer after that dialog closed or another adjustment took its place.
fn open_curve_params(app: &PhotocraftApp, id: DialogId) -> Option<Value> {
    app.adjust_open.iter().any(|open| open.id == id && open.kind == "curves").then(|| open_params(app)).flatten()
}

/// Load Preset…: ask for a curve preset file, run `curves.presets.load` for it, and write its
/// curves over the dialog's parameters, which is how a preset becomes the curve on screen.
fn load_curve_preset(app: &mut PhotocraftApp, id: DialogId) -> Result<Value, String> {
    app.pick_file_bytes_filtered(&[photocraft_engine::presets::curves::EXT], move |app, name, bytes| {
        // The dialog is checked and its parameters read before the command runs: a picker answered
        // after the dialog closed leaves no preset in the user's list.
        let held = open_curve_params(app, id).ok_or("the Curves dialog closed")?;
        let mut asked = crate::swatches_ui::source(&name, &bytes);
        if let Some((space, channels, combined)) = dialog_target(app, id) {
            asked["space"] = json!(space);
            if let Some(channels) = channels {
                asked["channel"] = json!(channels);
                asked["combined"] = json!(combined);
            }
        }
        let loaded = app.run("curves.presets.load", asked)?;
        let given = loaded.get("curves").cloned().ok_or("the preset command returned no curves")?;
        // The preset owns the curves and the mode they are drawn in: its points, channels and
        // `pencil` replace what the dialog held, so a preset of control points loaded into a
        // Pencil-mode dialog leaves the points editable instead of turning them into a sampled map.
        let params = photocraft_engine::presets::curves::over(&held, &given).ok_or("the preset's curves are not the Curves command's parameters")?;
        if !apply_params(app, id, &params) {
            return Err("the preset's curves do not fit the open dialog".into());
        }
        follow_preset_list(app, id);
        app.ui.status_error = false;
        let template = "Loaded curve preset {name} from {file}";
        app.ui.status =
            crate::i18n::fmt(tl!(template), &[("name", loaded["name"].as_str().unwrap_or_default()), ("file", &crate::file_open::display_name(&name))]);
        Ok(loaded)
    })
}

/// The Hue/Saturation gear menu's rows (#14756), answered through the engine's
/// `hueSaturation.presets.*` commands so the CLI, the control channel and MCP run the same two
/// things: Save Preset… writes the dialog's values to a `.ahu` file the user names, and Load
/// Preset… reads one and writes its values into the dialog. A saved preset joins no list (the
/// dialog has no Preset dropdown), so Delete Current Preset is greyed and runs nothing.
fn hue_saturation_preset_ask(app: &mut PhotocraftApp, id: DialogId, row: PresetAsk) -> Result<Value, String> {
    match row {
        PresetAsk::Save => save_hue_saturation_preset(app),
        PresetAsk::Load => load_hue_saturation_preset(app, id),
        PresetAsk::Delete => Ok(Value::Null),
    }
}

/// Save Preset…: ask where to write, get the file's bytes from `hueSaturation.presets.save` and
/// lay them at the chosen path through the app's writer.
fn save_hue_saturation_preset(app: &mut PhotocraftApp) -> Result<Value, String> {
    let values = preset_values(app).ok_or("the Hue/Saturation dialog closed")?;
    app.pick_save(&format!("Untitled.{}", photocraft_engine::presets::hue_saturation::EXT), move |app, path| {
        let saved = app.run("hueSaturation.presets.save", json!({ "hueSaturation": values }))?;
        let bytes = saved["data"].as_str().and_then(photocraft_engine::paint::tile::b64_decode).ok_or("the preset command returned no bytes")?;
        let write = app.services.write.as_mut().ok_or("no writer configured")?;
        write(&path, &bytes)?;
        app.ui.status_error = false;
        app.ui.status = crate::i18n::fmt(tl!("Saved Hue/Saturation preset to {file}"), &[("file", &crate::file_open::display_name(&path))]);
        Ok(json!({ "path": path }))
    })
}

/// Load Preset…: ask for a `.ahu` file, run `hueSaturation.presets.load` for it, and apply its
/// values to the dialog. A file the command refuses leaves the dialog as it was.
fn load_hue_saturation_preset(app: &mut PhotocraftApp, id: DialogId) -> Result<Value, String> {
    // A preset is never larger than its fixed size, so a larger file is refused before it is read in full.
    let max = photocraft_io::ahu_preset::LEN as u64;
    app.pick_file_bytes_limited(&[photocraft_engine::presets::hue_saturation::EXT], max, move |app, file| {
        // A file it couldn't read is reported as a refused one is, by its name.
        let (name, bytes) = file?;
        if !app.adjust_open.iter().any(|open| open.id == id && open.kind == "hueSaturation") {
            return Err("the Hue/Saturation dialog closed".into());
        }
        // The command gets the bytes the picker read, not the file's path, so the values applied
        // are the chosen file's even if it changes on disk meanwhile. A refusal means those bytes
        // are not a preset; the command's English reason stays with automation.
        let data = json!({ "data": photocraft_engine::paint::tile::b64_encode(&bytes) });
        let loaded = app
            .run("hueSaturation.presets.load", data)
            .map_err(|_| crate::i18n::fmt(tl!("{file} is not a Hue/Saturation preset file."), &[("file", &crate::file_open::display_name(&name))]))?;
        let values = loaded.get("hueSaturation").ok_or("the preset command returned no values")?;
        if !replace_params(app, id, values) {
            return Err("the preset's values do not fit the open dialog".into());
        }
        app.ui.status_error = false;
        app.ui.status = crate::i18n::fmt(tl!("Loaded Hue/Saturation preset from {file}"), &[("file", &crate::file_open::display_name(&name))]);
        Ok(loaded)
    })
}

/// Puts the session's current curve preset into what the Curves editor reads, so the gear's Delete
/// row greys or lights up right after a save, a load or a delete.
fn follow_preset_list(app: &mut PhotocraftApp, id: DialogId) {
    let current = app.session.presets().curves_preset.clone();
    if let Some(open) = app.adjust_open.as_ref().filter(|open| open.id == id)
        && let Ok(mut shared) = open.setup.lock()
    {
        shared.curves_current = current;
    }
}

/// A gear row that failed goes to the status bar; a file dialog the user cancelled is not a failure.
fn preset_report(app: &mut PhotocraftApp, r: Result<Value, String>) {
    if let Err(e) = r
        && e != crate::file_dialog::CANCELLED
    {
        app.ui.status_error = true;
        app.ui.status = e;
    }
}

/// Follows the target while the dialog is open: seeds the value again once an unresolved target resolves, and rebuilds
/// what the editor reads (histograms, channels) when the layer or isolated plane changed (automation retargets it).
fn follow_target(app: &mut PhotocraftApp, id: DialogId) {
    let Some(open) = app.adjust_open.as_ref().filter(|open| open.id == id) else { return };
    let resolved = target_context(app, open.smart_filter.as_ref(), &open.recorded);
    // A Smart Filter dialog whose target another document took the front from, or an Action's dialog whose recorded
    // target does not resolve, shows no controls until the target returns.
    let stale = (open.smart_filter.is_some() || open.unresolved) && resolved.is_err();
    if let Ok(mut shared) = open.setup.lock()
        && shared.stale != stale
    {
        shared.stale = stale;
    }
    // The preset the gear's Delete row acts on, and the document's depth the Input and Output fields count in, can
    // change while the dialog is open — another dialog's gear, the control channel, the CLI: what the editor reads
    // follows the session.
    if open.kind == "curves"
        && let Ok(mut shared) = open.setup.lock()
    {
        shared.curves_current.clone_from(&app.session.presets().curves_preset);
        shared.curve_field_levels = app.session.active().and_then(|st| adjust_editors::curve_field_levels(st.doc.depth));
    }
    if open.unresolved {
        if resolved.is_err() {
            return;
        }
        let Ok(seeded) = seed(app, &open.kind, &open.recorded, open.smart_filter.as_ref(), open.normalized.as_ref()) else { return };
        seed_again(app, id, seeded);
        return;
    }
    let Ok(target) = resolved else { return };
    // A conversion under the open Levels dialog (the control channel, the CLI) keeps the layer and changes the
    // channels and histograms Auto and its options read (#25743): a changed mode is a changed target. The rows and
    // parameters of the mode before do not describe the converted document either (CMYK rows would be written under
    // the ink keys of an RGB document): the dialog seeds again in the new mode, for the target it was opened on.
    if open.kind == "levels" && curve_mode(app, &open.kind, &target) != open.mode {
        let recorded = Value::Object(addressing(&open.recorded));
        let Ok(seeded) = seed(app, &open.kind, &recorded, open.smart_filter.as_ref(), None) else { return };
        seed_again(app, id, seeded);
        return;
    }
    if target.layer == open.target.layer && target.channel == open.target.channel {
        return;
    }
    let (kind, smart_mode) = (open.kind.clone(), curve_mode(app, &open.kind, &target));
    let setup = build_setup(app, &kind, &target, smart_mode, false);
    let Some(open) = app.adjust_open.as_mut() else { return };
    if let Ok(mut shared) = open.setup.lock() {
        *shared = setup;
    }
    if let Some(dialog) = app.framework.dialogs.get_mut_by_id::<HostedAdjustDialog>(id) {
        let mut shown = dialog.value().clone();
        shown.cx = value_cx(smart_mode, target.channel.clone(), shown.cx.base.clone());
        dialog.seed(shown);
    }
    (open.mode, open.target, open.picker_base, open.picked) = (smart_mode, target, None, None);
}

/// Replaces what the open dialog `id` shows and edits by `seeded`: its value, its target and what the editor reads.
fn seed_again(app: &mut PhotocraftApp, id: DialogId, seeded: Seeded) {
    let Some(kind) = app.adjust_open.as_ref().map(|open| open.kind.clone()) else { return };
    let setup = build_setup(app, &kind, &seeded.target, seeded.mode, false);
    let Some(open) = app.adjust_open.as_mut() else { return };
    if let Ok(mut shared) = open.setup.lock() {
        *shared = setup;
    }
    (open.mode, open.target, open.unresolved, open.picker_base, open.picked) = (seeded.mode, seeded.target, false, None, None);
    if let Some(dialog) = app.framework.dialogs.get_mut_by_id::<HostedAdjustDialog>(id) {
        dialog.seed(DialogValue { value: seeded.value, cx: seeded.cx });
    }
}

/// What OK on the open dialog runs, `(command, its params, the dialog's params)`: the adjustment command on the dialog's
/// value, or for a Smart Filter edit the command that replaces the captured filter. OK and the CPU proxy preview
/// (`canvas::ensure_filter_preview`) both take it from here, so the preview is what OK commits.
pub(crate) fn confirmed_command(app: &PhotocraftApp, open: &OpenAdjust, value: &DialogValue, edited: bool) -> Result<(String, Value, Value), String> {
    let params = match open.smart_filter {
        Some(_) => smart_filter_params(app, open, value, edited)?,
        None => value.params(edited),
    };
    let captured = open.smart_filter.as_ref().map_or(Value::Null, |(_, target)| target.clone());
    let (command, mut run_params) = crate::smart_ui::confirm_command(app, &captured, open.command.clone(), params.clone())?;
    mark_serialized_curves(open, &mut run_params);
    Ok((command, run_params, params))
}

/// Authorizes and runs the confirmed command (one history step), then remembers the settings.
fn run_confirmed(app: &mut PhotocraftApp, ctx: &egui::Context, open: &OpenAdjust, value: &DialogValue, edited: bool) -> Result<(), String> {
    let (command, run_params, params) = confirmed_command(app, open, value, edited)?;
    crate::actions::authorize_panel_preview(app, open.id, &open.command, &params)?;
    // The editor Record Again opened answers the step it was opened for, not a new run of the command.
    if crate::actions::record_again::owns_dialog(app, open.id) {
        crate::actions::record_again::confirm(app, open.id, &command, run_params)?;
    } else {
        let reply = crate::actions::run_step_dialog(app, open.id, &command, run_params)?;
        crate::adjust_preview::hold_for_job(app, open.id, &reply);
    }
    remember(app, ctx, open, &value.cx, &params);
    if open.remember_choices
        && let AdjustValue::SelectiveColor { value } = &value.value
    {
        ctx.data_mut(|data| data.insert_temp(selective_method(), value.method));
    }
    Ok(())
}

/// The hooks of a playing Action around a confirmed step dialog: the action continues after the command. A refused
/// command keeps the dialog open and the step paused: the user can change the values and press OK again, or cancel.
fn confirm(app: &mut PhotocraftApp, ctx: &egui::Context, open: &OpenAdjust, value: &DialogValue, edited: bool) -> Result<(), String> {
    // Taken before the command runs: the step dialog's playback is looked up by the dialog's id.
    let token = crate::actions::token_of(app, open.id);
    run_confirmed(app, ctx, open, value, edited)?;
    match token {
        Some(token) => crate::actions::resume(app, token),
        None => Ok(()),
    }
}

/// The held OK of the dialog `id`: runs its command and answers the dialog. A refusal keeps the dialog open, showing
/// why, with the adjustment still open; an accepted OK ends it, and the dialog closes at its next pass.
fn answer_held(app: &mut PhotocraftApp, ctx: &egui::Context, id: DialogId) {
    let Some(dialog) = app.framework.dialogs.get_mut_by_id::<HostedAdjustDialog>(id) else { return };
    let edited = dialog.edited();
    let Some(value) = dialog.take_ok() else { return };
    // While the dialog is still the open one: its preview stands in for a background job's result.
    crate::adjust_preview::refresh(app);
    let Some(open) = app.adjust_open.take() else { return };
    let answer = confirm(app, ctx, &open, &value, edited);
    if answer.is_err() {
        app.adjust_open = Some(open);
    }
    if let Some(dialog) = app.framework.dialogs.get_mut_by_id::<HostedAdjustDialog>(id) {
        dialog.answer_ok(answer.map_err(Label::from));
    }
}

/// The result pump's entry for the adjustment dialog (`dialogs::run`, once per pass): answers the editor's asks,
/// follows the target, runs the command of a held OK (one history step) and answers the dialog with it, and turns the
/// host's Cancel into the Actions step abandoned. A Cancel that arrives while the dialog is still open is the one an
/// opening of the same kind replaced: that step ended when the new dialog opened.
pub(crate) fn take(app: &mut PhotocraftApp, ctx: &egui::Context) {
    if let Some(id) = app.adjust_open.as_ref().map(|open| open.id)
        && hosted(app, id).is_some()
    {
        if app.adjust_open.as_ref().is_some_and(|open| open.remember_choices && open.kind == "colorBalance")
            && let Some(preview) = hosted(app, id).map(|dialog| dialog.is_previewing())
            && preview != app.session.prefs().dialogs.get(COLOR_BALANCE_PREVIEW).and_then(Value::as_bool).unwrap_or(true)
        {
            app.session.prefs.edit(|prefs| {
                prefs.dialogs.insert(COLOR_BALANCE_PREVIEW.into(), json!(preview));
            });
        }
        answer_asks(app, id);
        follow_target(app, id);
        answer_held(app, ctx, id);
    }
    let Some((result, _)) = app.framework.dialogs.take_keyed::<HostedAdjustDialog>() else { return };
    // The accepted OK's command ran when it was held (`answer_held`), which ended the open adjustment.
    let Some(id) = app.adjust_open.as_ref().map(|open| open.id) else { return };
    let still_open = hosted(app, id).is_some();
    match result {
        DialogResult::Ok(_) => {}
        _ if still_open => {}
        _ => {
            if let Some(token) = crate::actions::token_of(app, id) {
                crate::actions::stopped(app, token);
            }
            app.adjust_open = None;
        }
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
#[path = "photo_filter_reset_tests.rs"]
mod photo_filter_reset_tests;

#[cfg(test)]
#[path = "selective_color_remembered_tests.rs"]
mod selective_color_remembered_tests;

#[cfg(test)]
#[path = "adjust_editors/threshold_histogram_selection_tests.rs"]
mod threshold_histogram_selection_tests;

#[cfg(test)]
#[path = "adjust_editors/levels_auto_options_tests.rs"]
mod levels_auto_options_tests;
