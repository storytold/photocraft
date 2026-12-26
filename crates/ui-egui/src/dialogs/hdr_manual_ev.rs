//! File › Automate › Merge to HDR Pro, step 2: Manually Set EV (#14013). When a source carries no exposure data, OK
//! in the source dialog opens this dialog before the merge instead of the merge estimating the EVs from the pixels.
//!
//! - The image stands on the left and the two radios with their fields on the right, in a dialog of about 457 x 282
//!   (#22447).
//! - The images are shown brightest first, each with its preview, "Image N of M" and its file name; **<** and **>**
//!   step through them and grey at the ends.
//! - Two radios: Exposure Time / f-Stop / ISO (editable combo boxes, 1/60, 4.0 and 100 at the start of every run), or
//!   EV (a number, greyed and showing 0 until its radio is chosen).
//! - What is typed for one image stays in the fields when stepping to an image not set yet; an image set before shows
//!   its own values again.
//! - OK stays greyed until every image has been shown. Cancel ends the run with no document.
//!
//! OK hands the values to the merge's settings as the command's `exposures`, one EV per source in list order (higher
//! is brighter); exposure time, f-stop and ISO are converted as EXIF is (`photo_cmds::hdr_sources::ev_of`).

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use craft::ui::buttons::Button;
use craft::ui::contract::{Bind, Entry, Props as _, Show as _, ShowContainer as _, clicked};
use craft::ui::dialog::DialogId;
use craft::ui::display::Text;
use craft::ui::layout_components::{Row, Stack};
use craft::ui::patterns::form_dialogs::{DialogFields, FieldValue, Param, ParamDialog, ParamKind, ParamResult};
use craft::ui::pickers::ComboBox;
use craft::ui::runtime::env::Label;
use photocraft_engine::photo_cmds::hdr_sources::{HdrSource, ev_of};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::dialogs::params;

/// The dialog's key (not a command of its own).
pub const KEY: &str = "file.automate.mergeToHdrPro.manualEv";
/// Which radio is chosen: [`CAMERA`] or [`EV_MODE`].
pub const BY: &str = "by";
/// Radio 1: exposure time, f-stop and ISO.
pub const CAMERA: &str = "camera";
/// Radio 2: an EV.
pub const EV_MODE: &str = "ev";
/// The exposure time combo box ("1/60").
pub const TIME: &str = "exposureTime";
/// The f-stop combo box ("4.0").
pub const F_STOP: &str = "fStop";
/// The ISO combo box ("100").
pub const ISO: &str = "iso";
/// The EV field.
pub const EV: &str = "ev";
/// The position shown, 0-based, in brightest-first order.
pub const AT: &str = "image";
/// Whether each position has been shown, as a JSON array of booleans.
pub const SEEN: &str = "seen";
/// The values set for each position (a JSON array of objects or nulls).
pub const SET: &str = "set";
/// **<** and **>**, which automation can press through the image row's values.
pub const PREVIOUS: &str = "previous";
pub const NEXT: &str = "next";

/// The defaults every run starts with.
pub const DEFAULT_TIME: &str = "1/60";
pub const DEFAULT_F_STOP: &str = "4.0";
pub const DEFAULT_ISO: &str = "100";

/// The entries of the three combo boxes, as measured.
pub const TIMES: [&str; 16] = ["1/2000", "1/1000", "1/500", "1/250", "1/125", "1/60", "1/30", "1/15", "1/8", "1/4", "1/2", "1", "2", "4", "8", "16"];
pub const F_STOPS: [&str; 11] = ["1.0", "1.4", "2.0", "2.8", "4.0", "5.6", "8.0", "11.0", "16.0", "22.0", "32.0"];
pub const ISOS: [&str; 7] = ["25", "50", "100", "200", "400", "800", "1600"];

/// The two side-by-side parts of the dialog: the image on the left, the values on the right.
const IMAGE_PANE: &str = "pane:image";
const VALUES_PANE: &str = "pane:values";

/// The preview box, in points: sized so the dialog, with the values beside it, is about the reference's 457 x 282.
const PREVIEW: egui::Vec2 = egui::vec2(220.0, 130.0);

/// Whether `key` is this dialog's key.
pub(crate) fn owns(key: &str) -> bool {
    key == KEY
}

