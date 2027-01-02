//! The Brush Settings panel's section bodies (Photoshop's right-hand side): Brush Tip Shape with
//! its tip grid and angle/roundness widget, Shape Dynamics, Scattering, Texture, Dual Brush, Color
//! Dynamics, Transfer and Brush Pose, all on the framework's rows. Each edits a working copy of the
//! brush; the panel turns the difference into one `tools.setBrush` call.

use std::collections::HashMap;
use std::ops::RangeInclusive;
use std::sync::Arc;

use craft::behavior::{EditEvents, IconId, Selection};
use craft::draw::ui::brush_presets::{BrushCardPart, BrushCardParts, BrushRowPaint, brush_row};
use craft::draw::ui::brush_settings::{BrushSettingsWords, BrushSizeField, DynamicControl, DynamicControlRow, TipAngle, TipEllipse};
use craft::theme::variant::Tone;
use craft::ui::buttons::{Button, ToggleButton};
use craft::ui::choice::Checkbox;
use craft::ui::contract::{Bind, EditResponse, Entry, MemoProps, PlainData, Props as _, Revision, Show as _, ShowContainer as _, Tracked};
use craft::ui::display::{Divider, Icon, Shade, Text};
use craft::ui::form::{Field, SliderField, SliderFieldLayout};
use craft::ui::layout_components::{Row, Stack};
use craft::ui::patterns::presets::{PresetBrowser, PresetEvent, PresetFns, PresetRow, PresetRowMenu, PresetSource, PresetState, PresetView};
use craft::ui::pickers::Select;
use craft::ui::primitives::{FacePaint, IconSpec};
use craft::ui::runtime::derived::derived;
use craft::ui::runtime::env::{Env, UnitKind};
use craft::ui::style::{StyleCx, TypeRole};
use craft::ui::text::{NumberField, RangeAlert};
use craft::ui::tile_grid::CaptionPlace;
use egui::Ui;
use photocraft_engine::BrushSettings;
use photocraft_engine::brush_defs::MIN_BRUSH_SIZE;
use photocraft_engine::brush_key_cmds::panel_layout;
use photocraft_engine::paint::{self, BrushPreset, Control, Dynamic, ErodibleShape, ErodibleTip, MAX_BRUSH_SIZE, MaskMode, Pattern, PatternStyle, TipShape};

use super::brush_panel::SECTIONS;
use super::brush_panel::brushes::{BrushKey, current_key, pencil_tip_paint, preset_label, tip_paint};
use super::preset_browser::pattern_picker;
use crate::PhotocraftApp;
use crate::dialogs::brush_preset_dialog::same_tip;
use crate::eraser_ui;
use crate::history_keys;
use crate::pressure_curve_ui;
use crate::state::Tool;

pub const CONTROLS: [(Control, &str); 8] = [
    (Control::Off, "Off"),
    (Control::Fade, "Fade"),
    (Control::PenPressure, "Pen Pressure"),
    (Control::PenTilt, "Pen Tilt"),
    (Control::StylusWheel, "Stylus Wheel"),
    (Control::Rotation, "Rotation"),
    (Control::InitialDirection, "Initial Direction"),
    (Control::Direction, "Direction"),
];

pub const MASK_MODES: [(MaskMode, &str); 10] = [
    (MaskMode::Multiply, "Multiply"),
    (MaskMode::Subtract, "Subtract"),
    (MaskMode::Darken, "Darken"),
    (MaskMode::Overlay, "Overlay"),
    (MaskMode::ColorDodge, "Color Dodge"),
    (MaskMode::ColorBurn, "Color Burn"),
    (MaskMode::LinearBurn, "Linear Burn"),
    (MaskMode::HardMix, "Hard Mix"),
    (MaskMode::LinearHeight, "Linear Height"),
    (MaskMode::Height, "Height"),
];

const PATTERNS: [(PatternStyle, &str); 5] = [
    (PatternStyle::Paper, "Paper"),
    (PatternStyle::Canvas, "Canvas"),
    (PatternStyle::Noise, "Noise"),
    (PatternStyle::Dots, "Dots"),
    (PatternStyle::Wash, "Wash"),
];

/// The shapes of an erodible tip; `None` is the entry that changes nothing.
const ERODIBLE_SHAPES: [(Option<ErodibleShape>, &str); 6] = [
    (Some(ErodibleShape::Point), "Point"),
    (Some(ErodibleShape::Flat), "Flat"),
    (Some(ErodibleShape::Round), "Round"),
    (Some(ErodibleShape::Square), "Square"),
    (Some(ErodibleShape::Triangle), "Triangle"),
    (None, "Custom"),
];

/// The tip grids' thumbnail size, as a factor of the grid's large thumbnail (48 pt): 32 pt.
const TIP_ZOOM: f64 = 2.0 / 3.0;
/// The rows of tips a grid keeps in a panel too short for its page, which then scrolls.
const LEAST_TIP_ROWS: u16 = 2;
/// The Control row of Roundness Jitter, whose Minimum row opens no range alert.
const ROUNDNESS_CONTROL: &str = "brush-round-ctl";

/// Accessible name for the warning icon, without adding hover text.
const PRESSURE_OVERRIDE_LABEL: &str = "Controlled by the options bar pressure toggle";
/// Accessible name of the same icon while the control waits for a pen that is not there.
const NO_PEN_LABEL: &str = "Pen Pressure needs a pen; none has been used yet";

/// The warning icon left of a Control row, named `label`.
fn control_warning(ui: &mut Ui, label: &str) {
    Icon::new(IconSpec::svg(IconId::new("warning"))).tone(Tone::Warn).label(label.to_owned()).show(ui);
}

/// What a pane reports for its pass.
#[derive(Debug, Default)]
pub(crate) struct SectionOut {
    /// The preset whose tip was picked in a tip grid, for `brush.presets.setCurrent`.
    pub picked: Option<BrushKey>,
    /// The history key of the last edit of the pass (`history_keys::coalesce`), for `commit_keyed`.
    pub key: Option<String>,
    /// How many edit events the pass took in, whether or not they have a key (a one-step `Set` has none).
    #[cfg(test)]
    pub events: usize,
    /// A value typed outside its field's range and clamped, for the range alert.
    pub out_of_range: Option<RangeAlert>,
}

impl SectionOut {
    /// Adds the report of a later pass of the same frame: its own picks and edits replace this one's, and a pass
    /// with none (egui gives a frame's input events to its first pass only) leaves them.
    pub(crate) fn merge(&mut self, later: SectionOut) {
        self.picked = later.picked.or(self.picked.take());
        self.key = later.key.or(self.key.take());
        #[cfg(test)]
        {
            self.events += later.events;
        }
        self.held(later.out_of_range);
    }

    /// Takes a field's out-of-range report, when it has one: the last one of the frame stands.
    fn held(&mut self, alert: Option<RangeAlert>) {
        self.out_of_range = alert.or(self.out_of_range.take());
    }

    /// Takes the edit events of `edit` into the pass's key; whether it held any.
    fn note<T>(&mut self, edit: &EditResponse<T>) -> bool {
        self.note_events(&edit.events)
    }

    /// Takes `events` into the pass's key; whether it held any.
    fn note_events<T>(&mut self, events: &EditEvents<T>) -> bool {
        let mut any = false;
        for event in events.iter() {
            self.key = history_keys::coalesce("brush", event);
            #[cfg(test)]
            {
                self.events += 1;
            }
            any = true;
        }
        any
    }
}

/// One jitter row of a dynamics section: its control id, label, whether the Control row offers the direction
/// controls, and the Minimum row's label when the block has one.
struct DynamicRow<'a> {
    id: &'static str,
    label: &'a str,
    angle: bool,
    minimum: Option<&'a str>,
}

/// How a stored number shows: `shown = stored × factor`, rounded to whole units within `min..=max`.
#[derive(Clone, Copy)]
struct Shown {
    factor: f64,
    min: f64,
    max: f64,
    unit: Option<UnitKind>,
}

