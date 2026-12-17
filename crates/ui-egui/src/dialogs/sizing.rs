//! Image Size and Canvas Size on the dialog host.
//!
//! The framework's forms own the fields, the linked size model and the column conversion. This file
//! builds their values from the document and the preferences, and maps the confirmed result to
//! `image.imageSize` / `image.canvasSize`.

use craft::behavior::{Anchor9, PixelSize};
use craft::ui::contract::Bind;
use craft::ui::dialog::{DialogId, DialogResult, StackDialog, dialog_id};
use craft::ui::patterns::form_dialogs::{
    CanvasExtension, CanvasSize, CanvasSizeResult, CanvasSizeValues, HostedCanvasSize, HostedImageSize, ImageSize, ImageSizeResult, ImageSizeValues, Resample,
};
use craft::ui::runtime::env::{ColumnSize, Label, UnitKind};
use craft::ui::runtime::memory::{SaveKey, saved_value, set_saved_value};
use serde_json::{Value, json};

use crate::PhotocraftApp;

const IMAGE_COMMAND: &str = "image.imageSize";
const CANVAS_COMMAND: &str = "image.canvasSize";

/// The dialog unit of the Units & Rulers preference.
pub(crate) fn pref_unit(u: photocraft_engine::prefs::Unit) -> UnitKind {
    use photocraft_engine::prefs::Unit;
    match u {
        Unit::Pixels => UnitKind::Pixels,
        Unit::Percent => UnitKind::Percent,
        Unit::Inches => UnitKind::Inches,
        Unit::Centimeters => UnitKind::Centimetres,
        Unit::Millimeters => UnitKind::Millimetres,
        Unit::Points => UnitKind::Points,
        Unit::Picas => UnitKind::Picas,
    }
}

/// Image Size resampling for Preferences › General › Image Interpolation.
pub(crate) fn pref_resample(i: photocraft_engine::prefs::Interpolation) -> &'static str {
    use photocraft_engine::prefs::Interpolation;
    match i {
        Interpolation::BicubicAutomatic => "automatic",
        Interpolation::Nearest => "nearest",
        Interpolation::Bilinear => "bilinear",
        Interpolation::Bicubic => "bicubic",
        Interpolation::BicubicSmoother => "bicubicSmoother",
        Interpolation::BicubicSharper => "bicubicSharper",
        Interpolation::PreserveDetails => "preserveDetails",
    }
}

/// The name `image.imageSize` reads a method by.
fn resample_key(method: Resample) -> &'static str {
    match method {
        Resample::Automatic => "automatic",
        Resample::PreserveDetails => "preserveDetails",
        Resample::BicubicSmoother => "bicubicSmoother",
        Resample::BicubicSharper => "bicubicSharper",
        Resample::Bicubic => "bicubic",
        Resample::NearestNeighbor => "nearest",
        Resample::Bilinear => "bilinear",
        Resample::Lanczos => "lanczos",
        // The enum is non-exhaustive: a method added later falls back to the preference default.
        _ => "automatic",
    }
}

/// The method an engine name stands for, through the one name table.
fn resample_from_key(key: &str) -> Option<Resample> {
    Resample::ALL.into_iter().find(|method| resample_key(*method) == key)
}

/// The method the Image Interpolation preference opens the dialog with.
fn resample_of(i: photocraft_engine::prefs::Interpolation) -> Resample {
    resample_from_key(pref_resample(i)).unwrap_or(Resample::Automatic)
}

/// The anchor name `image.canvasSize` reads.
fn anchor_key(anchor: Anchor9) -> &'static str {
    match anchor {
        Anchor9::TopLeft => "topLeft",
        Anchor9::Top => "top",
        Anchor9::TopRight => "topRight",
        Anchor9::Left => "left",
        Anchor9::Centre => "center",
        Anchor9::Right => "right",
        Anchor9::BottomLeft => "bottomLeft",
        Anchor9::Bottom => "bottom",
        Anchor9::BottomRight => "bottomRight",
        _ => "center",
    }
}

