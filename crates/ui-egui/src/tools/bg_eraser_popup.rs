//! The Background Eraser's compact brush popup (#11910): the Brush Preset picker's compact form
//! (no preset list, search or gear) that its options-bar chip and a canvas right-click open, as in
//! Photoshop. The picker's head shows Size, Hardness and the tip widget. [`rows`] adds Spacing,
//! Angle, Roundness and the "Size:" and "Tolerance:" pen selects, with their tablet warnings.
//!
//! The Color Replacement tool's popup (#11931) uses the same fields, with the tip widget between Spacing and Angle
//! instead of in the head (#29149): [`color_replacement_rows`]. Both report values typed out
//! of range for the caller's alert. Quick Selection's popup (#12928) is the same
//! without the "Tolerance:" select, which belongs to the erasing and replacing tools:
//! [`quick_selection_rows`]. The Healing Brush's (#12107) and the Spot Healing Brush's (#12580) popups use the same rows.
//!
//! The rows edit the caller's copy of the brush; the Tolerance control is a tool option
//! (`ToolOptions::bg_tolerance_control`, `ToolOptions::cr_tolerance_control`).

use craft::behavior::IconId;
use craft::draw::ui::brush_presets::BrushPresetWords;
use craft::draw::ui::brush_settings::{TipAngle, TipEllipse};
use craft::theme::variant::Tone;
use craft::ui::contract::{Bind, Entry, Props as _, Show as _, ShowContainer as _, SideLabel, Sizing};
use craft::ui::display::Icon;
use craft::ui::form::{Field, SliderField};
use craft::ui::layout_components::Row;
use craft::ui::pickers::Select;
use craft::ui::primitives::IconSpec;
use craft::ui::runtime::env::{Env, UnitKind};
use craft::ui::runtime::focus;
use craft::ui::text::RangeAlert;
use photocraft_engine::BrushSettings;
use photocraft_engine::paint::Control;

/// The pen selects' entries, as stored.
pub const OFF: &str = "off";
pub const PEN_PRESSURE: &str = "penPressure";
pub const STYLUS_WHEEL: &str = "stylusWheel";
/// The tooltip of the warning triangle next to a pen select set to a pen control.
pub const PRESSURE_WARNING: &str = "Control by pen pressure requires the use of a pressure sensitive tablet";

/// Whether a pen select set to `control` shows the tablet warning: Pen Pressure and Stylus Wheel do,
/// Off does not (#18059).
pub fn warns(control: &str) -> bool {
    matches!(control, PEN_PRESSURE | STYLUS_WHEEL)
}

fn pen_entries() -> [Entry<String>; 3] {
    [
        Entry::new(OFF.to_string(), tl!("Off")),
        Entry::new(PEN_PRESSURE.to_string(), tl!("Pen Pressure")),
        Entry::new(STYLUS_WHEEL.to_string(), tl!("Stylus Wheel")),
    ]
}

/// What the brush's "Size:" control is: its Shape Dynamics size control. The options bar's
/// "Always use pressure for size" switch (`pressure_size`) is a separate override, as in the
/// reference, where it stays off while "Size:" reads Pen Pressure (#11931).
pub fn size_control(b: &BrushSettings) -> &'static str {
    match (b.shape_dynamics.enabled, b.shape_dynamics.size.control) {
        (true, Control::PenPressure) => PEN_PRESSURE,
        (true, Control::StylusWheel) => STYLUS_WHEEL,
        _ => OFF,
    }
}

/// Set the brush's "Size:" control.
pub fn set_size_control(b: &mut BrushSettings, control: &str) {
    let to = match control {
        PEN_PRESSURE => Control::PenPressure,
        STYLUS_WHEEL => Control::StylusWheel,
        _ => Control::Off,
    };
    if to != Control::Off {
        b.shape_dynamics.enabled = true;
        b.shape_dynamics.size.control = to;
    } else if matches!(b.shape_dynamics.size.control, Control::PenPressure | Control::StylusWheel) {
        b.shape_dynamics.size.control = Control::Off;
    }
}

/// The reference's tablet warning triangle, next to a pen select set to a pen control.
fn warning(ui: &mut egui::Ui) {
    Icon::new(IconSpec::svg(IconId::new("warning"))).tone(Tone::Warn).label(tl!(PRESSURE_WARNING).to_owned()).show(ui);
}