impl Shown {
    /// A fraction as whole percent.
    const fn percent(min: f64, max: f64) -> Self {
        Self { factor: 100.0, min, max, unit: Some(UnitKind::Percent) }
    }

    /// A number shown as stored.
    const fn whole(min: f64, max: f64, unit: Option<UnitKind>) -> Self {
        Self { factor: 1.0, min, max, unit }
    }

    /// The stored `v` as shown.
    fn show(self, v: f32) -> f64 {
        (f64::from(v) * self.factor).round().clamp(self.min, self.max)
    }

    /// The shown value `shown` as stored, within the stored range.
    fn store(self, shown: f64) -> f32 {
        ((shown / self.factor) as f32).clamp((self.min / self.factor) as f32, (self.max / self.factor) as f32)
    }
}

/// A 0 to 100 % amount.
const AMOUNT: Shown = Shown::percent(0.0, 100.0);
/// Tilt is stored in degrees (±90, W3C Pointer Events); Photoshop shows it as ±100 %.
const TILT: Shown = Shown { factor: 100.0 / 90.0, min: -100.0, max: 100.0, unit: Some(UnitKind::Percent) };

/// The captions of the pages' number rows, each on one line with its field.
pub(super) const ROW_CAPTIONS: [&str; 39] = [
    "Size",
    "Angle:",
    "Roundness:",
    "Hardness",
    "Size Jitter",
    "Minimum Diameter",
    "Tilt Scale",
    "Angle Jitter",
    "Roundness Jitter",
    "Minimum Roundness",
    "Scatter",
    "Count",
    "Count Jitter",
    "Pattern Size",
    "Scale",
    "Brightness",
    "Contrast",
    "Depth",
    "Minimum Depth",
    "Depth Jitter",
    "Spacing",
    "Foreground/Background Jitter",
    "Hue Jitter",
    "Saturation Jitter",
    "Brightness Jitter",
    "Purity",
    "Opacity Jitter",
    "Minimum",
    "Flow Jitter",
    "Wetness Jitter",
    "Mix Jitter",
    "Wet",
    "Load",
    "Mix",
    "Flow",
    "Tilt X",
    "Tilt Y",
    "Rotation",
    "Pressure",
];

/// The widths of the Brush Settings panel's body in the interface language, density and font size of `cx`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct PanelWidths {
    /// The least width: a number field and a short slider beside the section list, so the number rows and the Spacing
    /// field stay inside the panel (#27443). A Control row set to Fade needs more: its row does not wrap, so at this
    /// width its steps field and curve button can still leave the panel.
    pub least: f32,
    /// The width the panel opens with: the longest caption and its number field on one line beside the section list.
    pub opening: f32,
}

impl PanelWidths {
    /// The widths under `cx`.
    pub(super) fn of(cx: &StyleCx<'_>) -> Self {
        let (space, control) = (&cx.tokens.space, cx.control());
        let widest = |role: TypeRole, names: &mut dyn Iterator<Item = &'static str>| names.map(|name| cx.text_width(role, tl!(name))).fold(0.0_f32, f32::max);
        // A section row is its padded name between the columns of its enable box and its lock. The first row's name is
        // in the strong weight, the widest face the list draws.
        let names = widest(TypeRole::BodyStrong, &mut SECTIONS.iter().map(|(name, _)| *name));
        let list = names + control.pad_x + space.pad.regular + 2.0 * (control.height + control.gap);
        // The body's padding, and the line between the list and the page with a gap on each side.
        let around = 2.0 * space.pad.regular + 2.0 * space.gap.inline + cx.tokens.stroke.thin;
        // A page taller than the panel gives up its scroll bar's width.
        let beside = list + around + cx.scroll_bar().thickness + control.number;
        let caption = widest(TypeRole::Label, &mut ROW_CAPTIONS.iter().copied());
        Self { least: (beside + space.gap.inline + control.icon).ceil(), opening: (beside + space.gap.item + caption).ceil() }
    }
}

/// A tip of a tip grid: (shape, size, hardness, angle, roundness, spacing).
type Tip<'a> = (&'a TipShape, f32, f32, f32, f32, f32);

/// The brush's own tip.
fn main_tip(b: &BrushSettings) -> Tip<'_> {
    (&b.tip, b.size, b.hardness, b.angle, b.roundness, b.spacing)
}

/// The brush's Dual Brush tip, while that section is on.
fn dual_tip(b: &BrushSettings) -> Option<Tip<'_>> {
    let d = &b.dual_brush;
    d.enabled.then_some((&d.tip, d.size, d.hardness, d.angle, d.roundness, d.spacing))
}

/// `tip` as the brush's own tip can have it: a Dual Brush tip can be smaller than the least size the brush accepts.
fn as_primary_tip((shape, size, hardness, angle, roundness, spacing): Tip<'_>) -> Tip<'_> {
    (shape, size.max(MIN_BRUSH_SIZE), hardness, angle, roundness, spacing)
}

/// The numbers that tell two tips apart. Hardness applies to a computed round tip only, so sampled tips leave it out.
fn tip_numbers((shape, size, hardness, angle, roundness, spacing): Tip<'_>) -> [u32; 5] {
    let hardness = if matches!(shape, TipShape::Round) { hardness } else { 0.0 };
    // Adding 0 makes -0 and 0 one value.
    [size, hardness, angle, roundness, spacing].map(|v| (v + 0.0).to_bits())
}

/// Whether two tips are one entry of a tip grid: the same shape with the same numbers.
fn same_entry(a: Tip<'_>, b: Tip<'_>) -> bool {
    tip_numbers(a) == tip_numbers(b) && (matches!((a.0, b.0), (TipShape::Round, TipShape::Round)) || same_tip(a.0, b.0) || same_erodible(a.0, b.0))
}

/// Whether both are an erodible tip of one shape and softness: how far each has worn does not make another entry.
fn same_erodible(a: &TipShape, b: &TipShape) -> bool {
    matches!((a, b), (TipShape::Erodible(a), TipShape::Erodible(b)) if a.shape == b.shape && a.softness == b.softness)
}

/// An entry of a tip grid, by the first preset that uses its tip.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, MemoProps, PlainData)]
struct TipKey {
    /// Where that preset is in the library.
    preset: usize,
    /// It is the preset's Dual Brush tip, not its main tip.
    dual: bool,
}

impl TipKey {
    fn tip_in(self, presets: &[BrushPreset]) -> Option<Tip<'_>> {
        let b = &presets.get(self.preset)?.brush;
        if self.dual { dual_tip(b) } else { Some(main_tip(b)) }
    }
}

/// The Dual Brush entry last clicked on Brush Tip Shape. The brush got its tip at the least size, where entries that differ
/// only below that size are one brush, so the brush alone cannot tell which was clicked.
#[derive(Clone)]
struct PickedDual {
    key: TipKey,
    /// The library `key` points into.
    library: Revision,
    /// The current preset at the click.
    current: Option<BrushKey>,
}

/// Where [`PickedDual`] is kept: each tool has a brush of its own.
fn picked_dual_id(tool: Tool) -> egui::Id {
    egui::Id::unique(("brush-tip-grid-picked-dual", tool))
}

/// The entries of the tip grids (#28352): each distinct tip once, first the presets' main tips and then their Dual Brush
/// tips, both in the order the Brushes panel lists the presets.
fn tip_entries(presets: &[BrushPreset]) -> Vec<TipKey> {
    let order = panel_layout(presets);
    let mut entries: Vec<TipKey> = Vec::new();
    // The entries by their numbers, so bitmaps are compared only between tips alike in all else.
    let mut listed: HashMap<[u32; 5], Vec<Tip<'_>>> = HashMap::new();
    for dual in [false, true] {
        for &preset in &order {
            let key = TipKey { preset, dual };
            let Some(tip) = key.tip_in(presets) else { continue };
            let alike = listed.entry(tip_numbers(tip)).or_default();
            if !alike.iter().any(|&other| same_entry(other, tip)) {
                alike.push(tip);
                entries.push(key);
            }
        }
    }
    entries
}