/// The `extensionColor` parameter of a canvas extension.
fn extension_param(extension: &CanvasExtension) -> Value {
    let hex = |rgb: [f32; 3]| {
        let byte = |c: f32| (c.clamp(0.0, 1.0) * 255.0).round() as u8;
        format!("#{:02x}{:02x}{:02x}", byte(rgb[0]), byte(rgb[1]), byte(rgb[2]))
    };
    match extension {
        CanvasExtension::Foreground => json!("foreground"),
        CanvasExtension::Background => json!("background"),
        CanvasExtension::White => json!("white"),
        CanvasExtension::Black => json!("black"),
        CanvasExtension::Gray => json!(hex([0.5; 3])),
        CanvasExtension::Other(rgb) => json!(hex(*rgb)),
        CanvasExtension::Transparent => json!("transparent"),
        _ => json!("background"),
    }
}

/// What Canvas Size keeps from its last OK (#14581): Relative, the unit, and the ruler unit then, so a change of the
/// ruler units since makes the next opening use the new ruler unit.
const CANVAS_KEPT: &str = "photocraft.image.canvasSize.kept";
/// The extension colour of the last Canvas Size run, with or without the dialog (#14581).
const CANVAS_EXTENSION: &str = "photocraft.image.canvasSize.extensionColor";

/// The `extensionColor` a Canvas Size run uses: the parameter, or the Background when it is absent or null, as the
/// engine does (CodeRabbit on #16146).
pub(crate) fn canvas_extension_of_params(params: &Value) -> Value {
    params.get("extensionColor").filter(|v| !v.is_null()).cloned().unwrap_or_else(|| json!("background"))
}

/// The `extensionColor` of a successful Canvas Size run, for the next opening.
pub(crate) fn note_canvas_extension(app: &PhotocraftApp, color: Value) {
    if extension_of(&color).is_some() {
        set_saved_value::<Option<Value>>(app.ctx(), &SaveKey::named(CANVAS_EXTENSION), Some(color));
    }
}

/// The canvas extension an `extensionColor` value names: a name, or `#rrggbb` (mid grey is Gray).
fn extension_of(color: &Value) -> Option<CanvasExtension> {
    let name = color.as_str()?;
    Some(match name {
        "foreground" => CanvasExtension::Foreground,
        "background" => CanvasExtension::Background,
        "white" => CanvasExtension::White,
        "black" => CanvasExtension::Black,
        "gray" => CanvasExtension::Gray,
        "transparent" => CanvasExtension::Transparent,
        hex => {
            let hex = hex.strip_prefix('#')?;
            if hex.len() != 6 {
                return None;
            }
            let byte = |i: usize| u8::from_str_radix(hex.get(i..i + 2)?, 16).ok();
            let rgb = [byte(0)?, byte(2)?, byte(4)?];
            if rgb == [128, 128, 128] { CanvasExtension::Gray } else { CanvasExtension::Other(rgb.map(|b| f32::from(b) / 255.0)) }
        }
    })
}

/// Keeps a confirmed Canvas Size's Relative and unit, with the ruler unit they were picked under.
fn keep_canvas(app: &PhotocraftApp, r: &CanvasSizeResult) {
    let ruler = format!("{:?}", app.session.prefs().units_and_rulers.rulers);
    let kept = json!({"relative": r.relative, "unit": r.unit, "ruler": ruler});
    set_saved_value::<Option<Value>>(app.ctx(), &SaveKey::named(CANVAS_KEPT), Some(kept));
}

