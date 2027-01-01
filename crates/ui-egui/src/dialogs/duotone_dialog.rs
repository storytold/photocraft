//! Image › Mode › Duotone…: the Duotone Options dialog's ink rows (#29009).
//!
//! The dialog is the filter one (`filter_dialog`); this module gives it the four ink rows and the gradient bar
//! ([`rows`]), the values it opens with ([`open_values`]), the `inks` it sends ([`command_params`]), the check on OK
//! ([`check`]) and the swatch and curve thumbnail buttons ([`footer`]). Each row keeps its ink under three keys: the
//! colour (absent while nobody chose one; shown white), the name and the curve (`[[gray, ink], …]` in percent, as the
//! command's `inks` takes it). The rows beyond the type are greyed and empty: a row that drops out loses its ink, so
//! it comes back with a straight curve, no colour and no name.

use craft::theme::Srgba;
use craft::ui::choice::{Swatch, SwatchFill, SwatchImage};
use craft::ui::contract::{Bind, Props as _, Show as _};
use craft::ui::dialog::{Alert, DialogId};
use craft::ui::patterns::form_dialogs::{DialogFields, FieldValue, Param, ParamResult};
use craft::ui::runtime::env::Label;
use craft::ui::runtime::memory::{MemoryStage, SaveKey};
use craft::ui::runtime::requests::ColorRequest;
use craft::ui::text::TextField;
use photocraft_color::ColorMode;
use photocraft_doc::adjust::CurvePoint;
use photocraft_doc::{Duotone, DuotoneInk};
use serde_json::{Map, Value, json};

use crate::PhotocraftApp;

pub(crate) const COMMAND: &str = "image.mode.duotone";

/// The most inks a Duotone document has, one row each.
pub(crate) const INKS: usize = 4;

/// The types, by ink count.
const TYPES: [&str; INKS] = ["monotone", "duotone", "tritone", "quadtone"];

/// The gradient bar's row.
const GRADIENT: &str = "inkGradient";

/// The gradient bar's widest, in control heights (`interact_size.y`): about the width of the label column and an ink row.
const GRADIENT_WIDTH: f32 = 16.5;

/// Set on the result when OK keeps the inks the dialog opened with, so the command keeps the document's own (finer
/// colours, the PSD's ink data) instead of the rows' 8-bit copies. Dropped before the command runs.
const KEEP_INKS: &str = "__keepInks";

/// Holds a recorded step's `inks` as the step has them (Record Again, a paused step's dialog): the rows opened with
/// them, so OK sends them, even when they match the inks the dialog would open with, and sends them as they are (not
/// rounded to the rows' tenths of a percent) while the rows are still theirs. Dropped before the command runs.
const RECORDED_INKS: &str = "__duotoneRecordedInks";

/// The id of the document the dialog opened on: OK is refused if another one became active since, so its rows never
/// replace another document's inks.
const OPENED_DOC: &str = "__duotoneDocument";

/// The colour of ink `i` (1-based); absent while nobody chose one.
pub(crate) fn color_key(i: usize) -> String {
    format!("ink{i}Color")
}

/// The name of ink `i`.
pub(crate) fn name_key(i: usize) -> String {
    format!("ink{i}Name")
}

/// The curve of ink `i`: `[[gray, ink], …]` in percent.
pub(crate) fn curve_key(i: usize) -> String {
    format!("ink{i}Curve")
}

/// "Ink 2 Color" and the like: the accessible names of a row's controls, which carry the ink's number.
fn ink_label(template: &str, i: usize) -> String {
    crate::i18n::fmt(template, &[("n", &i.to_string())])
}

/// The straight curve a new ink starts with.
pub(crate) fn straight() -> Vec<[f64; 2]> {
    vec![[0.0, 0.0], [100.0, 100.0]]
}

/// One ink as the dialog shows it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct InkRow {
    /// `None` while nobody chose a colour (the swatch shows white).
    pub color: Option<[f32; 3]>,
    pub name: String,
    /// `[gray, ink]` in percent, by increasing gray.
    pub curve: Vec<[f64; 2]>,
}

impl InkRow {
    /// A row that just became live: no colour, no name, a straight curve.
    #[cfg(test)]
    pub(crate) fn empty() -> Self {
        InkRow { color: None, name: String::new(), curve: straight() }
    }

