//! Image › Adjustments › Match Color's Luminance, Color Intensity and Fade (#25778): whole numbers in a field over a
//! slider, read as the reference application reads them. The decimal mark is dropped (`12.7` is 127) and letters are
//! ignored; a typed value past the range becomes the closest end and, once the field is left, raises the range alert
//! titled "Match Color". A slider drag, an arrow key, the wheel or an accessibility set-value is not typed text: it
//! moves by whole numbers and never alerts.

use craft::behavior::NumberCodec;
use craft::ui::contract::{Bind, Show as _};
use craft::ui::dialog::{Alert, DialogId};
use craft::ui::form::SliderField;
use craft::ui::patterns::form_dialogs::{DialogFields, Param, ParamKind};
use craft::ui::runtime::env::{Env, Label};
use craft::ui::text::RangeAlert;

use crate::PhotocraftApp;

pub(crate) const COMMAND: &str = "image.adjustments.matchColor";

/// Typed text as the reference application reads it: only the digits count, so `12.7` is 127 and `4a2` is 42. A
/// leading minus is kept, so a negative number still lands on the low end. `None` when no digit was typed.
pub(crate) fn read_typed(text: &str) -> Option<f64> {
    let text = text.trim();
    let digits: String = text.chars().filter(char::is_ascii_digit).collect();
    let value = digits.parse::<f64>().ok().filter(|v| v.is_finite())?;
    Some(if text.starts_with('-') { -value } else { value })
}

/// The three rows and their ranges, as the command's schema gives them.
const AMOUNTS: [(&str, f64, f64); 3] = [("luminance", 1.0, 200.0), ("intensity", 1.0, 200.0), ("fade", 0.0, 100.0)];

/// Keeps the three amounts of a confirmed Match Color for the next opening: their rows are custom ones, which the
/// framework's memory does not save, so they go into the dialog's saved values beside the options it does, as Edit ›
/// Fade's Opacity does.
pub(crate) fn remember(ctx: &egui::Context, fields: &DialogFields) {
    use craft::ui::runtime::memory::{SaveKey, saved_value, set_saved_value};
    let key = SaveKey::named(super::params::memory_scope(COMMAND));
    let mut saved = saved_value::<Option<DialogFields>>(ctx, &key).unwrap_or_default();
    let mut changed = false;
    for (name, min, max) in AMOUNTS {
        if let Some(v) = fields.number(name).filter(|v| v.is_finite()) {
            saved.set(name, v.round().clamp(min, max));
            changed = true;
        }
    }
    if changed {
        set_saved_value::<Option<DialogFields>>(ctx, &key, Some(saved));
    }
}

/// Sets the three amounts of the last confirmed Match Color in `fields`, each clamped and rounded to its row's range.
pub(crate) fn restore(ctx: &egui::Context, fields: &mut DialogFields) {
    use craft::ui::runtime::memory::{MemoryStage, SaveKey};
    let key = SaveKey::named(super::params::memory_scope(COMMAND));
    let Some(saved) = MemoryStage::peek_saved::<Option<DialogFields>>(ctx, &key) else { return };
    for (name, min, max) in AMOUNTS {
        if let Some(v) = saved.number(name).filter(|v| v.is_finite()) {
            fields.set(name, v.round().clamp(min, max));
        }
    }
}

/// An amount set from outside the row (`ui.dialog.set`, Load…), held to its row's range as the schema's range row held
/// it: a number past the range, or one that is no number, is refused and the amount stays. A number in range is kept
/// as the whole number the row shows, so OK sends what a later pass would show.
fn set_amount(fields: &mut DialogFields, key: &str, value: serde_json::Value) -> Result<(), String> {
    let &(_, min, max) = AMOUNTS.iter().find(|(name, ..)| *name == key).ok_or_else(|| format!("{key} is not a Match Color amount"))?;
    let amount = value
        .as_f64()
        .filter(|v| v.is_finite() && (min..=max).contains(v))
        .ok_or_else(|| format!("{key} must be a number from {min} to {max}, got {value}"))?;
    fields.set(key, amount.round());
    Ok(())
}

/// Match Color's whole-number row in place of the schema's `p`, for Luminance, Color Intensity and Fade only.
pub(crate) fn row(command: &str, p: &Param) -> Option<Param> {
    if command != COMMAND || !matches!(p.key.as_str(), "luminance" | "intensity" | "fade") {
        return None;
    }
    let ParamKind::Range { min, max, default, .. } = p.kind else { return None };
    let label = if p.key == "intensity" { Label::from(tl!("Color Intensity")) } else { p.label.clone() };
    Some(param(p.key.clone(), label, min, max, default))
}