/// Canvas Size's opening values with what was kept applied: Relative, the unit unless the ruler units changed since,
/// and the last run's extension colour, except Transparent on a document with a Background (the dialog lists it only
/// for documents without one). The anchor always opens at the centre.
fn kept_canvas(app: &PhotocraftApp, mut values: CanvasSizeValues, has_background: bool) -> CanvasSizeValues {
    let ctx = app.ctx();
    if let Some(kept) = saved_value::<Option<Value>>(ctx, &SaveKey::named(CANVAS_KEPT)) {
        if let Some(on) = kept["relative"].as_bool() {
            values = values.relative(on);
        }
        let ruler = format!("{:?}", app.session.prefs().units_and_rulers.rulers);
        if kept["ruler"].as_str() == Some(ruler.as_str())
            && let Ok(unit) = serde_json::from_value::<UnitKind>(kept["unit"].clone())
        {
            values = values.unit(unit);
        }
    }
    if let Some(extension) = saved_value::<Option<Value>>(ctx, &SaveKey::named(CANVAS_EXTENSION)).as_ref().and_then(extension_of)
        && !(has_background && matches!(extension, CanvasExtension::Transparent))
    {
        values = values.extension(extension);
    }
    values
}

/// What Canvas Size records beyond the form's result, read while its fields are still available.
#[derive(Default)]
pub(crate) struct CanvasRecord {
    /// The percentages to record; `None` while the fields don't show percentages.
    percent: Option<CanvasPercent>,
    /// The values the dialog opened with, which Reset puts back, and their percentages.
    opening: Option<(CanvasSizeValues, Option<CanvasPercent>)>,
    /// The canvas a relative step reopened on: its answer stays relative while Relative stays on.
    relative_step: Option<PixelSize>,
    /// The reopened step names Gray, which keeps that name while Gray stays chosen.
    gray_step: bool,
}

#[derive(Clone, Copy)]
struct CanvasPercent {
    relative: bool,
    sides: [f64; 2],
}

/// Whether `command` is Image Size or Canvas Size.
pub fn is_sizing(command: &str) -> bool {
    matches!(command, IMAGE_COMMAND | CANVAS_COMMAND)
}

/// The bytes a pixel of the flat image takes, for Image Size's "Image Size:" readout (#14768): the mode's colour
/// channels at the document's depth, no alpha, whatever the layers store. An Indexed image is one index channel and a
/// Bitmap one 1-bit channel, though both are stored expanded for editing. A Multichannel image counts its inks; with
/// none it counts the mode's channels.
fn flat_bytes_per_pixel(d: &photocraft_doc::Document) -> f64 {
    use photocraft_color::ColorMode;
    match d.mode {
        ColorMode::Bitmap => 1.0 / 8.0,
        ColorMode::Indexed => 1.0,
        ColorMode::Multichannel => {
            let inks = d.channels.iter().filter(|c| c.spot.is_some()).count();
            (if inks == 0 { d.mode.color_channels() } else { inks } * d.depth.bytes()) as f64
        }
        mode => (mode.color_channels() * d.depth.bytes()) as f64,
    }
}

/// Opens Image Size or Canvas Size for the active document; `None` without one.
pub(crate) fn open(app: &mut PhotocraftApp, command: &str) -> Option<DialogId> {
    open_with(app, command, &Value::Null)
}