/// Seconds of an exposure time as typed: "1/60", "0.5", "2".
pub fn seconds(text: &str) -> Option<f64> {
    let text = text.trim();
    let value = match text.split_once('/') {
        Some((n, d)) => n.trim().parse::<f64>().ok()? / d.trim().parse::<f64>().ok()?,
        None => parse_number(text)?,
    };
    (value.is_finite() && value > 0.0).then_some(value)
}

/// A number as typed, with a point or a comma; an "f/" before an f-stop is allowed.
fn parse_number(text: &str) -> Option<f64> {
    let text = text.trim();
    let text = text.strip_prefix("f/").or_else(|| text.strip_prefix("F/")).unwrap_or(text);
    text.replace(',', ".").parse::<f64>().ok().filter(|v| v.is_finite())
}

/// The EV the current fields give, `None` while a field does not parse.
pub fn current_ev(fields: &DialogFields) -> Option<f64> {
    if fields.text(BY) == Some(EV_MODE) {
        // The merge raises 2 to the EV: an EV whose factor overflows (1024) or underflows (-1075) is no exposure.
        return fields.number(EV).filter(|ev| ev.is_finite() && 2f64.powf(*ev).is_finite() && 2f64.powf(*ev) > 0.0);
    }
    let time = seconds(fields.text(TIME).unwrap_or(DEFAULT_TIME))?;
    let f = parse_number(fields.text(F_STOP).unwrap_or(DEFAULT_F_STOP)).filter(|v| *v > 0.0)?;
    let iso = parse_number(fields.text(ISO).unwrap_or(DEFAULT_ISO)).filter(|v| *v > 0.0)?;
    ev_of(time, f, iso)
}

/// The order the images are shown in: brightest first (ties keep list order).
pub fn brightest_first(sources: &[HdrSource]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..sources.len()).collect();
    order.sort_by(|&a, &b| sources.get(b).map_or(0.0, |s| s.brightness).total_cmp(&sources.get(a).map_or(0.0, |s| s.brightness)));
    order
}

fn json_list(fields: &DialogFields, key: &str) -> Vec<Value> {
    match fields.get(key) {
        Some(FieldValue::Json(Value::Array(list))) => list.clone(),
        _ => Vec::new(),
    }
}

/// The position shown.
fn at(fields: &DialogFields) -> usize {
    fields.int(AT).and_then(|i| usize::try_from(i).ok()).unwrap_or(0)
}

/// Whether every image has been shown (OK's condition).
pub fn all_seen(fields: &DialogFields, count: usize) -> bool {
    let seen = json_list(fields, SEEN);
    count > 0 && (0..count).all(|i| seen.get(i).and_then(Value::as_bool) == Some(true))
}

/// The value fields as one object, as kept per image.
fn current_values(fields: &DialogFields) -> Value {
    json!({
        BY: fields.text(BY).unwrap_or(CAMERA),
        TIME: fields.text(TIME).unwrap_or(DEFAULT_TIME),
        F_STOP: fields.text(F_STOP).unwrap_or(DEFAULT_F_STOP),
        ISO: fields.text(ISO).unwrap_or(DEFAULT_ISO),
        EV: fields.number(EV).unwrap_or(0.0),
    })
}

/// Puts a kept object back into the value fields.
fn load_values(fields: &mut DialogFields, values: &Value) {
    for key in [BY, TIME, F_STOP, ISO] {
        if let Some(text) = values.get(key).and_then(Value::as_str) {
            fields.set(key, FieldValue::Text(text.to_owned()));
        }
    }
    if let Some(ev) = values.get(EV).and_then(Value::as_f64) {
        fields.set(EV, FieldValue::Number(ev));
    }
}

/// Keeps the fields as the values of the image shown; a stored position past the `count` images keeps nothing.
fn keep_current(fields: &mut DialogFields, count: usize) {
    let index = at(fields);
    if index >= count {
        return;
    }
    let mut set = json_list(fields, SET);
    if set.len() <= index {
        set.resize(index + 1, Value::Null);
    }
    if let Some(slot) = set.get_mut(index) {
        *slot = current_values(fields);
    }
    fields.set(SET, FieldValue::Json(Value::Array(set)));
}

