//! The options bar's number cell and hint, shared by every PhotoCraft tool bar: a captioned
//! `NumberField` whose out-of-range commit comes back as a [`RangeAlert`] for the caller to show.

use std::ops::RangeInclusive;
use std::sync::Arc;

use craft::behavior::{DocKey, EditEvent, EditEvents, IconId, Mixed, NumberCodec};
use craft::ui::buttons::{Button, ButtonOutput, IconButton};
use craft::ui::contract::{Bind, FieldLayout, GlyphLabel, LabelKind, Props as _, Show as _, ShowContainer as _, SideLabel, Sizing};
use craft::ui::dialog::Alert;
use craft::ui::display::{Elide, Shade, Text};
use craft::ui::form::Field;
use craft::ui::primitives::IconSpec;
use craft::ui::runtime::env::{Env, Label, UnitKind};
use craft::ui::runtime::focus::{self, FocusTarget};
use craft::ui::text::{NumberField, RangeAlert, TextWords};

use crate::PhotocraftApp;
use crate::state::Tool;

/// A text action in the Options bar; compact mode keeps its label in accessibility and the tooltip.
pub(crate) fn action(ui: &mut egui::Ui, caption: Label, icon: IconId, enabled: bool, compact: bool) -> ButtonOutput {
    if compact {
        IconButton::new(icon).label(caption.clone()).tooltip(caption).enabled(enabled).show(ui)
    } else {
        Button::new(caption).enabled(enabled).show(ui)
    }
}

/// One options-bar number cell over an `f32` option. The bound value changes only when the field
/// commits, so showing a bar never rounds a fraction another tool shares.
pub(crate) struct NumberCell<'a> {
    caption: Label,
    value: Bind<'a, f32>,
    range: RangeInclusive<f64>,
    unit: Option<Label>,
    /// What the cell counts, when typed text may carry that unit's spellings ("30°"). A whole cell
    /// builds its own codec, and the codec's reader is what decides whether a typed unit is read, so
    /// a cell that wants one read back has to name the kind: `unit` alone only draws the symbol.
    unit_kind: Option<UnitKind>,
    whole: bool,
    alert_fractions: bool,
    leading_plus_absolute: bool,
    invalid_entries: bool,
    popup_slider: bool,
    tooltip: Option<Label>,
    enabled: bool,
    icon: Option<IconSpec<'static>>,
    /// The field's document key: it selects the whole value when it takes focus; `true` asks for the focus.
    take_focus: Option<(DocKey, bool)>,
    /// The tool whose own option this is ([`NumberCell::own_of`]).
    own_of: Option<(&'static str, Tool)>,
}

/// A number cell named `caption` over `value`, held to `range`.
pub(crate) fn number<'a>(caption: impl Into<Label>, value: Bind<'a, f32>, range: RangeInclusive<f64>) -> NumberCell<'a> {
    NumberCell {
        caption: caption.into(),
        value,
        range,
        unit: None,
        unit_kind: None,
        whole: false,
        alert_fractions: false,
        leading_plus_absolute: false,
        invalid_entries: false,
        popup_slider: false,
        tooltip: None,
        enabled: true,
        icon: None,
        take_focus: None,
        own_of: None,
    }
}

impl<'a> NumberCell<'a> {
    /// Reads a leading plus as an absolute sign for a measured options field.
    pub(crate) fn leading_plus_absolute(mut self) -> Self {
        self.leading_plus_absolute = true;
        self
    }

    /// A unit shown after the number.
    #[must_use]
    pub(crate) fn unit(mut self, unit: impl Into<Label>) -> Self {
        self.unit = Some(unit.into());
        self
    }

    /// What the cell counts, so typed text may carry the unit's spellings in the user's language
    /// ("30°"). Without it a typed unit is not a number and the commit is refused.
    #[must_use]
    pub(crate) fn unit_kind(mut self, kind: UnitKind) -> Self {
        self.unit_kind = Some(kind);
        self
    }

    /// The cell holds whole numbers and shows no decimals.
    #[must_use]
    pub(crate) fn whole(mut self) -> Self {
        self.whole = true;
        self
    }