/// What the compact rows report: the coalesce key of a brush edit, and a value typed out of range for
/// the caller's alert.
#[derive(Default)]
pub struct RowsOutput {
    pub key: Option<String>,
    pub out_of_range: Option<RangeAlert>,
    /// What the rows' own tip widget ([`color_replacement_rows`]) set in this pass.
    pub tip_set: TipSet,
}

/// The components of the brush's tip the tip widget changed in a pass.
#[derive(Clone, Copy, Default)]
pub struct TipSet {
    pub angle: bool,
    pub roundness: bool,
}

/// The Background Eraser's rows (#11910) under the compact picker's head, in the reference's order: Spacing (1 to 1000 %), the Angle and Roundness fields,
/// then the "Size:" and "Tolerance:" selects with their tablet warnings. A value typed out of range
/// takes the closest one and is reported for the range alert (#20732). The Angle is the brush's own,
/// so it is the value the options bar and the Brush Settings panel show.
pub fn rows(ui: &mut egui::Ui, brush: &mut BrushSettings, tolerance_control: &mut String) -> RowsOutput {
    compact_rows(ui, brush, Some(tolerance_control), 1.0, false)
}

/// The Color Replacement tool's rows (#11931): the Background Eraser's, with the tip widget between Spacing and
/// Angle, as in the reference (#29149). The picker's head leaves it out.
pub fn color_replacement_rows(ui: &mut egui::Ui, brush: &mut BrushSettings, tolerance_control: &mut String) -> RowsOutput {
    compact_rows(ui, brush, Some(tolerance_control), 1.0, true)
}

/// Quick Selection's rows under the compact picker's head (#12928): the Color Replacement rows without
/// the "Tolerance:" select, so Spacing, Angle, Roundness and "Size:".
pub fn quick_selection_rows(ui: &mut egui::Ui, brush: &mut BrushSettings) -> RowsOutput {
    compact_rows(ui, brush, None, 1.0, false)
}

/// The Healing Brush's rows under the compact picker's head (#12107, #23765): Quick Selection's
/// rows, with Roundness accepting 0–100 %.
pub fn healing_rows(ui: &mut egui::Ui, brush: &mut BrushSettings) -> RowsOutput {
    compact_rows(ui, brush, None, 0.0, false)
}

/// Spacing, Angle, Roundness and the pen selects; the "Tolerance:" select only with a `tolerance_control`, the tip
/// widget after Spacing only with `tip_widget`.
fn compact_rows(ui: &mut egui::Ui, brush: &mut BrushSettings, tolerance_control: Option<&mut String>, min_roundness: f64, tip_widget: bool) -> RowsOutput {
    let (spacing_key, spacing_alert) = spacing_row(ui, brush);
    // The tip widget comes last in Tab order, so Tab goes from it to Size, as from its place in the head.
    let after_widget = egui::Id::unique("photocraft.compact_popup.after_tip_widget");
    focus::reserve_slot(ui.ctx(), after_widget);
    let (widget_key, tip_set) = if tip_widget { tip_widget_row(ui, brush) } else { (None, TipSet::default()) };
    let tip = focus::fill_slot(&ui.ctx().clone(), after_widget, || {
        let tip = tip_rows(ui, brush, min_roundness);
        pen_rows(ui, brush, tolerance_control);
        tip
    });
    RowsOutput { key: spacing_key.or(widget_key).or(tip.key), out_of_range: spacing_alert.or(tip.out_of_range), tip_set }
}

/// The tip widget as the picker's head draws it. It takes the focus when the popup opens, as it does in the head: in
/// the Size field the first Escape would only leave the field. Returns the coalesce key of an edit and which of the
/// angle and the roundness it changed.
fn tip_widget_row(ui: &mut egui::Ui, brush: &mut BrushSettings) -> (Option<String>, TipSet) {
    let words = Env::of(ui).words::<BrushPresetWords>();
    let mut tip = TipAngle::new(f64::from(brush.angle), f64::from(brush.roundness));
    let shown = tip;
    let out = TipEllipse::new(words.tip.clone(), Bind::bound(&mut tip)).tooltip(words.tip_tooltip.clone()).least_roundness(0.0).default_stop().show(ui);
    if tip == shown {
        return (None, TipSet::default());
    }
    let (angle, roundness) = (tip.degrees as f32, tip.roundness as f32);
    let set = TipSet { angle: angle != brush.angle, roundness: roundness != brush.roundness };
    (brush.angle, brush.roundness) = (angle, roundness);
    (out.events.iter().find_map(|e| crate::history_keys::coalesce("brush", e)), set)
}