/// Shows position `to`: keeps the values of the image left, marks `to` seen and shows its own values when it was
/// set before, its left-out values as their defaults (otherwise the fields keep what they hold).
pub fn go(fields: &mut DialogFields, to: usize, count: usize) {
    if to >= count {
        return;
    }
    keep_current(fields, count);
    fields.set(AT, FieldValue::Int(i64::try_from(to).unwrap_or(0)));
    let mut seen = json_list(fields, SEEN);
    if seen.len() < count {
        seen.resize(count, Value::Bool(false));
    }
    if let Some(slot) = seen.get_mut(to) {
        *slot = Value::Bool(true);
    }
    fields.set(SEEN, FieldValue::Json(Value::Array(seen)));
    if let Some(values) = json_list(fields, SET).get(to).filter(|v| !v.is_null()).cloned() {
        load_entry(fields, &values);
    }
}

/// Shows a stored entry: the values it leaves out are their defaults, as OK reads the entry on its own
/// ([`evs_by_position`]), not what the fields held before.
fn load_entry(fields: &mut DialogFields, values: &Value) {
    load_values(fields, &json!({BY: CAMERA, TIME: DEFAULT_TIME, F_STOP: DEFAULT_F_STOP, ISO: DEFAULT_ISO, EV: 0.0}));
    load_values(fields, values);
}

/// The EVs of the run in brightest-first position order, `None` while one does not parse or an image was never set.
pub fn evs_by_position(fields: &DialogFields, count: usize) -> Option<Vec<f64>> {
    let mut fields = fields.clone();
    keep_current(&mut fields, count);
    let set = json_list(&fields, SET);
    (0..count)
        .map(|i| {
            let values = set.get(i).filter(|v| !v.is_null())?;
            let mut one = DialogFields::new();
            load_entry(&mut one, values);
            current_ev(&one)
        })
        .collect()
}

/// What the dialog shows about the sources: names and previews in brightest-first order, and the list position of each.
struct Shown {
    names: Vec<String>,
    previews: Vec<(usize, usize, Arc<Vec<u8>>)>,
    textures: Mutex<HashMap<usize, egui::TextureHandle>>,
}

/// Opens Manually Set EV for `sources` (in list order) of the files `paths`, with `align` for the merge after it.
pub fn open(app: &mut PhotocraftApp, paths: &[String], align: bool, sources: &[HdrSource]) -> DialogId {
    let order = brightest_first(sources);
    let shown = Arc::new(Shown {
        names: order.iter().filter_map(|&i| sources.get(i)).map(|s| s.name.clone()).collect(),
        previews: order.iter().filter_map(|&i| sources.get(i)).map(|s| (s.preview_width, s.preview_height, Arc::new(s.preview.clone()))).collect(),
        textures: Mutex::new(HashMap::new()),
    });
    let count = order.len();
    let mut fields = DialogFields::new();
    fields.set(AT, FieldValue::Int(0));
    let mut seen = vec![Value::Bool(false); count];
    if let Some(first) = seen.first_mut() {
        *first = Value::Bool(true);
    }
    fields.set(SEEN, FieldValue::Json(Value::Array(seen)));
    fields.set(SET, FieldValue::Json(Value::Array(vec![Value::Null; count])));
    let rows = rows(shown, count);
    let captured = json!({"paths": paths, "align": align, "order": order});
    params::open_param_unsaved(app, KEY, fields, captured, move |fields: &mut DialogFields| {
        let ready = all_seen(fields, count) && evs_by_position(fields, count).is_some();
        ParamDialog::command(KEY, tl!("Manually Set EV"), rows.clone()).values(Bind::bound(fields)).ok_enabled(ready).alt_resets(false)
    })
}