    /// The cell holds whole numbers, and a typed fraction is rounded to the closest one after it
    /// commits and reported in [`NumberCellOutput::rounded`] for the caller's alert.
    #[must_use]
    pub(crate) fn whole_alerting_fractions(mut self) -> Self {
        self.whole = true;
        self.alert_fractions = true;
        self
    }

    /// Text that is no number is reported in [`NumberCellOutput::invalid_entry`] for the caller's alert, when Enter
    /// commits it or the focus leaves it. Without this the field takes its value back silently.
    #[must_use]
    pub(crate) fn invalid_entries(mut self) -> Self {
        self.invalid_entries = true;
        self
    }

    /// A chevron after the field opens a slider over the same range.
    #[must_use]
    pub(crate) fn popup_slider(mut self) -> Self {
        self.popup_slider = true;
        self
    }

    /// The field's tooltip.
    #[must_use]
    pub(crate) fn tooltip(mut self, tooltip: impl Into<Label>) -> Self {
        self.tooltip = Some(tooltip.into());
        self
    }

    /// Greys the cell when `enabled` is false.
    #[must_use]
    pub(crate) fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    /// An icon side label in place of the caption; the field keeps the caption as its accessible name.
    #[must_use]
    pub(crate) fn icon(mut self, icon: impl Into<IconSpec<'static>>) -> Self {
        self.icon = Some(icon.into());
        self
    }

    /// The field, found by `key`, selects its whole value when it takes focus, and with `now` it asks
    /// for the keyboard focus, as a key that jumps to the field does ([`NumberCellOutput::focused`]
    /// says when a pass took the request).
    #[must_use]
    pub(crate) fn take_focus(mut self, key: DocKey, now: bool) -> Self {
        self.take_focus = Some((key, now));
        self
    }

    /// The option `name` is `tool`'s own, while the same bar shows another tool's under the same caption:
    /// text typed for one tool is then never committed to the next one's option.
    #[must_use]
    pub(crate) fn own_of(mut self, name: &'static str, tool: Tool) -> Self {
        self.own_of = Some((name, tool));
        self
    }

    /// Shows the cell. Returns the pass's edit events, which a caller keys its history step by
    /// (`history_keys::coalesce`), and the alert of a typed value that was clamped to the range.
    pub(crate) fn show(self, ui: &mut egui::Ui) -> NumberCellOutput {
        let Self {
            caption,
            mut value,
            range,
            unit,
            unit_kind,
            whole,
            alert_fractions,
            leading_plus_absolute,
            invalid_entries,
            popup_slider,
            tooltip,
            enabled,
            icon,
            take_focus,
            own_of,
        } = self;
        let mut side = SideLabel::new().scrub(true);
        if let Some(icon) = icon {
            // An inside label draws a glyph and nothing else: `SideLabel::icon` decorates a text
            // leaf, which `FieldLayout::Inside` never shows, so the field would reserve no slot and
            // paint nothing (#18226).
            side = side.kind(LabelKind::Glyph(GlyphLabel::icon(icon))).layout(FieldLayout::Inside);
        }
        let mut out = NumberCellOutput { events: EditEvents::default(), out_of_range: None, invalid_entry: false, rounded: false, focused: false };
        let mut cell = Field::new(caption.clone()).enabled(enabled).side(side).sizing(Sizing::Content);
        if let Some(own) = own_of {
            cell = cell.id_salt(own);
        }
        cell.show(ui, |ui, _| {
            let mut field = NumberField::named(caption.clone(), value.reborrowed())
                .range(range.clone())
                .leading_plus_absolute(leading_plus_absolute)
                // An options bar's field: only the label or icon scrubs, a drag on the field selects (#16814).
                .label_scrub_only()
                // An options bar's arrow keys: a step from the value as it is, Shift ten, no Alt, Ctrl or Page steps (#16807).
                .bar_steps();
            if whole {
                let codec = NumberCodec::new(Env::of(ui).units().reader(unit_kind), 0);
                field = field.step(1.0).codec(codec);
                // A cell that alerts on fractions commits the fraction as typed, so it can tell one
                // was typed; it rounds the value below.
                if !alert_fractions {
                    field = field.commit_decimals(0);
                }
            }
            if invalid_entries {
                field = field.invalid_entries();
            }
            if let Some(unit) = unit.clone() {
                field = field.unit(unit);
            } else if let Some(kind) = unit_kind {
                // A kind without a drawn symbol shows the kind's own unit, as the Healing Brush's Roundness does.
                field = field.unit_kind(kind);
            }
            if popup_slider {
                field = field.popup_slider(range.clone());
            }
            if let Some(tooltip) = tooltip.clone() {
                field = field.tooltip(tooltip);
            }
            if let Some((key, _)) = take_focus {
                field = field.select_on_focus().doc_key(key);
            }
            let shown = field.show(ui);
            // A measuring run moves no focus: the caller keeps asking until a run takes it.
            let focused = matches!(take_focus, Some((key, true)) if focus::request(ui.ctx(), FocusTarget::Doc(key)));
            out = NumberCellOutput {
                invalid_entry: invalid_entries && shown.invalid_entry.is_some(),
                events: shown.edit.events,
                out_of_range: shown.out_of_range,
                rounded: false,
                focused,
            };
        });
        if alert_fractions && out.events.committed().is_some_and(|v| v.is_finite() && v.fract() != 0.0) {
            if let Some(&typed) = value.value() {
                let rounded = typed.round().clamp(*range.start() as f32, *range.end() as f32);
                let _ = value.reborrow().apply(&EditEvent::set(Mixed::Same(typed), rounded, Arc::from(""), None));
            }
            out.rounded = true;
        }
        out
    }
}

