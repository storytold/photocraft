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

/// The gradient bar's widest, in points: about the width of the label column and an ink row.
const GRADIENT_WIDTH: f32 = 400.0;

/// Set on the result when OK keeps the inks the dialog opened with, so the command keeps the document's own (finer
/// colours, the PSD's ink data) instead of the rows' 8-bit copies. Dropped before the command runs.
const KEEP_INKS: &str = "__keepInks";

/// Set when the rows hold a recorded step's `inks` (Record Again, a paused step's dialog): OK sends them, even when
/// they match the inks the dialog would open with. Dropped before the command runs.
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
                    let fill = if on { SwatchFill::Image(curve_thumbnail(&ink.ink(), 24)) } else { SwatchFill::Neutral };
                    let thumb = Swatch::with_fill(ink_label(tl!("Ink {n} Curve"), i), fill).id_salt(("duotone-curve", i)).enabled(on).show(ui);
                    if on && thumb.clicked {
                        cx.request_action(curve_key(i));
                    }
                    let fill = if on { SwatchFill::from(Srgba::from_rgb_array(ink.color.unwrap_or([1.0; 3]))) } else { SwatchFill::Neutral };
                    let swatch = Swatch::with_fill(ink_label(tl!("Ink {n} Color"), i), fill).id_salt(("duotone-color", i)).enabled(on).show(ui);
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
        })
        .collect();
    list.push(
        Param::custom(GRADIENT, "", |ui, fields, _cx| {
            let colors = gradient(fields, 64);
            // As wide as the rows above it; the form would otherwise stretch to whatever room it is given.
            let width = ui.available_width().clamp(64.0, GRADIENT_WIDTH);
            let (rect, response) = ui.allocate_exact_size(egui::vec2(width, 18.0), egui::Sense::hover());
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
    if fields.bool(KEEP_INKS) == Some(true) {
        map.remove("inks");
        return;
    }
    map.insert("inks".into(), Value::Array((1..=live(fields)).map(|i| row(fields, i).param()).collect()));
}

/// Whether every live row holds the ink OK would leave unchanged, so the command can keep its own. Rows filled from a
/// recorded step's `inks` never do: the step's inks are sent as they are.
fn keeps_opening_inks(app: &PhotocraftApp, fields: &DialogFields) -> bool {
    if fields.bool(RECORDED_INKS) == Some(true) {
        return false;
    }
    let opening = opening_inks(app);
    (1..=live(fields)).all(|i| opening.get(i - 1).is_some_and(|ink| row(fields, i) == InkRow::of(ink)))
}

/// What OK checks: every live ink has a colour and a name. The first that lacks one is named in an alert titled
/// Duotone Options, and the dialog stays open.
pub(crate) fn missing(fields: &DialogFields) -> Option<String> {
    (1..=live(fields)).find_map(|i| {
        let ink = row(fields, i);
        if ink.color.is_none() {
            Some(ink_label(tl!("Ink {n} has no color. Click its swatch to choose one."), i))
        } else if ink.name.is_empty() {
            Some(ink_label(tl!("Ink {n} has no name. Type a name for it."), i))
        } else {
            None
        }
    })
}

/// The family's OK check: see [`missing`].
pub(crate) fn check(app: &mut PhotocraftApp, result: &ParamResult) -> Result<(), Label> {
    let active = app.session.active().map(|state| state.doc.id.0.to_string());
    let moved = result.fields.text(OPENED_DOC).is_some_and(|opened| Some(opened) != active.as_deref());
    let message = if moved {
        tl!("Duotone Options was opened on another document. Close it and open it again on this one.").to_string()
    } else {
        let Some(message) = missing(&result.fields) else { return Ok(()) };
        message
    };
    crate::dialogs::alerts::show(app, Alert::new(tl!("Duotone Options"), message.clone()));
    Err(Label::from(message))
}

/// The family's OK: runs the command, keeping the document's own inks when the rows are the ones it opened with.
pub(crate) fn run(app: &mut PhotocraftApp, ctx: &egui::Context, mut result: ParamResult) {
    if keeps_opening_inks(app, &result.fields) {
        result.fields.set(KEEP_INKS, FieldValue::Bool(true));
    }
    crate::filter_dialog::run(app, ctx, result);
}

/// The canvas preview's params: without `inks` when OK would keep the inks the dialog opened with, so the preview
/// shows what OK gives (the document's own inks, not the rows' 8-bit copies).
pub(crate) fn preview_params(app: &PhotocraftApp, command: &str, fields: &DialogFields, params: &mut Map<String, Value>) {
    if command == COMMAND && keeps_opening_inks(app, fields) {
        params.remove("inks");
    }
}

/// An editor opened on a recorded step (Record Again, a paused step's dialog): the step's `inks` go into the rows, as
/// the command reads them for the step's type, so OK unchanged keeps the step's inks. A step without `inks` gets the
/// inks the command runs it with for its type ([`opening_inks`]), so OK unchanged leaves `inks` out again. Rows a
/// later change of Type adds stay empty. The dialog has no field for `inks` itself.
pub(crate) fn fill_recorded(app: &mut PhotocraftApp, command: &str, dialog: DialogId, values: &Value) {
    if command != COMMAND {
        return;
    }
    let opening = opening_inks(app);
    let Some(form) = app.framework.dialogs.get_mut_by_id::<craft::ui::patterns::form_dialogs::HostedParamDialog>(dialog) else { return };
    let n = live(form.fields());
    let (inks, recorded) = match values.get("inks") {
        Some(inks) => match photocraft_engine::mode_cmds::inks_of_params(inks, n) {
            Ok(inks) => (inks, true),
            Err(_) => return,
        },
        None => (opening.into_iter().take(n).collect::<Vec<_>>(), false),
    };
    let mut fields = form.fields().clone();
    for i in 1..=INKS {
        match inks.get(i - 1) {
            Some(ink) => set_row(&mut fields, i, &InkRow::of(ink)),
            None => clear_row(&mut fields, i),
        }
    }
    for i in 1..=INKS {
        for key in [color_key(i), name_key(i), curve_key(i), crate::color_picker_ui::ink_field(&color_key(i))] {
            match fields.get(&key) {
                Some(value) => form.set_field(key, value.clone()),
                None => form.clear_field(&key),
            }
        }
    }
    if recorded {
        form.set_field(RECORDED_INKS, FieldValue::Bool(true));
    }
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