/// The entry of `keys` that is the tip of `brush` now, whichever preset it was picked from (#28354); `None` when the
/// tip was changed into one no entry has. A resized bitmap tip without an entry of its own stays with the `current`
/// preset's.
fn brush_entry(keys: &[TipKey], presets: &[BrushPreset], brush: &BrushSettings, current: Option<&BrushPreset>) -> Option<TipKey> {
    let entry = |tip: Tip<'_>| keys.iter().copied().find(|key| key.tip_in(presets).is_some_and(|other| same_entry(other, tip)));
    let tip = main_tip(brush);
    entry(tip).or_else(|| {
        let picked = main_tip(&current?.brush);
        let resized = (picked.0, tip.1, picked.2, picked.3, picked.4, picked.5);
        (!matches!(tip.0, TipShape::Round) && same_entry(resized, tip)).then(|| entry(picked)).flatten()
    })
}

/// The name of a sampled Dual Brush tip. The settings keep none, so it goes by a preset's tip with the same bitmap.
fn sampled_name<'a>(presets: &'a [BrushPreset], shape: &TipShape) -> Option<&'a String> {
    // A preset can keep a sampled tip with a blank name; it names nothing, so a later preset's name is looked for.
    let named = |p: &&BrushPreset| p.brush.tip_name.as_deref().is_some_and(|name| !name.trim().is_empty());
    presets.iter().filter(named).find(|p| same_tip(&p.brush.tip, shape))?.brush.tip_name.as_ref()
}

/// A Dual Brush tip's name as the grid shows it.
fn dual_tip_name(presets: &[BrushPreset], (shape, _, hardness, _, roundness, _): Tip<'_>) -> String {
    if !matches!(shape, TipShape::Round) {
        return sampled_name(presets, shape).map_or(tl!("Sampled Brush"), String::as_str).to_owned();
    }
    match (hardness >= 0.5, roundness < 1.0) {
        (true, false) => tl!("Hard Round"),
        (true, true) => tl!("Hard Elliptical"),
        (false, false) => tl!("Soft Round"),
        (false, true) => tl!("Soft Elliptical"),
    }
    .to_owned()
}

/// What a tip grid picks a tip for.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Grid {
    /// The brush's own tip.
    Brush,
    /// The Pencil's tip, drawn as the Pencil stamps it (#28356).
    Pencil,
    /// The Dual Brush tip, which an erodible tip can't be.
    Dual,
}

/// The tip grids' rows: [`tip_entries`] without groups, each showing its tip over the size number alone. A tip's name is
/// the tooltip, and its accessible name says both. The first flag draws the tips as the Pencil stamps them (#28356), the second
/// greys the tips a Dual Brush can't have.
fn tip_rows(&(presets, pencil, dual): &(&Tracked<Arc<Vec<BrushPreset>>>, bool, bool), env: &Env) -> Vec<PresetRow<TipKey>> {
    // The grid shows no stroke.
    let parts = BrushCardParts::ALL.set(BrushCardPart::Stroke, false);
    let presets = presets.as_slice();
    let row = |key: TipKey| {
        let tip = key.tip_in(presets)?;
        let (shape, size, hardness, angle, roundness, _) = tip;
        let name = if key.dual { dual_tip_name(presets, tip) } else { preset_label(presets.get(key.preset)?).to_owned() };
        let face = if pencil { pencil_tip_paint(shape, (angle, roundness)) } else { tip_paint(shape, (hardness, angle, roundness)) };
        let paint = BrushRowPaint::new(face, FacePaint::new(0_u64, |_, _| {}));
        let mut row = brush_row(key, name, 0, f64::from(size), parts, env, &paint);
        let shown = env.format().integer(f64::from(size).round() as u64);
        row.tooltip = Some(std::mem::replace(&mut row.label, shown));
        row.caption = None;
        if dual && shape.erodible().is_some() {
            let why = format!("{}: {}", row.tooltip.take().unwrap_or_default(), tl!("not available as a dual brush tip"));
            return Some(row.dimmed(true).tooltip(why.clone()).accessible_name(why));
        }
        Some(row)
    };
    tip_entries(presets).into_iter().filter_map(row).collect()
}

/// A number row's slider field (caption, field, slider) over `shown`, stepping in whole units.
fn number_field<'a>(label: &str, shown: &'a mut f64, reset: f64, s: Shown, enabled: bool) -> SliderField<'a> {
    let field = SliderField::new(label.to_owned(), Bind::bound(shown).reset(reset), s.min..=s.max).step(1.0).enabled(enabled);
    match s.unit {
        Some(unit) => field.unit_kind(unit),
        None => field,
    }
}

/// One pane's drawing state: the app (tip grids, pattern library, open curves) and the pass's report.
struct Pane<'a> {
    app: &'a mut PhotocraftApp,
    out: SectionOut,
    pressure_size: bool,
    pressure_opacity: bool,
    /// Brush Pose gives a mouse stroke its pressure, so a Pen Pressure control works without a pen.
    pose_pressure: bool,
    /// The Eraser's Block mode erases a fixed square and a `blank` page's tool uses no settings: the tip's Size and
    /// Spacing do not apply and show no value.
    no_tip: bool,
    /// The page is greyed for a tool that uses none of them (the Move tool, Color Replacement, Spot Healing): its number
    /// fields show no value (#27445, #28358).
    blank: bool,
}

