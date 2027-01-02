//! Image › Adjustments › Shadows/Highlights: the reference application's dialog layout (#26567).
//!
//! The compact form shows two rows, Shadows and Highlights (the amounts), over a Show more options check box. The
//! expanded form shows three groups split by rules, with no headings: Shadows / Tone / Radius, Highlights / Tone /
//! Radius, then Color / Midtone / Black clip / White clip, with the check box under them. The box's state is kept
//! between openings, whether the dialog closed with OK or Cancel.
//!
//! Amounts and tones are whole percents, radii whole pixels on a non-linear slider (30 px about a sixth of the way
//! along, 2500 px at the end), and Color and Midtone whole numbers written with a leading `+` when positive. The
//! rows the compact form hides keep their values, and OK applies all ten.
//!
//! A scripted Color, Midtone or clip can lie past its row's range (#26563). Editing a smart filter, playing a step
//! with its dialog on and Record Again show the closest value the row takes and keep the recorded one aside
//! ([`hold_recorded`]): the preview and OK send it until the row's value changes or Reset puts another in its place.
//! Save… writes what the rows show, as an .SHH file holds only their ranges.
//!
//! It stays the command's schema dialog (`filter_dialog::open`): only its rows differ. The clip rows keep the schema's
//! format apart from their labels.

use craft::ui::choice::Checkbox;
use craft::ui::contract::{Bind, Props as _, Show as _};
use craft::ui::dialog::Alert;
use craft::ui::form::{SliderField, SliderFieldLayout};
use craft::ui::patterns::form_dialogs::{DialogFields, FieldValue, HostedParamDialog, Param, ParamKind};
use craft::ui::runtime::env::{Env, Label, UnitKind};
use craft::ui::runtime::memory::{self, SaveKey};
use craft::ui::text::RangeAlert;
use craft::ui::value_drag::SliderScale;
use serde_json::{Map, Value};

use crate::PhotocraftApp;

pub(crate) const COMMAND: &str = "image.adjustments.shadowsHighlights";

/// The dialog-only field of the Show more options box; `filter_dialog::params_of` drops `__` keys from the command.
pub(crate) const SHOW_MORE: &str = "__showMore";

/// Where the Show more options state is kept between openings.
const SHOW_MORE_MEMORY: SaveKey = SaveKey::new("photocraft.shadowsHighlights.showMore");

/// The Radius sliders' track: the value grows with the position to this power, so 30 px of 2500 lies near 17 % of the
/// track and the small radii take its first part.
pub(crate) const RADIUS_SCALE: SliderScale = SliderScale::Power(2.5);

const COLOR: &str = "color";
const MIDTONE: &str = "midtone";

/// The ends of the Color and Midtone range, as the command's schema has them.
const SIGNED: (f64, f64) = (-100.0, 100.0);

/// The ends of the Black clip and White clip range, as the command's schema has them.
const CLIP: (f64, f64) = (0.0, 50.0);

/// The rows whose recorded value can lie past their range: the row's key, the dialog-only field that holds such a
/// value aside (`filter_dialog::params_of` drops `__` keys from the command) and the range.
const RECORDED: [(&str, &str, (f64, f64)); 4] = [
    (COLOR, "__recordedColor", SIGNED),
    (MIDTONE, "__recordedMidtone", SIGNED),
    ("blackClip", "__recordedBlackClip", CLIP),
    ("whiteClip", "__recordedWhiteClip", CLIP),
];