/// The compact picker's numeric fields edit the same brush as its tip widget.
fn tip_rows(ui: &mut egui::Ui, brush: &mut BrushSettings, min_roundness: f64) -> RowsOutput {
    let angle = crate::tools::option_cells::number(tl!("Angle"), Bind::bound(&mut brush.angle), -180.0..=180.0).whole().unit("°").show(ui);
    let mut roundness = brush.roundness * 100.0;
    let shown = roundness;
    let round =
        crate::tools::option_cells::number(tl!("Roundness"), Bind::bound(&mut roundness), min_roundness..=100.0).whole().unit_kind(UnitKind::Percent).show(ui);
    if roundness != shown {
        brush.roundness = (roundness / 100.0).clamp(min_roundness as f32 / 100.0, 1.0);
    }
    let key = [&angle, &round].into_iter().flat_map(|cell| cell.events.iter()).find_map(|e| crate::history_keys::coalesce("brush", e));
    RowsOutput { key, out_of_range: angle.out_of_range.or(round.out_of_range), tip_set: TipSet::default() }
}

/// The Spacing slider (1 to 1000 %, whole percents). Returns the coalesce key of an edit and the alert
/// of a value typed out of range.
fn spacing_row(ui: &mut egui::Ui, brush: &mut BrushSettings) -> (Option<String>, Option<RangeAlert>) {
    let mut key = None;
    let mut spacing = (f64::from(brush.spacing) * 100.0).round();
    let shown = spacing;
    let out = SliderField::new(tl!("Spacing"), Bind::bound(&mut spacing), 1.0..=1000.0).step(1.0).unit_kind(UnitKind::Percent).show(ui);
    if spacing != shown {
        brush.spacing = (spacing / 100.0).clamp(0.01, 10.0) as _;
        key = out.events.iter().find_map(|e| crate::history_keys::coalesce("brush", e));
    }
    (key, out.out_of_range)
}

/// A pen select set to `control` with its caption drawn at its left (#27164): the entry the user picked, if any.
fn pen_select(ui: &mut egui::Ui, caption: &str, control: &str, entries: &[Entry<String>]) -> Option<String> {
    Field::new(caption.to_owned())
        .side(SideLabel::new())
        .sizing(Sizing::Content)
        .show(ui, |ui, _| Select::new(caption.to_owned(), Bind::given(control.to_string()), entries).show(ui).events.committed().cloned())
        .inner
        .flatten()
}

/// The "Size:" and, with a `tolerance_control`, "Tolerance:" pen selects, each with its tablet warning
/// while set to a pen control.
fn pen_rows(ui: &mut egui::Ui, brush: &mut BrushSettings, tolerance_control: Option<&mut String>) {
    let entries = pen_entries();
    let size = Row::new().show(ui, |ui, _| {
        let control = size_control(brush);
        let picked = pen_select(ui, tl!("Size:"), control, &entries);
        if warns(control) {
            warning(ui);
        }
        picked
    });
    if let Some(Some(control)) = size.inner {
        set_size_control(brush, &control);
    }
    let Some(tolerance_control) = tolerance_control else { return };
    Row::new().show(ui, |ui, _| {
        let picked = pen_select(ui, tl!("Tolerance:"), tolerance_control, &entries);
        if warns(tolerance_control) {
            warning(ui);
        }
        if let Some(control) = picked {
            *tolerance_control = control;
        }
    });
}

#[cfg(test)]
#[path = "bg_eraser_popup_warning_tests.rs"]
mod warning_tests;

#[cfg(test)]
#[path = "../background_eraser_popup_angle_roundness_tests.rs"]
mod angle_roundness_tests;

#[cfg(test)]
#[path = "compact_popup_pen_labels_tests.rs"]
mod compact_popup_pen_labels_tests;