    pub(crate) fn of(ink: &DuotoneInk) -> Self {
        // In the dialog's tenths of a percent: a stored 0.7 is 69.99999… as f64, and has to land in the 70 field.
        let tenths = |v: f32| (f64::from(v) * 1000.0).round() / 10.0;
        let curve = ink.curve.iter().map(|p| [tenths(p.input), tenths(p.output)]).collect();
        InkRow { color: Some(ink.color), name: ink.name.clone(), curve }
    }

    /// The ink this row prints, as `image.mode.duotone` builds it from the row's `inks` entry: a colour nobody chose is
    /// white, and a curve of fewer than two points is the straight one.
    pub(crate) fn ink(&self) -> DuotoneInk {
        let mut ink = DuotoneInk::new(self.name.clone(), self.color.unwrap_or([1.0; 3]));
        let curve: Vec<CurvePoint> = self.curve.iter().map(|[x, y]| CurvePoint { input: *x as f32 / 100.0, output: *y as f32 / 100.0 }).collect();
        if curve.len() >= 2 && curve.iter().all(|p| p.input.is_finite() && p.output.is_finite()) {
            ink.curve = curve;
        }
        ink
    }

    /// The row's entry in the command's `inks`.
    pub(crate) fn param(&self) -> Value {
        json!({
            "name": self.name,
            "color": crate::color_picker_ui::hex(self.color.unwrap_or([1.0; 3])),
            "curve": self.curve,
        })
    }
}

/// The number of live rows: the type's ink count.
pub(crate) fn live(fields: &DialogFields) -> usize {
    let kind = fields.text("type").unwrap_or("duotone");
    TYPES.iter().position(|t| *t == kind).map_or(2, |i| i + 1)
}

/// A colour as the picker writes it, or as automation sets it (`"#rrggbb"`).
fn color_of(value: &FieldValue) -> Option<[f32; 3]> {
    match value {
        FieldValue::Color(rgb) => Some(*rgb),
        FieldValue::Rgba([r, g, b, _]) => Some([*r, *g, *b]),
        FieldValue::Text(text) => crate::color_picker_ui::parse_hex(text),
        FieldValue::Json(Value::String(text)) => crate::color_picker_ui::parse_hex(text),
        // As a read of the fields gives a colour the picker wrote: `[r, g, b]` in 0–1.
        FieldValue::Json(Value::Array(parts)) if parts.len() == 3 => {
            let part = |i: usize| parts[i].as_f64().filter(|v| (0.0..=1.0).contains(v)).map(|v| v as f32);
            Some([part(0)?, part(1)?, part(2)?])
        }
        _ => None,
    }
}

fn text_of(value: &FieldValue) -> Option<String> {
    match value {
        FieldValue::Text(text) => Some(text.clone()),
        FieldValue::Json(Value::String(text)) => Some(text.clone()),
        _ => None,
    }
}

/// A curve as the dialog keeps it, or as automation sets it: `[[gray, ink], …]` in percent, finite, by gray.
pub(crate) fn curve_of(value: &Value) -> Option<Vec<[f64; 2]>> {
    let mut points: Vec<[f64; 2]> =
        value.as_array()?.iter().filter_map(|p| Some([p.get(0)?.as_f64()?, p.get(1)?.as_f64()?])).filter(|[x, y]| x.is_finite() && y.is_finite()).collect();
    points.sort_by(|a, b| a[0].total_cmp(&b[0]));
    Some(points)
}

/// Ink `i` (1-based) as the dialog holds it.
pub(crate) fn row(fields: &DialogFields, i: usize) -> InkRow {
    // Kept as JSON, or as automation's untagged read of it (a list of points).
    let curve = fields.get(&curve_key(i)).and_then(|value| serde_json::to_value(value).ok()).and_then(|value| curve_of(&value)).unwrap_or_else(straight);
    InkRow { color: fields.get(&color_key(i)).and_then(color_of), name: fields.get(&name_key(i)).and_then(text_of).unwrap_or_default(), curve }
}