/// The dialog's rows, made from the schema's `spec` rows: in the reference's order and groups, with its labels and units,
/// and the rows past the compact form shown only while Show more options is checked. A schema row this layout does not
/// know is kept at the end.
pub(crate) fn rows(mut spec: Vec<Param>) -> Vec<Param> {
    let mut row = |key: &str, label: Label| take(&mut spec, key).map(|p| shaped(p, label));
    let shadows = row("shadowAmount", Label::from(tl!("Shadows")));
    let shadow_tone = row("shadowTone", Label::from(tl!("Tone"))).map(more);
    let shadow_radius = row("shadowRadius", Label::from(tl!("Radius"))).map(more);
    let highlights = row("highlightAmount", Label::from(tl!("Highlights")));
    let highlight_tone = row("highlightTone", Label::from(tl!("Tone"))).map(more);
    let highlight_radius = row("highlightRadius", Label::from(tl!("Radius"))).map(more);
    let color = row(COLOR, Label::from(tl!("Color"))).map(more).map(drops_recorded);
    let midtone = row(MIDTONE, Label::from(tl!("Midtone"))).map(more).map(drops_recorded);
    let black_clip = row("blackClip", Label::from(tl!("Black clip"))).map(more).map(drops_recorded);
    let white_clip = row("whiteClip", Label::from(tl!("White clip"))).map(more).map(drops_recorded);

    let mut out = Vec::new();
    out.extend([shadows, shadow_tone, shadow_radius].into_iter().flatten());
    // A hidden head hides its section's rows, so each rule heads an empty section of its own and the rows after it
    // stand in an untitled section that both forms show.
    out.push(Param::separator("__shadowsHighlightsRule1").visible_when(SHOW_MORE, true));
    out.push(Param::section_end("__shadowsHighlightsHighlights"));
    out.extend([highlights, highlight_tone, highlight_radius].into_iter().flatten());
    out.push(Param::separator("__shadowsHighlightsRule2").visible_when(SHOW_MORE, true));
    out.push(Param::section_end("__shadowsHighlightsAdjustments"));
    out.extend([color, midtone, black_clip, white_clip].into_iter().flatten());
    out.extend(spec.into_iter().map(more));
    out.push(show_more_row());
    out
}

/// The values the dialog opens with besides the command's defaults: Show more options as it was last left.
pub(crate) fn open_values(ctx: &egui::Context, fields: &mut DialogFields) {
    fields.set(SHOW_MORE, memory::saved_value::<bool>(ctx, &SHOW_MORE_MEMORY));
}

/// Removes the row with `key` from `rows`.
fn take(rows: &mut Vec<Param>, key: &str) -> Option<Param> {
    let at = rows.iter().position(|p| p.key == key)?;
    Some(rows.remove(at))
}

/// A row whose change, by the user or automation, drops the recorded value held aside for it.
fn drops_recorded(p: Param) -> Param {
    match RECORDED.iter().find(|(row, ..)| *row == p.key) {
        Some((_, held, _)) => p.resets([*held]),
        None => p,
    }
}

/// The fields that keep the `recorded` values their rows cannot show: for each, the row at the closest value it takes
/// and the recorded one held aside. A value a row can show, or one that is no number, needs none.
pub(crate) fn hold_recorded<'a>(recorded: impl IntoIterator<Item = (&'a str, &'a Value)>) -> Vec<(&'static str, FieldValue)> {
    recorded
        .into_iter()
        .filter_map(|(key, value)| {
            let (row, held, (min, max)) = RECORDED.into_iter().find(|(row, ..)| *row == key)?;
            let number = value.as_f64().filter(|v| !(min..=max).contains(v))?;
            Some([(row, FieldValue::Number(number.clamp(min, max))), (held, FieldValue::Json(value.clone()))])
        })
        .flatten()
        .collect()
}

/// Puts into the command's params `map` each recorded value whose row still shows what [`hold_recorded`] set it to. A
/// row that shows another value, as after Reset, sends its own.
pub(crate) fn send_recorded(command: &str, map: &mut Map<String, Value>) {
    if command != COMMAND {
        return;
    }
    for (row, held, (min, max)) in RECORDED {
        let Some(value) = map.get(held) else { continue };
        let Some(number) = value.as_f64() else { continue };
        if map.get(row).and_then(Value::as_f64) == Some(number.clamp(min, max)) {
            let value = value.clone();
            map.insert(row.into(), value);
        }
    }
}