impl Pane<'_> {
    /// A number row (caption, field, slider) showing `shown`; whether it was edited. Typed and dragged values
    /// land on whole units.
    fn number(&mut self, ui: &mut Ui, label: &str, shown: &mut f64, reset: f64, s: Shown, enabled: bool) -> bool {
        let field = number_field(label, shown, reset, s, enabled);
        let row = if self.blank { field.blank_when_disabled() } else { field }.show(ui);
        self.out.held(row.out_of_range);
        self.out.note(&row.edit)
    }

    /// A row over the stored `v`, shown as `s` says. Only an edit writes `v`, so a fractional import stays as it is
    /// until the user changes it.
    fn field(&mut self, ui: &mut Ui, label: &str, v: &mut f32, reset: f32, s: Shown, enabled: bool) -> bool {
        let (mut shown, reset) = (s.show(*v), s.show(reset));
        if !self.number(ui, label, &mut shown, reset, s, enabled) {
            return false;
        }
        *v = s.store(shown);
        true
    }

    /// A [`field`](Self::field) whose range in the reference application is not measured: a typed value outside it is
    /// held to it without the range alert.
    fn field_without_alert(&mut self, ui: &mut Ui, label: &str, v: &mut f32, reset: f32, s: Shown, enabled: bool) {
        let alert = self.out.out_of_range.take();
        self.field(ui, label, v, reset, s, enabled);
        self.out.out_of_range = alert;
    }

    /// The Hardness row over the stored `hardness`. It applies to a computed round tip only: with a sampled tip it is
    /// disabled, its field is empty and its slider has no thumb, and the stored hardness is kept for a round tip picked
    /// later.
    fn hardness(&mut self, ui: &mut Ui, hardness: &mut f32, reset: f32, tip: &TipShape) {
        // Exhaustive, so a new tip kind must say whether Hardness applies to it rather than being blanked by default.
        let sampled = match tip {
            TipShape::Round => false,
            // An erodible tip has a page of its own; as in the reference application it is never a dual tip.
            TipShape::Sampled(_) | TipShape::Stored(_) | TipShape::Erodible(_) => true,
        };
        let (mut shown, reset) = (AMOUNT.show(*hardness), AMOUNT.show(reset));
        let row = number_field(tl!("Hardness"), &mut shown, reset, AMOUNT, !sampled).blank_when_disabled().show(ui);
        self.out.held(row.out_of_range);
        if self.out.note(&row.edit) {
            *hardness = AMOUNT.store(shown);
        }
    }

    /// A whole-number row over a count or size.
    fn whole(&mut self, ui: &mut Ui, label: &str, v: &mut u32, reset: u32, range: RangeInclusive<f64>, unit: Option<UnitKind>) -> bool {
        let mut shown = f64::from(*v).clamp(*range.start(), *range.end());
        let s = Shown::whole(*range.start(), *range.end(), unit);
        if !self.number(ui, label, &mut shown, f64::from(reset), s, true) {
            return false;
        }
        *v = shown as u32;
        true
    }

    fn check(&mut self, ui: &mut Ui, label: &str, v: &mut bool) -> bool {
        let edit = Checkbox::new(Bind::bound(v)).label(label.to_owned()).show(ui);
        self.out.note(&edit)
    }

    /// `label`'s select over the mask modes except those in `without`.
    fn mode(&mut self, ui: &mut Ui, label: &str, mode: &mut MaskMode, without: &[MaskMode]) {
        let entries: Vec<Entry<MaskMode>> = MASK_MODES.iter().filter(|(m, _)| !without.contains(m)).map(|(m, l)| Entry::new(*m, tl!(*l).to_string())).collect();
        // A brush can store a mode its list leaves out: the closed field still names it (#27450).
        let stored = MASK_MODES.iter().find(|(m, _)| *m == *mode).map_or("", |(_, l)| tl!(*l));
        Field::new(label.to_owned()).show(ui, |ui, _| {
            let edit = Select::new(label.to_owned(), Bind::bound(&mut *mode), &entries).unlisted_label(stored.to_owned()).show(ui);
            self.out.note(&edit);
        });
    }

    /// The tip grid: every tip the presets use, once, as a locked grid. With `frame`, the brush's own entry shows as
    /// picked ([`brush_entry`]). With `reveal` it scrolls to the entry of that preset's tip. Returns
    /// the clicked entry. With `right_click_picks` a right-click picks the tip as a left click does and there is no menu
    /// (#27464). With `pencil` the tips are drawn as the Pencil stamps them (#28356).
    /// On the Dual Brush page (`Grid::Dual`) the tips it can't use, an erodible one, are greyed and take no click.
    fn tip_grid(&mut self, ui: &mut Ui, id: &'static str, frame: bool, reveal: Option<BrushKey>, right_click_picks: bool, grid: Grid) -> Option<TipKey> {
        let tools = &self.app.session.tools;
        let source = PresetSource::new((&tools.presets, grid == Grid::Pencil, grid == Grid::Dual), PresetFns::new(tip_rows));
        let picked_id = picked_dual_id(self.app.ui.tool);
        let selected = frame.then(|| {
            // The clicked Dual Brush entry, until the brush, the library or the current preset is another: the brush got
            // its tip at the least size, so it alone cannot tell which entry was clicked.
            let current = current_key(tools);
            let picked = ui.data(|data| data.get_temp::<PickedDual>(picked_id)).and_then(|picked| {
                let tip = picked.key.tip_in(&tools.presets)?;
                let holds = picked.library == tools.presets.revision() && picked.current == current && same_entry(as_primary_tip(tip), main_tip(&tools.brush));
                holds.then_some(picked.key)
            });
            if picked.is_none() {
                ui.data_mut(|data| data.remove::<PickedDual>(picked_id));
            }
            // Kept while the brush and the presets are unchanged: comparing bitmap tips can mean hashing a large one.
            let facts = (&tools.presets, &tools.brush, current);
            picked.or_else(|| {
                *derived(ui.ctx(), egui::Id::unique((id, "frame")), &facts, || {
                    let rows = source.rows(ui.ctx(), &Env::of(ui));
                    let keys: Vec<TipKey> = rows.iter().map(|row| row.key).collect();
                    let current = facts.2.as_ref().and_then(|key| key.preset_in(&tools.presets));
                    // Else a Dual Brush tip below the least size, which the brush has at that size.
                    brush_entry(&keys, &tools.presets, &tools.brush, current).or_else(|| {
                        let brush = main_tip(&tools.brush);
                        let loaded = |key: &&TipKey| key.dual && key.tip_in(&tools.presets).is_some_and(|tip| same_entry(as_primary_tip(tip), brush));
                        keys.iter().find(loaded).copied()
                    })
                })
            })
        });
        // The preset's tip can be listed under an earlier preset that has the same one.
        let reveal = reveal.as_ref().and_then(|key| key.preset_in(&tools.presets)).and_then(|picked| {
            let keys: Vec<TipKey> = source.rows(ui.ctx(), &Env::of(ui)).iter().map(|row| row.key).collect();
            brush_entry(&keys, &tools.presets, &picked.brush, None)
        });
        let mut state = PresetState::<TipKey>::new();
        state.zoom = TIP_ZOOM;
        let mut browser = PresetBrowser::new(tl!("Brush tips"), Bind::bound(&mut state), &source)
            .browser_id(egui::Id::unique(id))
            .view_lock(PresetView::Grid)
            .toolbar(false)
            .caption_place(CaptionPlace::Below)
            .min_rows(LEAST_TIP_ROWS);
        if right_click_picks {
            browser = browser.row_menu(PresetRowMenu::Off).secondary_picks(true);
        }
        if let Some(key) = selected.flatten() {
            browser = browser.selection(Bind::given(Selection::single(key)));
        }
        if let Some(key) = reveal {
            browser = browser.reveal(key);
        }
        browser.show(ui).events.into_iter().find_map(|event| match event {
            PresetEvent::Select { key, .. } => (grid != Grid::Dual || key.tip_in(&tools.presets).is_some_and(|tip| tip.0.erodible().is_none())).then_some(key),
            _ => None,
        })
    }

    /// `field`, greyed and without a value (empty field, no slider thumb) while the tool has no tip. The stored value
    /// stays and shows again with a tool or mode that has one.
    fn tip_field<'f>(&self, field: SliderField<'f>) -> SliderField<'f> {
        if self.no_tip { field.enabled(false).blank_when_disabled() } else { field }
    }

    /// A Size row over `size` pixels, 1 to `max`; `tip` supplies the original size of a sampled tip. Without a tip it
    /// shows no value, as [`tip_field`](Self::tip_field) does.
    fn size(&mut self, ui: &mut Ui, size: &mut f32, max: f64, tip: &TipShape) {
        let mut diameter = f64::from(*size);
        let mut row = BrushSizeField::new(tl!("Size"), Bind::bound(&mut diameter), max).available(!self.no_tip);
        if let Some((w, h)) = tip.bitmap_size() {
            row = row.restore(w.max(h) as f64);
        }
        let out = row.show(ui);
        self.out.held(out.out_of_range);
        if self.out.note(&out.edit) {
            *size = (diameter as f32).clamp(1.0, max as f32);
        }
    }

    /// Whether a Pencil or Brush pressure toggle has taken over the Control row `id`.
    fn pressure_override(&self, id: &str) -> bool {
        match id {
            "brush-size-ctl" => self.pressure_size,
            "brush-opacity-ctl" => self.pressure_opacity,
            _ => false,
        }
    }

    /// `Control: [Off ▾] [25] [~]`, with this dynamic's response curve editor under it while it is open.
    /// `angle` offers the direction controls (Photoshop only has them for Angle Jitter).
    fn control_row(&mut self, ui: &mut Ui, id: &'static str, d: &mut Dynamic, angle: bool) {
        let pressure_override = self.pressure_override(id);
        // Size, Flow and Opacity offer five controls (#17757, #27448). A saved controller remains in `d` until the user edits it.
        let five = matches!(id, "brush-size-ctl" | "brush-opacity-ctl" | "brush-flow-ctl");
        let n = if five {
            5
        } else if angle || matches!(d.control, Control::InitialDirection | Control::Direction) {
            8
        } else {
            6
        };
        let controls: Vec<DynamicControl<Control>> = CONTROLS[..n]
            .iter()
            .map(|(control, label)| {
                let entry = DynamicControl::new(*control, tl!(*label));
                match control {
                    Control::Fade if !angle => entry.fade().curve(),
                    Control::PenPressure | Control::PenTilt | Control::StylusWheel | Control::Rotation if !angle => entry.curve(),
                    _ => entry,
                }
            })
            .collect();
        // Without a pen Size Jitter's Pen Pressure has no effect (#27466). The other rows were not measured.
        let needs_pen = id == "brush-size-ctl" && d.control == Control::PenPressure && !self.pose_pressure && !self.app.stylus.pen_seen();
        let open = self.app.ui.brush_curves_open.contains(id);
        let shaped = !d.curve.is_linear();
        let mut steps = f64::from(d.fade_steps);
        // The chooser restricts new selections, not editing a loaded Rotation response curve.
        let preserve_rotation_curve = !angle && five;
        let mut curve_toggled = false;
        if pressure_override {
            Row::new().show(ui, |ui, _| {
                control_warning(ui, tl!(PRESSURE_OVERRIDE_LABEL));
                Field::new(tl!("Control").to_owned()).show(ui, |ui, _| {
                    Row::new().show(ui, |ui, _| {
                        let entries = [Entry::new(Control::PenPressure, tl!("Pen Pressure").to_owned())];
                        Select::new(tl!("Control").to_owned(), Bind::given(Control::PenPressure), &entries).enabled(false).show(ui);
                    });
                });
            });
        } else if self.blank && !angle && d.control == Control::Fade {
            // The row's Fade steps field always shows a number, so the greyed page draws its own, empty, with the row's
            // response curve toggle after it. Angle Jitter's Fade has neither, so it takes the row below.
            Field::new(tl!("Control").to_owned()).show(ui, |ui, _| {
                Row::new().show(ui, |ui, _| {
                    let entries = [Entry::new(Control::Fade, tl!("Fade").to_owned())];
                    Select::new(tl!("Control").to_owned(), Bind::given(Control::Fade), &entries).enabled(false).show(ui);
                    NumberField::new(tl!("Fade steps").to_owned(), Bind::given(None)).enabled(false).show(ui);
                    ToggleButton::new(tl!("Response curve").to_owned(), Bind::given(open || shaped))
                        .icon(IconSpec::svg(IconId::new("spline")))
                        .icon_only()
                        .enabled(false)
                        .show(ui);
                });
            });
        } else if id == "brush-size-ctl"
            && let Some((_, stored)) = CONTROLS[n..].iter().find(|(control, _)| *control == d.control)
        {
            // The framework's row shows an empty list for a stored control it does not offer; this one names it (#27448).
            let entries: Vec<Entry<Control>> = CONTROLS[..n].iter().map(|(control, label)| Entry::new(*control, tl!(*label).to_owned())).collect();
            let rotation = d.control == Control::Rotation;
            let words = Env::of(ui).words::<BrushSettingsWords>();
            Field::new(words.control.clone()).show(ui, |ui, _| {
                Row::new().show(ui, |ui, _| {
                    Select::new(words.control.clone(), Bind::bound(&mut d.control), &entries).unlisted_label(tl!(*stored).to_owned()).show(ui);
                    if rotation {
                        let toggle = ToggleButton::new(words.response_curve.clone(), Bind::given(open || shaped))
                            .icon(IconSpec::svg(IconId::new("spline")))
                            .icon_only()
                            .show(ui);
                        curve_toggled = !toggle.events.is_empty();
                    }
                });
            });
        } else {
            let mut control = |ui: &mut Ui| {
                let mut row = DynamicControlRow::new(&controls, Bind::bound(&mut d.control), Bind::bound(&mut steps)).curve(open, shaped);
                if preserve_rotation_curve {
                    row = row.curve_for_unoffered(Control::Rotation);
                }
                row.show(ui)
            };
            let result = if id == "brush-size-ctl" {
                // The control keeps its own salted place, so the field keeps the focus as the icon comes and goes.
                let shown = Row::new().show(ui, |ui, _| {
                    if needs_pen {
                        control_warning(ui, tl!(NO_PEN_LABEL));
                    }
                    Row::new().id_salt("control").show(ui, |ui, _| control(ui)).inner
                });
                shown.inner.flatten()
            } else {
                Some(control(ui))
            };
            if let Some(result) = result {
                self.out.held(result.steps_out_of_range);
                if self.out.note_events(&result.steps) {
                    d.fade_steps = steps.round().clamp(1.0, 9999.0) as u32;
                }
                curve_toggled = result.curve_toggled;
            }
        }
        let open = if curve_toggled {
            if !self.app.ui.brush_curves_open.remove(id) {
                self.app.ui.brush_curves_open.insert(id);
            }
            !open
        } else {
            open
        };
        // The chooser can change a loaded Rotation while it draws. Use the resulting control for the editor.
        let shows_curve = (preserve_rotation_curve && d.control == Control::Rotation) || controls.iter().any(|entry| entry.value == d.control && entry.curve);
        // The override uses raw pressure. Keep the saved curve and its open state for the preset.
        if open && !pressure_override && shows_curve {
            let mut points = d.curve.points();
            if self.out.note_events(&pressure_curve_ui::editor(ui, tl!("Response curve"), &mut points)) {
                d.curve = paint::ResponseCurve::new(&points);
            }
        }
    }

    /// A jitter row, its Control row and (optionally) the Minimum row: one Photoshop block. Minimum belongs to the
    /// control: Off disables editing without discarding its saved value.
    fn dynamic(&mut self, ui: &mut Ui, row: DynamicRow<'_>, d: &mut Dynamic, reset: &Dynamic) {
        let DynamicRow { id, label, angle, minimum } = row;
        self.field(ui, label, &mut d.jitter, reset.jitter, AMOUNT, true);
        self.control_row(ui, id, d, angle);
        if let Some(label) = minimum {
            // The pressure toggle ignores the saved Minimum, so the field stays disabled while it is on.
            let enabled = d.control != Control::Off && !self.pressure_override(id);
            if id == ROUNDNESS_CONTROL {
                self.field_without_alert(ui, label, &mut d.minimum, reset.minimum, AMOUNT, enabled);
            } else {
                self.field(ui, label, &mut d.minimum, reset.minimum, AMOUNT, enabled);
            }
        }
    }

    /// The Scatter row with its Both Axes switch under it.
    fn scatter(&mut self, ui: &mut Ui, amount: &mut f32, both_axes: &mut bool, reset: f32) {
        self.field(ui, tl!("Scatter"), amount, reset, Shown::percent(0.0, 1000.0), true);
        self.check(ui, tl!("Both Axes"), both_axes);
    }

    /// The Spacing switch over its slider and percent field (1 to 1000 %), enabled with the switch and without a value
    /// while it is off (#28357); the stored one shows again with it. The field has the line to itself: beside the
    /// switch it was pushed out of a narrow panel (#27443).
    fn spacing(&mut self, ui: &mut Ui, b: &mut BrushSettings, reset: f32) {
        self.check(ui, tl!("Spacing"), &mut b.spacing_enabled);
        let s = Shown::percent(1.0, 1000.0);
        let mut shown = (f64::from(b.spacing) * s.factor).round().clamp(s.min, s.max);
        let reset = (f64::from(reset) * s.factor).round().clamp(s.min, s.max);
        let field = SliderField::new(tl!("Spacing"), Bind::bound(&mut shown).reset(reset), s.min..=s.max)
            .layout(SliderFieldLayout::Inline)
            .step(1.0)
            .unit_kind(UnitKind::Percent);
        let field = if b.spacing_enabled { field } else { field.enabled(false).blank_when_disabled() };
        let row = self.tip_field(field).show(ui);
        self.out.held(row.out_of_range);
        if self.out.note(&row.edit) {
            b.spacing = ((shown / s.factor) as f32).clamp(0.01, 10.0);
        }
    }

    /// Brush Tip Shape: the tip grid and the tip's own controls. Picking a tip copies the tip fields only (the
    /// dynamics sections stay as they are, as in Photoshop) and reports the first preset with that tip so the caller can
    /// mark it current, unless the current preset has the tip too; the fields are also copied into the working brush so
    /// this frame's controls start from them.
    fn tip_shape(&mut self, ui: &mut Ui, b: &mut BrushSettings, d: &BrushSettings, tool: Tool) {
        let reveal = newly_picked(self.app, ui);
        let grid = if tool == Tool::Pencil { Grid::Pencil } else { Grid::Brush };
        let clicked = self.tip_grid(ui, "brush-tip-grid", true, reveal, true, grid);
        let tools = &self.app.session.tools;
        if let Some(key) = clicked
            && let Some(tip) = key.tip_in(&tools.presets)
            && let Some(p) = tools.presets.get(key.preset)
        {
            if key.dual {
                let picked = PickedDual { key, library: tools.presets.revision(), current: current_key(tools) };
                ui.data_mut(|data| data.insert_temp(picked_dual_id(tool), picked));
            } else {
                ui.data_mut(|data| data.remove::<PickedDual>(picked_dual_id(tool)));
            }
            let tip_name = if key.dual { sampled_name(&tools.presets, tip.0).cloned() } else { p.brush.tip_name.clone() };
            let current = current_key(tools).and_then(|key| key.preset_in(&tools.presets));
            if !key.dual && !current.is_some_and(|c| same_entry(main_tip(&c.brush), tip)) {
                let nth = tools.presets.iter().take(key.preset).filter(|q| q.name.eq_ignore_ascii_case(&p.name)).count();
                self.out.picked = Some(BrushKey::preset(&p.name, nth));
            }
            let (shape, size, hardness, angle, roundness, spacing) = as_primary_tip(tip);
            let mut shape = shape.clone();
            // A picked tip is a new one, however worn the preset was saved.
            if let TipShape::Erodible(e) = &mut shape {
                *e = e.sharpened();
            }
            (b.tip, b.tip_name, b.size, b.hardness, b.angle, b.roundness, b.spacing) = (shape.into(), tip_name, size, hardness, angle, roundness, spacing);
            return;
        }
        let max = f64::from(b.max_size());
        self.size(ui, &mut b.size, max, &b.tip.clone());
        if let Some(mut tip) = b.tip.erodible().copied() {
            if self.erodible(ui, &mut tip) {
                b.tip = TipShape::Erodible(tip).into();
            }
            self.spacing(ui, b, d.spacing);
            return;
        }
        Row::new().wrap(true).show(ui, |ui, _| {
            self.check(ui, tl!("Flip X"), &mut b.flip_x);
            self.check(ui, tl!("Flip Y"), &mut b.flip_y);
        });
        let degrees = Shown::whole(-180.0, 180.0, Some(UnitKind::Degrees));
        self.field(ui, tl!("Angle:"), &mut b.angle, d.angle, degrees, true);
        self.field(ui, tl!("Roundness:"), &mut b.roundness, d.roundness, Shown::percent(0.0, 100.0), true);
        let mut tip = TipAngle::new(f64::from(b.angle), f64::from(b.roundness));
        let edit = TipEllipse::new(tl!("Angle and roundness"), Bind::bound(&mut tip)).show(ui);
        if self.out.note(&edit) {
            b.angle = tip.degrees as f32;
            b.roundness = tip.roundness as f32;
        }
        self.hardness(ui, &mut b.hardness, d.hardness, &b.tip);
        self.spacing(ui, b, d.spacing);
    }

    /// An erodible tip's own controls: Softness, Shape and the button that sharpens it. Whether `tip` was edited.
    fn erodible(&mut self, ui: &mut Ui, tip: &mut ErodibleTip) -> bool {
        let mut edited = self.field(ui, tl!("Softness"), &mut tip.softness, ErodibleTip::default().softness, AMOUNT, true);
        let entries: Vec<Entry<Option<ErodibleShape>>> = ERODIBLE_SHAPES.iter().map(|(s, l)| Entry::new(*s, tl!(*l).to_string())).collect();
        let shown = (!tip.custom).then_some(tip.shape);
        let mut shape = shown;
        Field::new(tl!("Shape")).show(ui, |ui, _| {
            let edit = Select::new(tl!("Shape"), Bind::bound(&mut shape), &entries).show(ui);
            self.out.note(&edit);
        });
        if shape != shown {
            // Another shape starts sharp; the shape the tip already has comes back as it was.
            *tip = match shape {
                None => ErodibleTip { custom: true, ..*tip },
                Some(s) if s == tip.shape => ErodibleTip { custom: false, ..*tip },
                Some(shape) => ErodibleTip { shape, ..tip.sharpened() },
            };
            edited = true;
        }
        if Button::new(tl!("Sharpen")).tooltip(tl!("Give the worn brush tip its new shape again")).show(ui).clicked() {
            super::brush_panel::run_or_status(self.app, "brush.sharpenTip", serde_json::json!({}));
        }
        edited
    }

    fn shape_dynamics(&mut self, ui: &mut Ui, b: &mut BrushSettings, d: &BrushSettings) {
        let (sd, dd) = (&mut b.shape_dynamics, &d.shape_dynamics);
        self.field(ui, tl!("Size Jitter"), &mut sd.size.jitter, dd.size.jitter, AMOUNT, true);
        self.control_row(ui, "brush-size-ctl", &mut sd.size, false);
        // Pressure replaces the base size control, but active size jitter still uses the saved floor.
        let minimum_enabled = if self.pressure_override("brush-size-ctl") { sd.enabled && sd.size.jitter > 0.0 } else { sd.size.control != Control::Off };
        self.field(ui, tl!("Minimum Diameter"), &mut sd.size.minimum, dd.size.minimum, AMOUNT, minimum_enabled);
        // Tilt Scale applies with the size control on Pen Tilt (greyed out otherwise, like Photoshop).
        let tilt = sd.size.control == Control::PenTilt;
        self.field_without_alert(ui, tl!("Tilt Scale"), &mut sd.tilt_scale, dd.tilt_scale, Shown::percent(0.0, 200.0), tilt);
        self.dynamic(ui, DynamicRow { id: "brush-angle-ctl", label: tl!("Angle Jitter"), angle: true, minimum: None }, &mut sd.angle, &dd.angle);
        self.dynamic(
            ui,
            DynamicRow { id: ROUNDNESS_CONTROL, label: tl!("Roundness Jitter"), angle: false, minimum: Some(tl!("Minimum Roundness")) },
            &mut sd.roundness,
            &dd.roundness,
        );
        Row::new().wrap(true).show(ui, |ui, _| {
            self.check(ui, tl!("Flip X Jitter"), &mut sd.flip_x_jitter);
            self.check(ui, tl!("Flip Y Jitter"), &mut sd.flip_y_jitter);
        });
        self.check(ui, tl!("Brush Projection"), &mut sd.brush_projection);
    }

    fn scattering(&mut self, ui: &mut Ui, b: &mut BrushSettings, d: &BrushSettings) {
        let (sc, dd) = (&mut b.scattering, &d.scattering);
        self.scatter(ui, &mut sc.scatter.jitter, &mut sc.both_axes, dd.scatter.jitter);
        self.control_row(ui, "brush-scatter-ctl", &mut sc.scatter, false);
        self.whole(ui, tl!("Count"), &mut sc.count, dd.count, 1.0..=16.0, None);
        self.dynamic(ui, DynamicRow { id: "brush-count-ctl", label: tl!("Count Jitter"), angle: false, minimum: None }, &mut sc.count_jitter, &dd.count_jitter);
    }

    /// The pick of a library pattern as the brush's tile.
    fn texture_pattern(&mut self, ui: &mut Ui, tx: &mut paint::Texture) {
        let selected = tx.pattern_id.clone().unwrap_or_default();
        if let Some(id) = pattern_picker(self.app, ui, &selected)
            && let Some(picked) = self.app.session.patterns.items.iter().find(|p| p.id == id)
        {
            tx.pattern = Pattern::Tile(photocraft_engine::pattern_cmds::library_brush_tile(&self.app.session, picked));
            tx.pattern_id = Some(id);
        }
    }

    fn texture(&mut self, ui: &mut Ui, b: &mut BrushSettings, d: &BrushSettings) {
        let (tx, dd) = (&mut b.texture, &d.texture);
        self.texture_pattern(ui, tx);
        let mut style = match &tx.pattern {
            Pattern::Procedural { style, .. } => Some(*style),
            Pattern::Tile(_) | Pattern::Stored(_) => None,
        };
        let held = style;
        let mut entries: Vec<Entry<Option<PatternStyle>>> = PATTERNS.iter().map(|(s, l)| Entry::new(Some(*s), tl!(*l).to_string())).collect();
        if style.is_none() {
            entries.push(Entry::new(None, tl!("Custom").to_string()));
        }
        Field::new(tl!("Pattern")).show(ui, |ui, _| {
            let edit = Select::new(tl!("Pattern"), Bind::bound(&mut style), &entries).show(ui);
            self.out.note(&edit);
        });
        if style != held
            && let Some(s) = style
        {
            let size = match &tx.pattern {
                Pattern::Procedural { size, .. } => *size,
                Pattern::Tile(_) | Pattern::Stored(_) => 128,
            };
            tx.pattern = Pattern::Procedural { style: s, size, seed: 1 };
            tx.pattern_id = None;
        }
        self.check(ui, tl!("Invert"), &mut tx.invert);
        if let Pattern::Procedural { size, .. } = &mut tx.pattern {
            self.whole(ui, tl!("Pattern Size"), size, 128, 16.0..=1024.0, Some(UnitKind::Pixels));
        }
        // The row takes 1 to 1000 %; a stored scale below that still shows as it is stored (#27458).
        let scale = Shown::percent(1.0, 1000.0);
        let mut shown_scale = Shown { min: 0.0, ..scale }.show(tx.scale);
        if self.number(ui, tl!("Scale"), &mut shown_scale, scale.show(dd.scale), scale, true) {
            tx.scale = scale.store(shown_scale);
        }
        let brightness = Shown { factor: 150.0, min: -150.0, max: 150.0, unit: None };
        self.field(ui, tl!("Brightness"), &mut tx.brightness, dd.brightness, brightness, true);
        // Photoshop's -50..100 contrast onto the model's -1..1.
        let shown_contrast = |c: f32| f64::from(if c < 0.0 { c * 50.0 } else { c * 100.0 }.round());
        let mut contrast = shown_contrast(tx.contrast);
        if self.number(ui, tl!("Contrast"), &mut contrast, shown_contrast(dd.contrast), Shown::whole(-50.0, 100.0, None), true) {
            tx.contrast = (if contrast < 0.0 { contrast / 50.0 } else { contrast / 100.0 }) as f32;
        }
        self.check(ui, tl!("Texture Each Tip"), &mut tx.each_tip);
        self.mode(ui, tl!("Mode:"), &mut tx.mode, &[]);
        self.field(ui, tl!("Depth"), &mut tx.depth, dd.depth, AMOUNT, true);
        let each = tx.each_tip;
        Stack::new().enabled(each).show(ui, |ui, _| {
            // Greyed while neither the jitter nor a control varies the depth (#27447).
            let varies = tx.depth_jitter.jitter > 0.0 || tx.depth_jitter.control != Control::Off;
            self.field(ui, tl!("Minimum Depth"), &mut tx.depth_jitter.minimum, dd.depth_jitter.minimum, AMOUNT, varies);
            self.field(ui, tl!("Depth Jitter"), &mut tx.depth_jitter.jitter, dd.depth_jitter.jitter, AMOUNT, true);
            self.control_row(ui, "brush-depth-ctl", &mut tx.depth_jitter, false);
        });
    }

    fn dual_brush(&mut self, ui: &mut Ui, b: &mut BrushSettings, d: &BrushSettings) {
        let (db, dd) = (&mut b.dual_brush, &d.dual_brush);
        self.mode(ui, tl!("Mode:"), &mut db.mode, &[MaskMode::Subtract, MaskMode::Height]);
        self.check(ui, tl!("Flip"), &mut db.flip);
        // The dual tip is a sub-setting, not a selection: no persistent highlight (a look-alike match would highlight
        // an arbitrary duplicate).
        // Its right-click is not measured in the reference and keeps the menu.
        if let Some(key) = self.tip_grid(ui, "brush-dual-grid", false, None, false, Grid::Dual)
            && let Some((tip, size, hardness, angle, roundness, spacing)) = key.tip_in(&self.app.session.tools.presets)
        {
            (db.tip, db.size, db.hardness, db.angle, db.roundness, db.spacing) = (tip.clone(), size, hardness, angle, roundness, spacing);
        }
        self.size(ui, &mut db.size, f64::from(MAX_BRUSH_SIZE), &db.tip.clone());
        let s = Shown::percent(1.0, 1000.0);
        let mut spacing = s.show(db.spacing);
        let row = self.tip_field(number_field(tl!("Spacing"), &mut spacing, s.show(dd.spacing), s, true)).show(ui);
        self.out.held(row.out_of_range);
        if self.out.note(&row.edit) {
            db.spacing = s.store(spacing);
        }
        self.scatter(ui, &mut db.scatter, &mut db.both_axes, dd.scatter);
        self.whole(ui, tl!("Count"), &mut db.count, dd.count, 1.0..=16.0, None);
    }

    fn color_dynamics(&mut self, ui: &mut Ui, b: &mut BrushSettings, d: &BrushSettings) {
        let (c, dd) = (&mut b.color_dynamics, &d.color_dynamics);
        self.check(ui, tl!("Apply Per Tip"), &mut c.per_tip);
        self.dynamic(ui, DynamicRow { id: "brush-fgbg-ctl", label: tl!("Foreground/Background Jitter"), angle: false, minimum: None }, &mut c.fg_bg, &dd.fg_bg);
        self.field(ui, tl!("Hue Jitter"), &mut c.hue_jitter, dd.hue_jitter, AMOUNT, true);
        self.field(ui, tl!("Saturation Jitter"), &mut c.saturation_jitter, dd.saturation_jitter, AMOUNT, true);
        self.field(ui, tl!("Brightness Jitter"), &mut c.brightness_jitter, dd.brightness_jitter, AMOUNT, true);
        self.field(ui, tl!("Purity"), &mut c.purity, dd.purity, Shown::percent(-100.0, 100.0), true);
    }

    fn transfer(&mut self, ui: &mut Ui, b: &mut BrushSettings, d: &BrushSettings, tool: Tool) {
        let (tr, dd) = (&mut b.transfer, &d.transfer);
        let minimum = Some(tl!("Minimum"));
        // The Mixer Brush has no opacity: grey the whole Opacity Jitter row, keep the stored values.
        Stack::new().enabled(tool != Tool::MixerBrush).show(ui, |ui, _| {
            self.dynamic(ui, DynamicRow { id: "brush-opacity-ctl", label: tl!("Opacity Jitter"), angle: false, minimum }, &mut tr.opacity, &dd.opacity);
        });
        let flow_enabled = tool != Tool::Pencil && !eraser_ui::pencil_mode(self.app, tool) && !eraser_ui::block_mode(self.app, tool);
        Stack::new().enabled(flow_enabled).show(ui, |ui, _| {
            self.dynamic(ui, DynamicRow { id: "brush-flow-ctl", label: tl!("Flow Jitter"), angle: false, minimum }, &mut tr.flow, &dd.flow);
        });
        // Wetness and mix only affect the Mixer Brush. Keep their settings visible and saved for other tools, but
        // disable the whole blocks, including controllers and minimums.
        Stack::new().enabled(tool == Tool::MixerBrush).show(ui, |ui, _| {
            self.dynamic(ui, DynamicRow { id: "brush-wet-ctl", label: tl!("Wetness Jitter"), angle: false, minimum }, &mut tr.wetness, &dd.wetness);
            self.dynamic(ui, DynamicRow { id: "brush-mix-ctl", label: tl!("Mix Jitter"), angle: false, minimum }, &mut tr.mix, &dd.mix);
        });
        self.mixer_options(ui, &mut b.mixer, &d.mixer);
    }

    /// The Mixer Brush options the brush carries (Photoshop shows them in the Mixer Brush's options bar;
    /// `paint.mixerBrush` uses them unless its params override them).
    fn mixer_options(&mut self, ui: &mut Ui, m: &mut paint::mixer::MixerSettings, d: &paint::mixer::MixerSettings) {
        Divider::horizontal().show(ui);
        Text::new(tl!("Mixer Brush")).shade(Shade::Muted).show(ui);
        self.field(ui, tl!("Wet"), &mut m.wet, d.wet, AMOUNT, true);
        self.field(ui, tl!("Load"), &mut m.load, d.load, AMOUNT, true);
        self.field(ui, tl!("Mix"), &mut m.mix, d.mix, AMOUNT, true);
        self.field(ui, tl!("Flow"), &mut m.flow, d.flow, AMOUNT, true);
        self.check(ui, tl!("Sample All Layers"), &mut m.sample_all_layers);
        self.check(ui, tl!("Load the brush after each stroke"), &mut m.load_after_stroke);
        self.check(ui, tl!("Clean the brush after each stroke"), &mut m.clean_after_stroke);
    }

    fn pose(&mut self, ui: &mut Ui, b: &mut BrushSettings, d: &BrushSettings) {
        let (p, dd) = (&mut b.pose, &d.pose);
        self.field(ui, tl!("Tilt X"), &mut p.tilt_x, dd.tilt_x, TILT, true);
        self.check(ui, tl!("Override Tilt X"), &mut p.override_tilt_x);
        self.field(ui, tl!("Tilt Y"), &mut p.tilt_y, dd.tilt_y, TILT, true);
        self.check(ui, tl!("Override Tilt Y"), &mut p.override_tilt_y);
        self.field(ui, tl!("Rotation"), &mut p.rotation, dd.rotation, Shown::whole(0.0, 360.0, Some(UnitKind::Degrees)), true);
        self.check(ui, tl!("Override Rotation"), &mut p.override_rotation);
        // 1 to 100 %, as the reference takes it: 0 typed becomes 1 % (#17629).
        self.field(ui, tl!("Pressure"), &mut p.pressure, dd.pressure, Shown::percent(1.0, 100.0), true);
        self.check(ui, tl!("Override Pressure"), &mut p.override_pressure);
    }
}