/// Puts `ink` in row `i`.
pub(crate) fn set_row(fields: &mut DialogFields, i: usize, ink: &InkRow) {
    match ink.color {
        Some(rgb) => fields.set(color_key(i), FieldValue::Color(rgb)),
        None => {
            fields.remove(&color_key(i));
        }
    }
    fields.set(name_key(i), FieldValue::Text(ink.name.clone()));
    fields.set(curve_key(i), FieldValue::Json(json!(ink.curve)));
}

/// Empties row `i`: it shows no colour, no name and a straight curve.
pub(crate) fn clear_row(fields: &mut DialogFields, i: usize) {
    for key in [color_key(i), name_key(i), curve_key(i), crate::color_picker_ui::ink_field(&color_key(i))] {
        fields.remove(&key);
    }
}

/// Every key the rows keep an ink under, for all four rows.
pub(crate) fn row_keys() -> Vec<String> {
    (1..=INKS).flat_map(|i| [color_key(i), name_key(i), curve_key(i), crate::color_picker_ui::ink_field(&color_key(i))]).collect()
}

/// The live rows' inks, as the gradient bar and the canvas mix them.
pub(crate) fn shown(fields: &DialogFields) -> Duotone {
    Duotone { inks: (1..=live(fields)).map(|i| row(fields, i).ink()).collect(), psd_raw: None }
}

/// The gradient bar's colours from paper (left) to full ink (right), `steps` of them, through [`Duotone::render`].
pub(crate) fn gradient(fields: &DialogFields, steps: usize) -> Vec<[f32; 3]> {
    let duotone = shown(fields);
    let last = steps.saturating_sub(1).max(1) as f32;
    (0..steps).map(|k| duotone.render(1.0 - k as f32 / last)).collect()
}

/// The inks a Duotone document holds, when the active document is one.
fn own_inks(app: &PhotocraftApp) -> Option<Vec<DuotoneInk>> {
    let doc = &app.session.active()?.doc;
    doc.duotone.as_ref().filter(|_| doc.mode == ColorMode::Duotone).map(|d| d.inks.clone())
}

/// The inks OK would leave unchanged, one per row: a Duotone document's own, then the built-in ones the command adds
/// for a larger type; on another document the built-in ones.
fn opening_inks(app: &PhotocraftApp) -> Vec<DuotoneInk> {
    let mut inks = own_inks(app).unwrap_or_default();
    inks.extend(photocraft_engine::mode_cmds::default_inks(INKS).into_iter().skip(inks.len()));
    inks
}

/// The values the rows open with: a Duotone document's inks, else the built-in inks for the type the dialog opens
/// at (the one confirmed last), which is what OK without `inks` gives today. The other rows are empty.
pub(crate) fn open_values(app: &PhotocraftApp, fields: &mut DialogFields) {
    if let Some(state) = app.session.active() {
        fields.set(OPENED_DOC, FieldValue::Text(state.doc.id.0.to_string()));
    }
    let rows: Vec<InkRow> = match own_inks(app) {
        Some(inks) => inks.iter().take(INKS).map(InkRow::of).collect(),
        None => {
            let saved = MemoryStage::peek_saved::<Option<DialogFields>>(app.ctx(), &SaveKey::named(crate::dialogs::params::memory_scope(COMMAND)));
            if let Some(kind) = saved.as_ref().and_then(|saved| saved.text("type")).filter(|kind| TYPES.contains(kind)) {
                fields.set("type", FieldValue::Text(kind.to_owned()));
            }
            photocraft_engine::mode_cmds::default_inks(live(fields)).iter().map(InkRow::of).collect()
        }
    };
    for i in 1..=INKS {
        match rows.get(i - 1) {
            Some(ink) => set_row(fields, i, ink),
            None => clear_row(fields, i),
        }
    }
    super::duotone_presets::open_values(app, fields);
}

/// The dialog's own rows in the form: the Preset list first, above Type (#29015), then the ink rows and the gradient bar
/// below the spec's rows.
pub(crate) fn place(list: &mut Vec<Param>) {
    list.insert(0, super::duotone_presets::row());
    list.extend(rows());
}