/// The dialog-only fields that hold recorded values aside.
pub(crate) fn recorded_fields() -> impl Iterator<Item = &'static str> {
    RECORDED.into_iter().map(|(_, held, _)| held)
}

/// A row shown only in the expanded form.
fn more(p: Param) -> Param {
    p.visible_when(SHOW_MORE, true)
}

/// `p` with the reference's `label`, unit and whole-number format.
fn shaped(mut p: Param, label: Label) -> Param {
    match p.key.as_str() {
        "shadowAmount" | "highlightAmount" | "shadowTone" | "highlightTone" => {
            p.label = label;
            p.unit(UnitKind::Percent).decimals(0)
        }
        "shadowRadius" | "highlightRadius" => {
            if let ParamKind::Range { scale, .. } = &mut p.kind {
                *scale = RADIUS_SCALE;
            }
            p.label = label;
            p.unit(UnitKind::Pixels).decimals(0)
        }
        COLOR | MIDTONE => match p.kind {
            // Only the range the signed row's set-time rule checks; another range keeps the schema's row.
            ParamKind::Range { min, max, default, .. } if (min, max) == SIGNED => signed_row(if p.key == COLOR { COLOR } else { MIDTONE }, label, default),
            _ => {
                p.label = label;
                p
            }
        },
        _ => {
            p.label = label;
            p
        }
    }
}

/// A whole-number slider row over [`SIGNED`] whose field writes a positive value with its sign (`+20`). A typed fraction
/// rounds to the nearest whole number; a typed value past the range takes the closest end and raises the range alert
/// once the field is left, as the schema's slider rows do. It spans the form with its own caption over the slider. A
/// value set from outside the row (automation) goes through [`set_signed`].
fn signed_row(key: &'static str, label: Label, default: f64) -> Param {
    let caption = label.clone();
    let (min, max) = SIGNED;
    Param::custom(key, label, move |ui, fields, cx| {
        let value = fields.number(key).filter(|v| v.is_finite()).unwrap_or(default).round().clamp(min, max);
        let shown = SliderField::new(caption.clone(), Bind::given(value).reset(default), min..=max)
            .layout(SliderFieldLayout::Stacked)
            .step(1.0)
            .explicit_plus()
            .show(ui);
        // The dialog's own undo steps, and OK and Enter held while the text does not parse or was just clamped, as
        // for a schema slider row.
        cx.gesture(&shown.edit.events);
        cx.unparsed(shown.edit.unparsed || shown.out_of_range.is_some());
        if let Some(alert) = shown.out_of_range.clone() {
            ui.ctx().data_mut(|d| d.insert_temp(alert_id(), Some((alert, Env::of(ui)))));
        }
        if let Some(v) = shown.edit.value().copied().filter(|v| v.is_finite()) {
            fields.set(key, v.round().clamp(min, max));
        }
        shown.edit.response
    })
    .opens_with(FieldValue::Number(default))
    .on_set(set_signed)
    .full_width()
}

/// The set-time rule of a [`signed_row`]: a finite number inside [`SIGNED`], kept as a whole number; anything else is
/// refused, as the schema's slider row refuses it.
fn set_signed(fields: &mut DialogFields, key: &str, value: serde_json::Value) -> Result<(), String> {
    let (min, max) = SIGNED;
    let number = value.as_f64().filter(|v| v.is_finite() && (min..=max).contains(v));
    let number = number.ok_or_else(|| format!("field `{key}` takes a number from {min} to {max}, got {value}"))?;
    fields.set(key, number.round());
    Ok(())
}

/// Where a signed row leaves its range alert for [`show_alert`].
fn alert_id() -> egui::Id {
    egui::Id::unique("pc-shadows-highlights-range-alert")
}

/// Opens the range alert of a Color or Midtone value typed past its range, titled as the dialog's other range alerts
/// and worded for whole numbers.
pub(crate) fn show_alert(app: &mut PhotocraftApp, ctx: &egui::Context) {
    let Some((mut alert, env)) = ctx.data_mut(|d| d.remove_temp::<Option<(RangeAlert, Env)>>(alert_id())).flatten() else { return };
    alert.whole = true;
    alert.decimals = 0..=0;
    let _ = crate::dialogs::alerts::show(app, Alert::range(tl!("PhotoCraft"), &alert, &env));
}