/// Files the current preset for the Brush Tip Shape grid to scroll to (#28355) when it differs from the one last seen,
/// or was picked on a tool that had none. It runs every frame, whichever page or panel shows, so a pick made while the
/// grid was away is kept even when the preset is back to the one the grid last showed. A switch to another tool's brush
/// with no preset is not a pick: what was seen stays, so switching back leaves the grid where it was scrolled. The grid
/// takes the preset with [`newly_picked`]. The brushes the performance report takes up are not the user's picks.
pub(crate) fn note_preset_change(app: &mut PhotocraftApp) {
    if crate::shortcuts::measuring(app) {
        return;
    }
    let tool = app.ui.brush_tool;
    let Some(key) = current_key(&app.session.tools) else {
        if app.ui.brush_tip_seen.as_ref().is_some_and(|(owner, _)| *owner != tool) {
            app.ui.brush_tip_bare = Some(tool);
        } else {
            // Cleared on the tool that had it (Reset Tool): picking it again scrolls the grid.
            app.ui.brush_tip_seen = None;
            app.ui.brush_tip_reveal = None;
        }
        return;
    };
    let picked_on_bare_tool = app.ui.brush_tip_bare.take() == Some(tool);
    if picked_on_bare_tool || app.ui.brush_tip_seen.as_ref().is_none_or(|(_, seen)| *seen != key) {
        app.ui.brush_tip_reveal = Some(key.clone());
    }
    app.ui.brush_tip_seen = Some((tool, key));
}