fn rows(shown: Arc<Shown>, count: usize) -> Vec<Param> {
    let combo = |key: &'static str, label: &'static str, entries: &'static [&'static str], default: &'static str| {
        Param::custom(key, label, move |ui, fields, _| {
            let options: Vec<Entry<String>> = entries.iter().map(|e| Entry::new((*e).to_owned(), (*e).to_owned())).collect();
            let mut text = fields.text(key).unwrap_or(default).to_owned();
            let before = text.clone();
            let shown = ComboBox::new(label.to_owned(), Bind::bound(&mut text), &options).compact(true).show(ui);
            if text != before {
                fields.set(key, FieldValue::Text(text));
            }
            shown.edit.response
        })
        .opens_with(FieldValue::Text(default.to_owned()))
        .enabled_when(BY, CAMERA)
    };
    // The image on the left and the values beside it on the right (#22447): two untitled sections side by side. Each
    // radio's fields stand under it, the three combo boxes under radio 1 and the EV under radio 2.
    vec![
        Param::section_end(IMAGE_PANE),
        Param::custom(AT, Label::Empty, move |ui, fields, _| image_row(ui, fields, &shown, count)).full_width().companions([SEEN, SET]).on_set(set_image),
        Param::section_end(VALUES_PANE).beside(),
        Param::new(
            BY,
            Label::Empty,
            ParamKind::radio(
                vec![(CAMERA.into(), Label::from(tl!("Exposure Time, f-Stop and ISO"))), (EV_MODE.into(), Label::from(tl!("EV")))],
                Some(CAMERA.into()),
            ),
        ),
        combo(TIME, tl!("Exposure Time:"), &TIMES, DEFAULT_TIME).under_option(CAMERA),
        combo(F_STOP, tl!("f-Stop:"), &F_STOPS, DEFAULT_F_STOP).under_option(CAMERA),
        combo(ISO, tl!("ISO:"), &ISOS, DEFAULT_ISO).under_option(CAMERA),
        Param::new(EV, tl!("EV:"), ParamKind::number(None, None, 0.0, 0.1, 2)).enabled_when(BY, EV_MODE).disabled_value(0.0).under_option(EV_MODE),
    ]
}

/// Checks one entry of a `set` write: null, or an object whose `by` is `camera` or `ev`, whose exposure time, f-stop
/// and ISO are strings and whose EV is a number. A wrong-typed value would otherwise read as its default (EV 0) with no
/// error, so it is refused with its position and key.
fn check_set_entry(i: usize, entry: &Value) -> Result<(), String> {
    if entry.is_null() {
        return Ok(());
    }
    let Some(entry) = entry.as_object() else { return Err(format!("{SET}[{i}] must be an object or null")) };
    if let Some(by) = entry.get(BY)
        && !matches!(by.as_str(), Some(CAMERA | EV_MODE))
    {
        return Err(format!("{SET}[{i}].{BY} must be \"{CAMERA}\" or \"{EV_MODE}\""));
    }
    for key in [TIME, F_STOP, ISO] {
        if entry.get(key).is_some_and(|v| !v.is_string()) {
            return Err(format!("{SET}[{i}].{key} must be a string"));
        }
    }
    if entry.get(EV).is_some_and(|v| v.as_f64().is_none()) {
        return Err(format!("{SET}[{i}].{EV} must be a number"));
    }
    Ok(())
}

/// Automation's write to the image row: an `image` position steps there as **<** / **>** do ([`go`]), and a position
/// past the images is refused; `seen` and `set` take a list with one entry per image. A `set` list's entry for the
/// image shown goes into the fields, so OK and the next step keep it rather than the fields' older values. The image
/// count is the length of the `seen` list, which [`open`] creates with one entry per image.
fn set_image(fields: &mut DialogFields, key: &str, value: Value) -> Result<(), String> {
    let count = json_list(fields, SEEN).len();
    if key == AT {
        let to = value.as_u64().and_then(|i| usize::try_from(i).ok()).filter(|i| *i < count);
        let to = to.ok_or_else(|| format!("the image must be a position from 0 to {}", count.saturating_sub(1)))?;
        go(fields, to, count);
        return Ok(());
    }
    match value {
        Value::Array(list) if list.len() == count => {
            if key == SET {
                list.iter().enumerate().try_for_each(|(i, entry)| check_set_entry(i, entry))?;
            }
            let shown = (key == SET).then(|| list.get(at(fields)).filter(|v| !v.is_null()).cloned()).flatten();
            fields.set(key, FieldValue::Json(Value::Array(list)));
            if let Some(values) = shown {
                load_entry(fields, &values);
            }
            Ok(())
        }
        _ => Err(format!("{key} must be a list with one entry per image ({count})")),
    }
}