/// Keeps the box's state when `dialog` closes by OK or Cancel, whatever way it came to show it. A value set by
/// automation or Reset changes only the dialog's fields, and the dialog may close before another frame draws the box.
pub(crate) fn remember_on_close(dialog: HostedParamDialog) -> HostedParamDialog {
    dialog.on_close_values(|ctx, fields, _| {
        if let Some(on) = fields.bool(SHOW_MORE)
            && memory::saved_value::<bool>(ctx, &SHOW_MORE_MEMORY) != on
        {
            memory::set_saved_value(ctx, &SHOW_MORE_MEMORY, on);
        }
    })
}

/// Whether the recorded `values` of a step hold a row the compact form hides.
pub(crate) fn carries_hidden_rows(values: &serde_json::Value) -> bool {
    let Some(object) = values.as_object() else { return false };
    ["shadowTone", "shadowRadius", "highlightTone", "highlightRadius", COLOR, MIDTONE, "blackClip", "whiteClip"].iter().any(|key| object.contains_key(*key))
}

/// Rounds and clamps the Color and Midtone `fields` to whole numbers in [`SIGNED`], as their rows show them: values
/// laid straight into the fields (a smart filter's recorded ones) are not edited through the row, so nothing else
/// rounds them. A value that is not a finite number is left as it is.
pub(crate) fn whole_signed(fields: &mut DialogFields) {
    let (min, max) = SIGNED;
    for key in [COLOR, MIDTONE] {
        if let Some(v) = fields.number(key).filter(|v| v.is_finite()) {
            let whole = v.round().clamp(min, max);
            if whole != v {
                fields.set(key, whole);
            }
        }
    }
}

/// Copies the Color and Midtone values of `from` into `into`, whole as their rows show them. A value that is missing,
/// not a finite number or outside [`SIGNED`] is not copied.
pub(crate) fn copy_signed(from: &DialogFields, into: &mut DialogFields) {
    let (min, max) = SIGNED;
    for key in [COLOR, MIDTONE] {
        if let Some(v) = from.number(key).filter(|v| v.is_finite() && (min..=max).contains(v)) {
            into.set(key, v.round());
        }
    }
}

/// The Show more options check box, from the form's start. The state the box shows is kept as it is drawn, however it
/// came to show it (a click, a value set by automation, Reset or the dialog's undo), and again when the dialog closes
/// ([`remember_on_close`]), so the next opening shows the same form whether this one ends with OK or Cancel.
fn show_more_row() -> Param {
    Param::custom(SHOW_MORE, Label::Empty, |ui, fields, _| {
        let mut on = fields.bool(SHOW_MORE).unwrap_or(false);
        let shown = Checkbox::new(Bind::given(on)).label(tl!("Show more options").to_string()).show(ui);
        if let Some(&now) = shown.events.value()
            && now != on
        {
            fields.set(SHOW_MORE, now);
            on = now;
        }
        if memory::saved_value::<bool>(ui.ctx(), &SHOW_MORE_MEMORY) != on {
            memory::set_saved_value(ui.ctx(), &SHOW_MORE_MEMORY, on);
        }
        shown.response
    })
    .opens_with(FieldValue::Bool(false))
    .on_set(set_show_more)
    .full_width()
}

/// The box's set-time rule: `true` or `false`, kept as the typed value the hidden rows' `visible_when` compares with.
fn set_show_more(fields: &mut DialogFields, key: &str, value: serde_json::Value) -> Result<(), String> {
    let on = value.as_bool().ok_or_else(|| format!("field `{key}` takes true or false, got {value}"))?;
    fields.set(SHOW_MORE, on);
    Ok(())
}

#[cfg(test)]
#[path = "shadows_highlights_dialog_layout_tests.rs"]
mod layout_tests;