/// The preset the Brush Tip Shape grid has yet to scroll to (#28355): the grid shows it once, and scrolling by hand
/// afterwards stays. A measuring run draws nothing, so it leaves the request to the real one. All tools share
/// this grid and its scroll position, so it takes the request even while the tool shown has no preset: kept for later, it
/// would undo a scroll by hand made in between.
fn newly_picked(app: &mut PhotocraftApp, ui: &Ui) -> Option<BrushKey> {
    if ui.is_sizing_pass() || craft::ui::runtime::measure::active(ui.ctx()) {
        return None;
    }
    note_preset_change(app);
    app.ui.brush_tip_reveal.take()
}

/// Whether the options bar pressure toggles take over the Control rows of `tool` (#17767, #25342).
pub(super) fn pressure_toggles_shown(tool: Tool) -> bool {
    matches!(tool, Tool::Pencil | Tool::Brush)
}

/// Controls for section `i` (see [`crate::brush_panel::SECTIONS`]; the panel sends any other index back to 0).
/// The tip grids read the preset library from `app`; the active `tool` determines which Transfer controls apply.
/// Reports the name of a preset whose tip was picked in the Brush Tip Shape grid, the history key of the pass's last
/// edit and a typed value its field held to the range.
pub(crate) fn section_body(app: &mut PhotocraftApp, ui: &mut Ui, b: &mut BrushSettings, i: usize, tool: Tool) -> SectionOut {
    let defaults = BrushSettings::default();
    let blank = super::brush_panel::no_brush_settings(tool) && !ui.is_enabled();
    let no_tip = blank || eraser_ui::block_mode(app, tool);
    // A mouse point counts as a full-pressure reading, which the pose replaces only with its Override box on; with Use
    // Tablet Pressure off no point has a reading, and the pose always supplies it (`paint::apply_pose`).
    let pose_pressure = b.pose.enabled && (b.pose.override_pressure || !app.session.prefs().tools.use_tablet_pressure);
    let mut pane = Pane {
        app,
        out: SectionOut::default(),
        pressure_size: pressure_toggles_shown(tool) && b.pressure_size,
        pressure_opacity: pressure_toggles_shown(tool) && b.pressure_opacity,
        pose_pressure,
        no_tip,
        blank,
    };
    match i {
        0 => pane.tip_shape(ui, b, &defaults, tool),
        1 => pane.shape_dynamics(ui, b, &defaults),
        2 => pane.scattering(ui, b, &defaults),
        3 => pane.texture(ui, b, &defaults),
        4 => pane.dual_brush(ui, b, &defaults),
        5 => pane.color_dynamics(ui, b, &defaults),
        6 => pane.transfer(ui, b, &defaults, tool),
        _ => pane.pose(ui, b, &defaults),
    }
    pane.out
}

