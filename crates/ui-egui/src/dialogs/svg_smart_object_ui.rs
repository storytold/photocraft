//! File › Open as Smart Object… with one SVG chosen (#28429) asks for the new document's size first,
//! as the reference application does: Width and Height in pixels, Resolution in pixels/inch, Mode
//! (Grayscale, RGB Color, CMYK Color, Lab Color), Anti-aliased and Constrain Proportions. It starts at
//! 300 pixels/inch, the drawing at 72 pixels to the inch (one SVG unit is 1/72 inch), RGB Color.
//!
//! A new resolution keeps the document's size in inches, so its pixels follow; with Constrain
//! Proportions on, a new width or height keeps the drawing's proportions. OK runs
//! `file.openAsSmartObject` with `width`, `height`, `resolution` and `mode`, as File › Open as Smart
//! Object's tracked open; Cancel opens nothing. Scripts and agents pass those parameters themselves
//! and are never asked.
//!
//! Anti-aliased is shown on and greyed: a smart object that draws its SVG without anti-aliasing is
//! not available yet. Not measured, so not offered: the entries of the unit lists (the rows show
//! pixels and pixels/inch only).

use craft::ui::contract::Bind;
use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::{DialogFields, FieldValue, Param, ParamDialog, ParamKind, ParamResult};
use craft::ui::runtime::env::{Label, UnitKind};
use photocraft_engine::document_preset_cmds::MAX_DIMENSION;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::dialogs::params;

/// The dialog's key (and its `ui.dialog.open` kind).
pub const KIND: &str = "svgSmartObject";

/// The command OK runs.
pub const COMMAND: &str = "file.openAsSmartObject";

/// The resolution the dialog starts at, in pixels/inch.
pub const RESOLUTION: f64 = 300.0;

/// The command's resolution range, in pixels/inch.
const RESOLUTIONS: (f64, f64) = (1.0, 30_000.0);

/// Hidden fields: the drawing's size at 72 pixels to the inch, and the document's size in inches.
const POINTS_WIDE: &str = "pointsWide";
const POINTS_HIGH: &str = "pointsHigh";
const INCHES_WIDE: &str = "inchesWide";
const INCHES_HIGH: &str = "inchesHigh";

const MODES: [(&str, &str); 4] = [("grayscale", "Grayscale"), ("rgb", "RGB Color"), ("cmyk", "CMYK Color"), ("lab", "Lab Color")];

/// Whether the hosted dialog with `key` is this one.
pub(crate) fn owns(key: &str) -> bool {
    key == KIND
}

/// Whether `path` names an SVG or SVGZ file by its extension.
fn is_svg_path(path: &str) -> bool {
    let ext = photocraft_io::extension(path);
    ext == "svg" || ext == "svgz"
}

/// The size at 72 pixels to the inch of the SVG at `path` (see `photocraft_io::svg::page_points`), or `None` when the
/// file isn't an SVG or can't be read: it then opens as any other file, and the engine reports what it can't read.
pub(crate) fn page_points(path: &str) -> Option<(f64, f64)> {
    if !is_svg_path(path) {
        return None;
    }
    let bytes = photocraft_format::read_file(std::path::Path::new(path)).ok()?;
    if !photocraft_io::is_svg_input(path, &bytes) {
        return None;
    }
    photocraft_io::svg::page_points(&bytes).ok().filter(|(w, h)| w.is_finite() && h.is_finite() && *w > 0.0 && *h > 0.0)
}

/// `v` pixels, whole and within the command's range.
fn side(v: f64) -> i64 {
    if v.is_finite() { (v.round() as i64).clamp(1, i64::from(MAX_DIMENSION)) } else { 1 }
}

/// `w` × `h` pixels as [`side`] makes them, both scaled down by one factor first when either is over the command's
/// range, so the proportions hold at the limit too.
fn pair(w: f64, h: f64) -> (i64, i64) {
    let max = f64::from(MAX_DIMENSION);
    let over = (w / max).max(h / max);
    let k = if over.is_finite() && over > 1.0 { 1.0 / over } else { 1.0 };
    (side(w * k), side(h * k))
}

/// The form's values for a drawing of `points` (its size at 72 pixels to the inch) at [`RESOLUTION`].
pub(crate) fn fields_of(points: (f64, f64)) -> DialogFields {
    let (pw, ph) = points;
    let (width, height) = pair(pw * RESOLUTION / 72.0, ph * RESOLUTION / 72.0);
    DialogFields::from_pairs([
        ("width", FieldValue::Int(width)),
        ("height", FieldValue::Int(height)),
        ("resolution", FieldValue::Number(RESOLUTION)),
        ("mode", FieldValue::Text("rgb".into())),
        ("antiAlias", FieldValue::Bool(true)),
        ("constrain", FieldValue::Bool(true)),
        (POINTS_WIDE, FieldValue::Number(pw)),
        (POINTS_HIGH, FieldValue::Number(ph)),
        (INCHES_WIDE, FieldValue::Number(pw / 72.0)),
        // The page's own size in inches, not the rounded pixels': a new resolution draws the page at that size.
        (INCHES_HIGH, FieldValue::Number(ph / 72.0)),
    ])
}

/// Records the document's size in inches from its pixels and resolution.
fn keep_inches(f: &mut DialogFields) {
    let Some(res) = f.number("resolution").filter(|r| r.is_finite() && *r > 0.0) else { return };
    if let Some(w) = f.int("width") {
        f.set(INCHES_WIDE, FieldValue::Number(w as f64 / res));
    }
    if let Some(h) = f.int("height") {
        f.set(INCHES_HIGH, FieldValue::Number(h as f64 / res));
    }
}