/// The row for `key` (`luminance`, `intensity` or `fade`) labelled `label`, a whole number from `min` to `max` that
/// opens at `default`, in place of the schema's range row.
pub(crate) fn param(key: String, label: Label, min: f64, max: f64, default: f64) -> Param {
    let row_key = key.clone();
    Param::custom(key, label.clone(), move |ui, fields, cx| {
        let value = fields.number(&row_key).filter(|v| v.is_finite()).unwrap_or(default).round().clamp(min, max);
        let codec = NumberCodec::new(Env::of(ui).units().reader(None), 0).parse_with(read_typed);
        let shown = SliderField::new(label.clone(), Bind::given(value).reset(default), min..=max).number_codec(codec).step(1.0).show(ui);
        let row = shown.edit.response.rect;
        let ctx = ui.ctx().clone();
        // The row's focusable field: the number field inside it, as the previous pass found it focused, so the
        // alert raised by the Tab that left it still names it.
        let last_id = egui::Id::unique("pc-match-color-amount-last-focus").with(row_key.as_str());
        let field = ctx.data(|d| d.get_temp::<egui::Id>(last_id));
        // The alert's OK gives the keyboard focus back to the field that was clamped. The dialog hands it back to the
        // row's slider, which the Tab that left the field had moved it to.
        if let Some(now) = ctx.data(|d| d.get_temp::<egui::Id>(focus_now_id()))
            && ctx.read_response(now).is_some_and(|r| row.contains_rect(r.rect))
        {
            ctx.data_mut(|d| d.remove::<egui::Id>(focus_now_id()));
            ctx.memory_mut(|m| m.request_focus(now));
        }
        if let Some(alert) = shown.out_of_range.clone() {
            ctx.data_mut(|d| d.insert_temp(alert_id(), Some((alert, Env::of(ui), field))));
            // The Enter that left the field raises the alert and does not also confirm: the dialog stays open with
            // the closest value, as Edit › Fade's Opacity does (#13815).
            cx.unparsed(true);
        }
        if let Some(focused) = ctx.memory(|m| m.focused())
            && ctx.read_response(focused).is_some_and(|r| row.contains_rect(r.rect))
        {
            ctx.data_mut(|d| d.insert_temp(last_id, focused));
        }
        if let Some(v) = shown.edit.value().copied().filter(|v| v.is_finite()) {
            fields.set(&row_key, v.round().clamp(min, max));
        }
        shown.edit.response
    })
    .opens_with(default)
    .on_set(set_amount)
}

/// Where a Match Color field leaves its range alert for [`show_alert`].
fn alert_id() -> egui::Id {
    egui::Id::unique("pc-match-color-amount-alert")
}

/// The open alert and the field it was raised for, until the alert closes.
fn pending_id() -> egui::Id {
    egui::Id::unique("pc-match-color-amount-refocus")
}

/// The field that takes the focus back on its next pass, once its alert has closed.
fn focus_now_id() -> egui::Id {
    egui::Id::unique("pc-match-color-amount-focus-now")
}

/// Opens a Match Color field's range alert, titled as the dialog: "An integer between 1 and 200 is required. Closest
/// value inserted.", the ends written as plain whole numbers.
/// Once that alert has closed, the field it names takes the focus back on its next pass.
pub(crate) fn show_alert(app: &mut PhotocraftApp, ctx: &egui::Context) {
    if let Some((open, field)) = ctx.data(|d| d.get_temp::<(DialogId, egui::Id)>(pending_id()))
        && !app.framework.dialogs.open_dialogs().iter().any(|d| d.id == open)
    {
        ctx.data_mut(|d| {
            d.remove::<(DialogId, egui::Id)>(pending_id());
            d.insert_temp(focus_now_id(), field);
        });
        ctx.request_repaint();
    }
    let Some((mut alert, env, field)) = ctx.data_mut(|d| d.remove_temp::<Option<(RangeAlert, Env, Option<egui::Id>)>>(alert_id())).flatten() else { return };
    alert.whole = true;
    alert.unit = None;
    alert.unit_kind = None;
    alert.decimals = 0..=0;
    let open = crate::dialogs::alerts::show(app, Alert::range(tl!("Match Color"), &alert, &env));
    // Without a field the alert still shows; there is just none to hand the focus back to.
    if let Some(field) = field {
        ctx.data_mut(|d| d.insert_temp(pending_id(), (open, field)));
    }
}