/// [`open`] with the size in pixels and any recorded Image Size options.
pub(crate) fn open_with(app: &mut PhotocraftApp, command: &str, params: &Value) -> Option<DialogId> {
    let prefs = app.session.prefs();
    let ur = &prefs.units_and_rulers;
    let seeded = params.get("width").is_some() || params.get("height").is_some() || params.get("units").is_some();
    let percent = command == CANVAS_COMMAND && params.get("units").and_then(Value::as_str) == Some("percent");
    let unit = if percent {
        UnitKind::Percent
    } else if seeded {
        UnitKind::Pixels
    } else {
        pref_unit(ur.rulers)
    };
    let points = ur.point_size.per_inch();
    let columns = ColumnSize::new(ur.column_width, ur.gutter);
    let interpolation = prefs.general.image_interpolation;
    let d = &app.session.active()?.doc;
    let size = PixelSize::new(d.size.width, d.size.height);
    let dpi = f64::from(d.resolution_dpi);
    let bytes_per_pixel = flat_bytes_per_pixel(d);
    let id = if command == IMAGE_COMMAND {
        // Indexed Color resamples with Nearest Neighbor only, as the command does (#6019).
        let indexed = d.mode == photocraft_color::ColorMode::Indexed;
        let mut method = resample_of(interpolation);
        if indexed && method != Resample::Automatic {
            method = Resample::NearestNeighbor;
        }
        let methods = if indexed { vec![Resample::Automatic, Resample::NearestNeighbor] } else { Vec::new() };
        let values = ImageSizeValues::new(size).pixels_per_inch(dpi).points_per_inch(points).unit(unit).method(method).column_size(columns);
        app.framework.dialogs.open(HostedImageSize::new(values, move |values: Bind<'_, ImageSizeValues>| {
            ImageSize::new(values).methods(methods.clone()).bytes_per_pixel(bytes_per_pixel)
        }))
    } else {
        let has_background = d.background().is_some();
        let mut values =
            CanvasSizeValues::new(size).pixels_per_inch(dpi).points_per_inch(points).unit(unit).has_background(has_background).column_size(columns);
        let mut record = CanvasRecord::default();
        if seeded {
            // Relative comes before the sizes, so seeded sizes are read as changes.
            let relative = params.get("relative").and_then(Value::as_bool).unwrap_or(false);
            let anchor = params.get("anchor").and_then(Value::as_str).and_then(|key| Anchor9::ALL.into_iter().find(|anchor| anchor_key(*anchor) == key));
            let color = params.get("extensionColor").filter(|color| !color.is_null());
            let extension = if has_background { color.and_then(extension_of).unwrap_or(CanvasExtension::Background) } else { CanvasExtension::Transparent };
            values = values.relative(relative).anchor(anchor.unwrap_or(Anchor9::Centre)).extension(extension);
            record = CanvasRecord { relative_step: relative.then_some(size), gray_step: color.and_then(Value::as_str) == Some("gray"), ..record };
        } else {
            // The menu opens on what the last OK and run kept (#14581).
            values = kept_canvas(app, values, has_background);
        }
        app.canvas_size_record = record;
        app.framework
            .dialogs
            .open(HostedCanvasSize::new(values, move |values: Bind<'_, CanvasSizeValues>| CanvasSize::new(values).bytes_per_pixel(bytes_per_pixel)).held_ok())
    };
    seed(app, id, command == IMAGE_COMMAND, params);
    if let Some(dialog) = app.framework.dialogs.get_by_id::<HostedCanvasSize>(id) {
        app.canvas_size_record.opening = Some((dialog.values().clone(), app.canvas_size_record.percent));
    }
    Some(id)
}

/// Sets the recorded fields of `params` on the dialog `id`. A value the dialog refuses leaves the opening one.
fn seed(app: &mut PhotocraftApp, id: DialogId, image: bool, params: &Value) {
    let ctx = app.ctx().clone();
    // Resample first: it decides which fields take input.
    let keys: &[&str] = if image { &["resample", "resolution", "width", "height", "scaleStyles"] } else { &["width", "height"] };
    for key in keys {
        let Some(value) = params.get(*key).filter(|value| !value.is_null() || *key == "resample") else { continue };
        let value = match (*key, value.as_str()) {
            ("resample", Some("none")) => Value::Null,
            ("resample", Some(name)) => resample_from_key(name).and_then(|m| serde_json::to_value(m).ok()).unwrap_or_else(|| value.clone()),
            _ => value.clone(),
        };
        if app.framework.dialogs.set_json_field(&ctx, id, key, value).is_ok() && !image {
            remember_canvas_fields(app, id, Some(key));
        }
    }
}

/// The form keeps only the last typed value. On editing the other row it displays
/// the first as a percentage of rounded pixels. Keep the original input while it
/// still explains that readout, including a zero or negative input clamped to 1 px.
pub(crate) fn remember_canvas_fields(app: &mut PhotocraftApp, id: DialogId, edited: Option<&str>) {
    let Some(dialog) = app.framework.dialogs.get_by_id::<HostedCanvasSize>(id) else { return };
    // Reset puts the opening values back without typing, so their percentages apply again.
    let previous = match &app.canvas_size_record.opening {
        Some((values, percent)) if values == dialog.values() => *percent,
        _ => app.canvas_size_record.percent,
    };
    app.canvas_size_record.percent = dialog.json_fields().and_then(|fields| {
        for name in ["widthUnit", "unit"] {
            if serde_json::from_value::<UnitKind>(fields[name].clone()).ok()? != UnitKind::Percent {
                return None;
            }
        }
        let relative = fields["relative"].as_bool()?;
        let size = app.session.active()?.doc.size;
        let shown = [fields["width"].as_f64()?, fields["height"].as_f64()?];
        let axis = |name: &str, index: usize, extent: u32| {
            let extent = f64::from(extent);
            let mut value = shown[index];
            if let Some(previous) = previous {
                // Ticking or clearing Relative keeps the input, read as a change or as a size.
                let kept = previous.sides[index]
                    + match (previous.relative, relative) {
                        (false, true) => -100.0,
                        (true, false) => 100.0,
                        _ => 0.0,
                    };
                if value != kept {
                    let typed = kept * extent / 100.0;
                    let pixels = if relative { extent + typed } else { typed };
                    let pixels = pixels.round().clamp(1.0, f64::from(photocraft_format::MAX_CANVAS_SIDE));
                    let readout = if relative { (pixels - extent) / extent * 100.0 } else { pixels / extent * 100.0 };
                    if value == readout {
                        // Both readouts can change together. The form remembers which row was
                        // typed last. Reapplying that input to a copy leaves its values identical,
                        // whereas editing the rounded row changes the form's typed row.
                        let typed_here = edited.map_or_else(
                            || {
                                let mut copy = HostedCanvasSize::new(dialog.values().clone(), |values: Bind<'_, CanvasSizeValues>| CanvasSize::new(values));
                                copy.set_json_field(app.ctx(), name, fields[name].clone()).is_ok() && copy.values() == dialog.values()
                            },
                            |field| field == name,
                        );
                        if !typed_here {
                            value = kept;
                        }
                    }
                }
            }
            // An absolute percentage must be positive. This produces one pixel even
            // at the maximum supported size and clamps to one on every smaller canvas.
            if relative || value > 0.0 { value } else { 100.0 / f64::from(photocraft_format::MAX_CANVAS_SIDE) }
        };
        Some(CanvasPercent { relative, sides: [axis("width", 0, size.width), axis("height", 1, size.height)] })
    });
}

/// Read the Canvas Size fields before the hosted dialog closes. During action editing,
/// a stale step, changed document or denied size leaves the editor open.
fn answer_held(app: &mut PhotocraftApp) {
    let id = dialog_id(HostedImageSize::KEY);
    if let Some(result) = app.framework.dialogs.get_mut_by_id::<HostedImageSize>(id).and_then(HostedImageSize::take_ok) {
        let answer = crate::actions::check_editor(app, id, IMAGE_COMMAND, &image_params(app, &result));
        if let Some(dialog) = app.framework.dialogs.get_mut_by_id::<HostedImageSize>(id) {
            dialog.answer_ok(answer.map_err(Label::from));
        }
    }
    let id = dialog_id(HostedCanvasSize::KEY);
    if let Some(result) = app.framework.dialogs.get_mut_by_id::<HostedCanvasSize>(id).and_then(HostedCanvasSize::take_ok) {
        let answer = crate::actions::check_editor(app, id, CANVAS_COMMAND, &canvas_params(&result, &app.canvas_size_record));
        if let Some(dialog) = app.framework.dialogs.get_mut_by_id::<HostedCanvasSize>(id) {
            dialog.answer_ok(answer.map_err(Label::from));
        }
    }
}

/// Runs the answer of Image Size or Canvas Size, when one finished this pass.
pub(crate) fn take(app: &mut PhotocraftApp, _ctx: &egui::Context) {
    remember_canvas_fields(app, dialog_id(HostedCanvasSize::KEY), None);
    answer_held(app);
    if let Some(result) = app.framework.dialogs.take::<HostedImageSize>() {
        let params = match result {
            DialogResult::Ok(r) => Some(image_params(app, &r)),
            _ => None,
        };
        // One dialog of each type is open at a time, so its key names the dialog a paused playback holds.
        finish(app, dialog_id(HostedImageSize::KEY), IMAGE_COMMAND, params);
    }
    if let Some(result) = app.framework.dialogs.take::<HostedCanvasSize>() {
        let params = match result {
            DialogResult::Ok(r) => {
                keep_canvas(app, &r);
                Some(canvas_params(&r, &app.canvas_size_record))
            }
            _ => None,
        };
        app.canvas_size_record = CanvasRecord::default();
        finish(app, dialog_id(HostedCanvasSize::KEY), CANVAS_COMMAND, params);
    }
}

/// The `image.imageSize` parameters of a result. While the resolution is the opening one the
/// document keeps its own, which may lie outside the dialog's range (#9260).
fn image_params(app: &PhotocraftApp, r: &ImageSizeResult) -> Value {
    let own = app.session.active().map(|st| f64::from(st.doc.resolution_dpi));
    let resolution = if r.resolution_changed { r.pixels_per_inch } else { own.unwrap_or(r.pixels_per_inch) };
    json!({
        "width": r.size.width,
        "height": r.size.height,
        "resolution": resolution,
        "resample": r.resample.map_or("none", resample_key),
        "scaleStyles": r.scale_styles,
    })
}

/// The `image.canvasSize` parameters of a result. The size is absolute, except for percentages
/// and for a reopened relative step.
fn canvas_params(r: &CanvasSizeResult, record: &CanvasRecord) -> Value {
    let extension = if record.gray_step && r.extension == CanvasExtension::Gray { json!("gray") } else { extension_param(&r.extension) };
    let mut params = json!({
        "width": r.size.width,
        "height": r.size.height,
        "relative": false,
        "anchor": anchor_key(r.anchor),
        "extensionColor": extension,
    });
    if let Some(CanvasPercent { relative, sides: [width, height] }) = record.percent {
        params["units"] = json!("percent");
        params["relative"] = json!(relative);
        params["width"] = json!(width);
        params["height"] = json!(height);
    } else if let Some(from) = record.relative_step.filter(|_| r.relative) {
        params["relative"] = json!(true);
        params["width"] = json!(i64::from(r.size.width) - i64::from(from.width));
        params["height"] = json!(i64::from(r.size.height) - i64::from(from.height));
    }
    params
}

/// Runs `command` with `params` (`None`: the dialog was cancelled), then continues or abandons the
/// paused playback that opened the dialog.
fn finish(app: &mut PhotocraftApp, id: DialogId, command: &str, params: Option<Value>) {
    // The editor Record Again opened answers the step it was opened for, not a new run of the command.
    if crate::actions::record_again::owns_dialog(app, id) {
        match params {
            Some(params) => {
                if let Err(e) = crate::actions::record_again::confirm(app, id, command, params) {
                    app.ui.status = e;
                    app.ui.status_error = true;
                }
            }
            None => crate::actions::record_again::cancel(app, id),
        }
        return;
    }
    let token = crate::actions::token_of(app, id);
    let abandon = |app: &mut PhotocraftApp| {
        if let Some(token) = token {
            crate::actions::abandoned(app, token);
        }
    };
    let Some(params) = params else {
        abandon(app);
        return;
    };
    match crate::actions::run_step_dialog(app, id, command, params) {
        Ok(_) => {
            if let Some(token) = token
                && let Err(e) = crate::actions::resume(app, token)
            {
                app.ui.status = e;
                app.ui.status_error = true;
            }
        }
        Err(e) => {
            app.ui.status = e;
            app.ui.status_error = true;
            abandon(app);
        }
    }
}

#[cfg(test)]
mod canvas_extension_greyed_tests;
#[cfg(test)]
mod canvas_size_readout_tests;
#[cfg(test)]
mod tests;

#[cfg(test)]
#[path = "image_size_scale_styles_tests.rs"]
mod image_size_scale_styles_tests;

#[cfg(test)]
mod canvas_sticky_tests;