/// The rows and the gradient bar, below Type.
pub(crate) fn rows() -> Vec<Param> {
    let mut list: Vec<Param> = (1..=INKS)
        .map(|i| {
            Param::custom(format!("ink{i}"), ink_label(tl!("Ink {n}"), i), move |ui, fields, cx| {
                let on = i <= live(fields);
                if !on {
                    clear_row(fields, i);
                }
                let ink = row(fields, i);
                ui.horizontal(|ui| {
                    let fill =
                        if on { SwatchFill::Image(curve_thumbnail(&ink.ink(), ui.spacing().interact_size.y.round() as usize)) } else { SwatchFill::Neutral };
                    let thumb = Swatch::with_fill(ink_label(tl!("Ink {n} Curve"), i), fill).id_salt(("duotone-curve", i)).enabled(on).show(ui);
                    if on && thumb.clicked {
                        cx.request_action(curve_key(i));
                    }
                    let fill = if on { SwatchFill::from(Srgba::from_rgb_array(ink.color.unwrap_or([1.0; 3]))) } else { SwatchFill::Neutral };
                    let swatch = Swatch::with_fill(ink_label(tl!("Ink {n} Color"), i), fill).id_salt(("duotone-color", i)).enabled(on);
                    // Unset looks white, as white picked on purpose does: say it to assistive technology too.
                    let swatch = if on && ink.color.is_none() { swatch.description(tl!("No color chosen yet")) } else { swatch };
                    let swatch = swatch.show(ui);
                    if on && swatch.clicked {
                        cx.request_action(color_key(i));
                    }
                    let mut name = ink.name.clone();
                    TextField::new(ink_label(tl!("Ink {n} Name"), i), Bind::bound(&mut name)).id_salt(("duotone-name", i)).width_chars(18).enabled(on).show(ui);
                    if on && name != ink.name {
                        fields.set(name_key(i), FieldValue::Text(name));
                    }
                })
                .response
            })
            .companions([color_key(i), name_key(i), curve_key(i)])
            .on_set(set_ink_field)
        })
        .collect();
    list.push(
        Param::custom(GRADIENT, "", |ui, fields, _cx| {
            let colors = gradient(fields, 64);
            // As wide as the rows above it; the form would otherwise stretch to whatever room it is given.
            let unit = ui.spacing().interact_size.y;
            let width = ui.available_width().clamp(unit * 2.7, unit * GRADIENT_WIDTH);
            let (rect, response) = ui.allocate_exact_size(egui::vec2(width, unit * 0.75), egui::Sense::hover());
            let painter = ui.painter_at(rect);
            let step = rect.width() / colors.len().max(1) as f32;
            for (k, [r, g, b]) in colors.iter().enumerate() {
                let x = rect.left() + step * k as f32;
                let cell = egui::Rect::from_min_max(egui::pos2(x, rect.top()), egui::pos2((x + step + 0.5).min(rect.right()), rect.bottom()));
                let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
                painter.rect_filled(cell, 0.0, egui::Color32::from_rgb(byte(*r), byte(*g), byte(*b)));
            }
            painter.rect_stroke(rect, 0.0, ui.visuals().widgets.noninteractive.bg_stroke, egui::StrokeKind::Inside);
            response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, tl!("Ink gradient from paper to full ink")));
            response
        })
        .full_width(),
    );
    list
}

/// A small picture of `ink`'s curve, gray from left (light) to right (dark), ink from bottom to top: the row's
/// thumbnail. Content colours: a dark line on white paper.
pub(crate) fn curve_thumbnail(ink: &DuotoneInk, size: usize) -> SwatchImage {
    let size = size.max(4);
    let mut image = egui::ColorImage::filled([size, size], egui::Color32::WHITE);
    let last = (size - 1) as f32;
    let y_of = |x: usize| ((1.0 - ink.density(x as f32 / last)) * last).round() as usize;
    let mut previous = y_of(0);
    for x in 0..size {
        let y = y_of(x).min(size - 1);
        let (lo, hi) = (previous.min(y), previous.max(y));
        for yy in lo..=hi {
            if let Some(px) = image.pixels.get_mut(yy * size + x) {
                *px = egui::Color32::from_gray(30);
            }
        }
        previous = y;
    }
    SwatchImage::new(image)
}