#[cfg(test)]
mod tests;

#[cfg(test)]
#[path = "brush_settings_dual_mode_list_tests.rs"]
mod brush_settings_dual_mode_list_tests;

#[cfg(test)]
#[path = "brush_pose_pressure_range_tests.rs"]
mod brush_pose_pressure_range_tests;

#[cfg(test)]
#[path = "brush_settings_size_control_list_tests.rs"]
mod brush_settings_size_control_list_tests;

#[cfg(test)]
#[path = "brush_control_pressure_lock_tests.rs"]
mod brush_control_pressure_lock_tests;

#[cfg(test)]
#[path = "brush_settings_pen_warning_tests.rs"]
mod brush_settings_pen_warning_tests;

#[cfg(test)]
#[path = "brush_settings_field_ranges_tests.rs"]
mod brush_settings_field_ranges_tests;

#[cfg(test)]
#[path = "brush_pressure_toggles_brush_tests.rs"]
mod brush_pressure_toggles_brush_tests;

#[cfg(test)]
#[path = "brush_sections_sampled_hardness_tests.rs"]
mod brush_sections_sampled_hardness_tests;

#[cfg(test)]
#[path = "brush_settings_tip_grid_reveal_tests.rs"]
mod brush_settings_tip_grid_reveal_tests;

#[cfg(test)]
#[path = "brush_settings_tip_grid_entries_tests.rs"]
mod brush_settings_tip_grid_entries_tests;

#[cfg(test)]
#[path = "brush_settings_tip_frame_tests.rs"]
mod brush_settings_tip_frame_tests;

#[cfg(test)]
#[path = "brush_settings_spacing_off_tests.rs"]
mod brush_settings_spacing_off_tests;

#[cfg(test)]
#[path = "brush_settings_right_click_tests.rs"]
mod brush_settings_right_click_tests;