/// What a [`NumberCell`] reported this pass.
pub(crate) struct NumberCellOutput {
    /// The field's edit events: a scrub or arrow run is one gesture, a typed commit a `Set`.
    pub events: EditEvents<f32>,
    /// A typed value that was clamped to the range, in the pass it committed.
    pub out_of_range: Option<RangeAlert>,
    /// The field let go of text that is no number and shows its last valid value again, in that pass
    /// (only for a cell built with [`NumberCell::invalid_entries`]).
    pub invalid_entry: bool,
    /// A typed fraction was rounded to a whole number, in the pass it committed (only for a cell
    /// built with [`NumberCell::whole_alerting_fractions`]).
    pub rounded: bool,
    /// The focus asked for with [`NumberCell::take_focus`] moved to the field in this pass.
    pub focused: bool,
}

/// Opens the out-of-range alert for `alert`; `ui` supplies the env that words its range. One alert
/// is open per message (the helper's rule).
pub(crate) fn range_alert(app: &mut PhotocraftApp, ui: &egui::Ui, alert: &RangeAlert) {
    let _ = crate::dialogs::alerts::show(app, Alert::range(tl!("PhotoCraft"), alert, &Env::of(ui)));
}

/// Opens the invalid-entry alert for `alert` (#19767): a strict field took text with the region's
/// other decimal mark and kept the number in front of it. "Invalid numeric entry. A number between
/// {low} and {high} is required. Restored last valid value.", the range worded as [`range_alert`]
/// words it, in the field's current unit.
pub(crate) fn invalid_entry_alert(app: &mut PhotocraftApp, ui: &egui::Ui, alert: &RangeAlert) {
    let _ = crate::dialogs::alerts::show(app, Alert::restored(tl!("PhotoCraft"), alert, &Env::of(ui)));
}

/// Opens the range alert for a field whose committed text held no number: the reference keeps the
/// value but still states the range, as it does for a number it had to clamp. `range` is the
/// field's range and `unit` its painted unit.
pub(crate) fn blank_range_alert(app: &mut PhotocraftApp, ui: &egui::Ui, range: RangeInclusive<f64>, unit: &str) {
    let env = Env::of(ui);
    let words = env.words::<TextWords>();
    let units = env.units();
    let end = |number: f64| words.range_end.fill(&[("n", units.number(number, 0..=0).as_str()), ("unit", unit)]);
    let message = words.range_integer.fill(&[("low", end(*range.start()).as_str()), ("high", end(*range.end()).as_str())]);
    crate::dialogs::alerts::alert(app, message.as_str());
}

/// A faint one-line hint after a bar's members.
pub(crate) fn hint(ui: &mut egui::Ui, text: impl Into<Label>) {
    Text::new(text).shade(Shade::Faint).elide(Elide::End).show(ui);
}