/// For Duotone Options: `inks` from the live rows, unless OK keeps the inks the dialog opened with. Other commands'
/// params are left alone.
pub(crate) fn command_params(command: &str, fields: &DialogFields, map: &mut Map<String, Value>) {
    if command != COMMAND {
        return;
    }
    map.remove(OPENED_DOC);
    map.remove(KEEP_INKS);
    map.remove(RECORDED_INKS);
    map.retain(|key, _| !key.starts_with("__duotonePreset"));
    // The rows travel in `inks` alone, whether or not the command's schema would drop their keys.
    for i in 1..=INKS {
        for key in [color_key(i), name_key(i), curve_key(i), crate::color_picker_ui::ink_field(&color_key(i))] {
            map.remove(&key);
        }
    }
    if fields.bool(KEEP_INKS) == Some(true) {
        map.remove("inks");
        return;
    }
    // A recorded step's rows, still as they opened, send the step's own `inks`.
    if let Some(raw) = recorded_inks(fields)
        && photocraft_engine::mode_cmds::inks_of_params(&raw, live(fields)).is_ok_and(|inks| rows_unchanged(fields, &inks))
    {
        map.insert("inks".into(), raw);
        return;
    }
    map.insert("inks".into(), Value::Array((1..=live(fields)).map(|i| row(fields, i).param()).collect()));
}

/// A recorded step's `inks` the rows opened with, if this dialog is an editor of one.
fn recorded_inks(fields: &DialogFields) -> Option<Value> {
    fields.get(RECORDED_INKS).and_then(|value| serde_json::to_value(value).ok()).filter(Value::is_array)
}

/// The inks the rows opened with, one per row: a recorded step's, as the command reads them, else the ones OK would leave
/// unchanged ([`opening_inks`]).
fn opened_inks(app: &PhotocraftApp, fields: &DialogFields) -> Vec<DuotoneInk> {
    match recorded_inks(fields) {
        Some(raw) => photocraft_engine::mode_cmds::inks_of_params(&raw, INKS).unwrap_or_else(|_| opening_inks(app)),
        None => opening_inks(app),
    }
}

/// Whether every live row still holds the ink it opened with.
fn rows_unchanged(fields: &DialogFields, opened: &[DuotoneInk]) -> bool {
    (1..=live(fields)).all(|i| opened.get(i - 1).is_some_and(|ink| row(fields, i) == InkRow::of(ink)))
}

/// Whether every live row holds the ink OK would leave unchanged, so the command can keep its own. Rows filled from a
/// recorded step's `inks` or from a preset never do: their inks are sent as they are.
fn keeps_opening_inks(app: &PhotocraftApp, fields: &DialogFields) -> bool {
    // Rows a preset filled are sent as they are, though they read the same as the document's own inks (#29015).
    if fields.bool(super::duotone_presets::PICKED) == Some(true) {
        return false;
    }
    recorded_inks(fields).is_none() && rows_unchanged(fields, &opening_inks(app))
}

/// What OK checks: every live ink has a colour and a name, except that an ink still as the dialog opened with it (a
/// document's or a step's ink with an empty name) is confirmed as it is. The first that lacks one is named in an alert
/// titled Duotone Options, and the dialog stays open.
pub(crate) fn missing(fields: &DialogFields, opened: &[DuotoneInk]) -> Option<String> {
    (1..=live(fields)).find_map(|i| {
        let ink = row(fields, i);
        if ink.color.is_none() {
            Some(ink_label(tl!("Ink {n} has no color. Click its swatch to choose one."), i))
        } else if ink.name.is_empty() && !opened.get(i - 1).is_some_and(|open| ink == InkRow::of(open)) {
            Some(ink_label(tl!("Ink {n} has no name. Type a name for it."), i))
        } else {
            None
        }
    })
}

/// Why OK is refused, when it is: another document became active since the dialog opened, or [`missing`].
fn refusal(app: &PhotocraftApp, fields: &DialogFields) -> Option<String> {
    let active = app.session.active().map(|state| state.doc.id.0.to_string());
    if fields.text(OPENED_DOC).is_some_and(|opened| Some(opened) != active.as_deref()) {
        return Some(tl!("Duotone Options was opened on another document. Close it and open it again on this one.").to_string());
    }
    missing(fields, &opened_inks(app, fields))
}