/// The drawing's width over its height.
fn aspect(f: &DialogFields) -> Option<f64> {
    let a = f.number(POINTS_WIDE)? / f.number(POINTS_HIGH)?;
    (a.is_finite() && a > 0.0).then_some(a)
}

fn constrained(f: &DialogFields) -> bool {
    f.bool("constrain").unwrap_or(true)
}

/// A new width: the height follows with Constrain Proportions on.
fn width_changed(f: &mut DialogFields) {
    if constrained(f)
        && let (Some(w), Some(a)) = (f.int("width"), aspect(f))
    {
        let (w, h) = pair(w as f64, w as f64 / a);
        f.set("width", FieldValue::Int(w));
        f.set("height", FieldValue::Int(h));
    }
    keep_inches(f);
}

/// A new height: the width follows with Constrain Proportions on.
fn height_changed(f: &mut DialogFields) {
    if constrained(f)
        && let (Some(h), Some(a)) = (f.int("height"), aspect(f))
    {
        let (w, h) = pair(h as f64 * a, h as f64);
        f.set("width", FieldValue::Int(w));
        f.set("height", FieldValue::Int(h));
    }
    keep_inches(f);
}

/// A new resolution keeps the size in inches: the pixels follow.
fn resolution_changed(f: &mut DialogFields) {
    let Some(res) = f.number("resolution").filter(|r| r.is_finite() && *r > 0.0) else { return };
    if let (Some(w), Some(h)) = (f.number(INCHES_WIDE), f.number(INCHES_HIGH)) {
        let (w, h) = pair(w * res, h * res);
        f.set("width", FieldValue::Int(w));
        f.set("height", FieldValue::Int(h));
    }
}

/// Opens the dialog for the SVG at `path`, whose page is `points` at 72 pixels to the inch.
pub(crate) fn open(app: &mut PhotocraftApp, path: &str, points: (f64, f64)) -> DialogId {
    let captured = json!({"path": path});
    params::open_param_unsaved(app, KIND, fields_of(points), captured, move |fields: &mut DialogFields| {
        ParamDialog::command(KIND, tl!("Open as Smart Object"), rows(points)).values(Bind::bound(fields))
    })
}

/// Opens the dialog for the SVG at `path` (`ui.dialog.open` with `{"kind": "svgSmartObject", "path": …}`).
pub(crate) fn open_path(app: &mut PhotocraftApp, path: &str) -> Result<DialogId, String> {
    let points = page_points(path).ok_or_else(|| format!("{path}: not an SVG file that can be read"))?;
    Ok(open(app, path, points))
}

/// The form's rows.
fn rows(points: (f64, f64)) -> Vec<Param> {
    let (width, height) = pair(points.0 * RESOLUTION / 72.0, points.1 * RESOLUTION / 72.0);
    let max = i64::from(MAX_DIMENSION);
    let modes = MODES.iter().map(|(id, label)| ((*id).to_owned(), Label::from(tl!(label)))).collect();
    vec![
        Param::new("width", tl!("Width:"), ParamKind::int(Some(1), Some(max), width)).unit(UnitKind::Pixels).on_change(width_changed),
        Param::new("height", tl!("Height:"), ParamKind::int(Some(1), Some(max), height)).unit(UnitKind::Pixels).on_change(height_changed),
        Param::new("resolution", tl!("Resolution:"), ParamKind::number(Some(RESOLUTIONS.0), Some(RESOLUTIONS.1), RESOLUTION, 1.0, 3))
            .unit(UnitKind::PixelsPerInch)
            .on_change(resolution_changed),
        Param::new("mode", tl!("Mode:"), ParamKind::choice(modes, Some("rgb".into()))),
        Param::new("antiAlias", tl!("Anti-aliased"), ParamKind::bool(true))
            .disabled()
            .tooltip(tl!("Opening an SVG without anti-aliasing is not available yet")),
        Param::new("constrain", tl!("Constrain Proportions"), ParamKind::bool(true)),
    ]
}

/// The `file.openAsSmartObject` size params OK adds to the path.
pub(crate) fn answer(fields: &DialogFields) -> Value {
    let mode = fields.text("mode").filter(|m| MODES.iter().any(|(id, _)| id == m)).unwrap_or("rgb");
    json!({
        "width": fields.int("width").unwrap_or(1).clamp(1, i64::from(MAX_DIMENSION)),
        "height": fields.int("height").unwrap_or(1).clamp(1, i64::from(MAX_DIMENSION)),
        "resolution": fields.number("resolution").filter(|r| r.is_finite()).unwrap_or(RESOLUTION).clamp(RESOLUTIONS.0, RESOLUTIONS.1),
        "mode": mode,
    })
}

/// OK: opens the file at the size set, as File › Open as Smart Object's tracked open; a failure has File › Open's
/// alert. The dialog has closed by then.
pub(crate) fn run(app: &mut PhotocraftApp, _ctx: &egui::Context, result: ParamResult) {
    let Some(path) = params::captured(app, &result.key)["path"].as_str().map(str::to_owned) else { return };
    if let Err(e) = crate::jobs_ui::start_open_as_smart_object_with(app, &path, None, &answer(&result.fields)) {
        app.open_failed(&path, &e);
    }
    app.sync_views();
}

#[cfg(test)]
#[path = "svg_smart_object_ui_tests.rs"]
mod tests;