/// The preview of the image shown, **<** and **>**, "Image N of M" and the file name.
fn image_row(ui: &mut egui::Ui, fields: &mut DialogFields, shown: &Shown, count: usize) -> egui::Response {
    let index = at(fields).min(count.saturating_sub(1));
    Stack::new()
        .show(ui, |ui, _| {
            preview(ui, shown, index);
            Row::new().show(ui, |ui, _| {
                if clicked(&Button::new("<").enabled(index > 0).id_salt(PREVIOUS).show(ui)) {
                    go(fields, index.saturating_sub(1), count);
                }
                if clicked(&Button::new(">").enabled(index + 1 < count).id_salt(NEXT).show(ui)) {
                    go(fields, index + 1, count);
                }
                let label = crate::i18n::fmt(tl!("Image {n} of {m}"), &[("n", &(index + 1).to_string()), ("m", &count.to_string())]);
                Text::new(label).show(ui);
            });
            Text::new(shown.names.get(index).cloned().unwrap_or_default()).show(ui);
        })
        .output
}

/// The image's preview, fitted in [`PREVIEW`].
fn preview(ui: &mut egui::Ui, shown: &Shown, index: usize) {
    let (rect, _) = ui.allocate_exact_size(PREVIEW, egui::Sense::hover());
    let t = crate::theme::Tokens::get(ui.ctx());
    ui.painter().rect_filled(rect, 0.0, t.field);
    let Some((w, h, pixels)) = shown.previews.get(index) else { return };
    if *w == 0 || *h == 0 || pixels.len() != w.saturating_mul(*h).saturating_mul(4) {
        return;
    }
    let mut textures = shown.textures.lock().unwrap_or_else(PoisonError::into_inner);
    let texture = textures.entry(index).or_insert_with(|| {
        let image = egui::ColorImage::from_rgba_unmultiplied([*w, *h], pixels);
        ui.ctx().load_texture(format!("hdr-manual-ev-{index}"), image, egui::TextureOptions::LINEAR)
    });
    let scale = (PREVIEW.x / *w as f32).min(PREVIEW.y / *h as f32);
    let fitted = egui::Rect::from_center_size(rect.center(), egui::vec2(*w as f32 * scale, *h as f32 * scale));
    ui.painter().image(texture.id(), fitted, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), egui::Color32::WHITE);
}

/// OK: the EVs in list order go to the merge's settings as `exposures`.
pub(crate) fn run(app: &mut PhotocraftApp, _ctx: &egui::Context, result: ParamResult) {
    let captured = params::captured(app, KEY);
    let paths: Vec<String> = captured["paths"].as_array().map(|a| a.iter().filter_map(Value::as_str).map(str::to_owned).collect()).unwrap_or_default();
    let order: Vec<usize> =
        captured["order"].as_array().map(|a| a.iter().filter_map(Value::as_u64).filter_map(|i| usize::try_from(i).ok()).collect()).unwrap_or_default();
    let align = captured["align"].as_bool().unwrap_or(true);
    let Some(by_position) = evs_by_position(&result.fields, order.len()) else {
        crate::notices::error(app, tl!("Set an exposure for every image").to_string());
        return;
    };
    let Some(exposures) = in_list_order(&order, &by_position, paths.len()) else {
        crate::notices::error(app, tl!("Set an exposure for every image").to_string());
        return;
    };
    if crate::view_cmds::dialogs::open_merge_hdr_settings(app, &paths, align, Some(exposures.as_slice())).is_none() {
        crate::notices::error(app, tl!("Merge to HDR Pro is unavailable").to_string());
    }
}

/// The EVs of positions `by_position` (brightest first, `order` naming each position's list index) in list order.
pub fn in_list_order(order: &[usize], by_position: &[f64], count: usize) -> Option<Vec<f64>> {
    if order.len() != count || by_position.len() != count {
        return None;
    }
    let mut out = vec![None; count];
    for (position, &index) in order.iter().enumerate() {
        *out.get_mut(index)? = by_position.get(position).copied();
    }
    out.into_iter().collect()
}

#[cfg(test)]
#[path = "hdr_manual_ev_tests.rs"]
mod hdr_manual_ev_tests;