/// The family's OK check: see [`refusal`]. The message is the alert's and the refused OK's reason, so a client that
/// confirms the dialog reads it too.
pub(crate) fn check(app: &mut PhotocraftApp, result: &ParamResult) -> Result<(), Label> {
    let Some(message) = refusal(app, &result.fields) else { return Ok(()) };
    crate::dialogs::alerts::show_under(app, Alert::new(tl!("Duotone Options"), message.clone()), Some(result.id));
    Err(Label::from(message))
}

/// The values OK runs: `fields`, marked to keep the document's own inks when the rows are the ones it opened with.
pub(crate) fn fields_as_run(app: &PhotocraftApp, fields: &DialogFields) -> DialogFields {
    let mut fields = fields.clone();
    if keeps_opening_inks(app, &fields) {
        fields.set(KEEP_INKS, FieldValue::Bool(true));
    }
    fields
}

/// The family's OK: runs the command, keeping the document's own inks when the rows are the ones it opened with.
pub(crate) fn run(app: &mut PhotocraftApp, ctx: &egui::Context, mut result: ParamResult) {
    result.fields = fields_as_run(app, &result.fields);
    crate::filter_dialog::run(app, ctx, result);
}

/// The canvas preview's params: without `inks` when OK would keep the inks the dialog opened with, so the preview
/// shows what OK gives (the document's own inks, not the rows' 8-bit copies). `false` when OK would be refused: the
/// preview then shows nothing OK would not give.
pub(crate) fn preview_params(app: &PhotocraftApp, command: &str, fields: &DialogFields, params: &mut Map<String, Value>) -> bool {
    if command != COMMAND {
        return true;
    }
    if refusal(app, fields).is_some() {
        return false;
    }
    if keeps_opening_inks(app, fields) {
        params.remove("inks");
    }
    true
}

/// The rows of an editor opened on a recorded step (Record Again, a paused step's dialog), put in the dialog's
/// opening values: the step's `inks` go into the rows, as the command reads them for the step's type, so OK unchanged
/// keeps the step's inks, and Reset gives them back. A step without `inks` gets the inks the command runs it with for
/// its type ([`opening_inks`]), so OK unchanged leaves `inks` out again. Rows a later change of Type adds stay empty.
/// The dialog has no field for `inks` itself. A step whose `inks` the command would refuse does not open.
pub(crate) fn recorded_rows(app: &PhotocraftApp, fields: &mut DialogFields, values: &Map<String, Value>) -> Result<(), String> {
    // A step without `type` is the command's default, Duotone, not the dialog's remembered type.
    if !values.contains_key("type") {
        fields.set("type", FieldValue::Text("duotone".into()));
    }
    let n = live(fields);
    let inks = match values.get("inks") {
        Some(inks) => {
            let parsed = photocraft_engine::mode_cmds::inks_of_params(inks, n).map_err(|error| error.to_string())?;
            fields.set(RECORDED_INKS, FieldValue::Json(inks.clone()));
            parsed
        }
        None => opening_inks(app).into_iter().take(n).collect(),
    };
    for i in 1..=INKS {
        match inks.get(i - 1) {
            Some(ink) => set_row(fields, i, &InkRow::of(ink)),
            None => clear_row(fields, i),
        }
    }
    Ok(())
}

/// Clears the rows past the type in the open Duotone Options dialog, so a type set through automation and changed
/// again before a frame does not bring back an ink the type dropped.
pub(crate) fn reconcile(app: &mut PhotocraftApp) {
    let Some(dialog) = app.framework.dialogs.get_mut_by_id::<craft::ui::patterns::form_dialogs::HostedParamDialog>(craft::ui::dialog::dialog_id(COMMAND))
    else {
        return;
    };
    let live = live(dialog.fields());
    for i in (live + 1)..=INKS {
        for key in [color_key(i), name_key(i), curve_key(i), crate::color_picker_ui::ink_field(&color_key(i))] {
            if dialog.fields().get(&key).is_some() {
                dialog.clear_field(&key);
            }
        }
    }
    // A Duotone Curve dialog open for a row the type dropped closes with it: its OK could only report success.
    super::duotone_curve_dialog::close_for_dropped_row(app, live);
}

/// The document a Duotone Options dialog is about, read from its captured value: the dialog closes with it.
pub(crate) fn document(captured: &Value) -> Option<photocraft_doc::DocId> {
    captured.get("document").and_then(Value::as_u64).map(photocraft_doc::DocId)
}

/// `captured` for a dialog opening on the active document.
pub(crate) fn captured_document(app: &PhotocraftApp, captured: Value) -> Value {
    let mut captured = captured.as_object().cloned().unwrap_or_default();
    captured.insert("document".into(), json!(app.session.active().map(|state| state.doc.id.0)));
    Value::Object(captured)
}

/// Sets a row's value from outside the row (automation): refused for a row past the type, a colour that is not
/// `#rrggbb` or `[r, g, b]` in 0–1, a name that is not text, and a curve that is not a list of `[gray, ink]` points in 0–100; `null`
/// clears the value.
pub(crate) fn set_ink_field(fields: &mut DialogFields, key: &str, value: Value) -> Result<(), String> {
    let (i, part) = (1..=INKS)
        .find_map(|i| [(color_key(i), "Color"), (name_key(i), "Name"), (curve_key(i), "Curve")].into_iter().find(|(k, _)| k == key).map(|(_, part)| (i, part)))
        .ok_or_else(|| format!("`{key}` is not set directly: use inkNColor, inkNName or inkNCurve"))?;
    if i > live(fields) {
        return Err(format!("Ink {i} is not used by this type: choose a type with at least {i} inks first"));
    }
    if value.is_null() {
        fields.remove(key);
        return Ok(());
    }
    match part {
        "Color" if color_of(&FieldValue::Json(value.clone())).is_none() => return Err(format!("`{key}` is a color as #rrggbb or [r, g, b] in 0–1, or null")),
        "Name" if !value.is_string() => return Err(format!("`{key}` is text, or null")),
        "Curve" => {
            // Fewer than two points is a straight curve, as the command reads it (the Duotone Curve dialog can leave one).
            let points = value.as_array().ok_or_else(|| format!("`{key}` is a list of [gray, ink] points, or null"))?;
            let valid = points.iter().all(|p| {
                let pair = p.as_array().filter(|pair| pair.len() == 2);
                pair.is_some_and(|pair| pair.iter().all(|v| v.as_f64().is_some_and(|v| (0.0..=100.0).contains(&v))))
            });
            if !valid {
                return Err(format!("`{key}` points are [gray, ink] pairs of numbers from 0 to 100"));
            }
        }
        _ => {}
    }
    // A colour is kept as the picker keeps it, so the swatch and the picker read it without a second form.
    match (part, color_of(&FieldValue::Json(value.clone()))) {
        ("Color", Some(rgb)) => fields.set(key, FieldValue::Color(rgb)),
        _ => fields.set(key, FieldValue::Json(value)),
    }
    Ok(())
}

/// The row of an action id: `ink2Color` → 2.
fn action_row(action: &str, part: &str) -> Option<usize> {
    let i: usize = action.strip_prefix("ink")?.strip_suffix(part)?.parse().ok()?;
    (1..=INKS).contains(&i).then_some(i)
}

/// A row's swatch opens the colour picker for that ink, titled with its number; its thumbnail opens the Duotone Curve
/// dialog with its curve. A row beyond the type opens nothing.
pub(crate) fn footer(app: &mut PhotocraftApp, _ctx: &egui::Context, id: DialogId, action: &str) {
    let Some(fields) = app.framework.dialogs.get_by_id::<craft::ui::patterns::form_dialogs::HostedParamDialog>(id).map(|d| d.fields().clone()) else {
        return;
    };
    if let Some(i) = action_row(action, "Color").filter(|i| *i <= live(&fields)) {
        let color = row(&fields, i).color.unwrap_or([1.0; 3]);
        let request = ColorRequest::new(color_key(i), Srgba::from_rgb_array(color)).title(ink_label(tl!("Ink {n} Color"), i));
        crate::color_picker_ui::open_for_request(app, id, request);
    } else if let Some(i) = action_row(action, "Curve").filter(|i| *i <= live(&fields)) {
        super::duotone_curve_dialog::open(app, id, i, row(&fields, i).curve);
    } else {
        // The Preset row's gear menu (#29015).
        super::duotone_presets::action(app, id, action);
    }
}

#[cfg(test)]
#[path = "duotone_ink_rows_tests.rs"]
mod duotone_ink_rows_tests;
