//! Image Size and Canvas Size on the dialog host.
//!
//! The framework's forms own the fields, the linked size model and the column conversion. This file
//! builds their values from the document and the preferences, and maps the confirmed result to
//! `image.imageSize` / `image.canvasSize`.

use craft::behavior::{Anchor9, PixelSize};
use craft::ui::contract::Bind;
use craft::ui::dialog::{DialogId, DialogResult, dialog_id};
use craft::ui::patterns::form_dialogs::{
    CanvasExtension, CanvasSize, CanvasSizeResult, CanvasSizeValues, HostedCanvasSize, HostedImageSize, ImageSize, ImageSizeResult, ImageSizeValues, Resample,
    TypedSide,
};
use craft::ui::runtime::env::{ColumnSize, Label, UnitKind};
use craft::ui::runtime::memory::{SaveKey, saved_value, set_saved_value};
use serde_json::{Value, json};

use crate::PhotocraftApp;

const IMAGE_COMMAND: &str = "image.imageSize";
const CANVAS_COMMAND: &str = "image.canvasSize";
/// Whether the open Image Size reopened a `keepPrintSize` step: OK keeps that step's intent though this image may
/// already be at the step's resolution, so that nothing changes here (#11722).
const KEEP_PRINT_SIZE: &str = "photocraft.image.imageSize.keepPrintSize";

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
        // The engine's named Gray, not `#808080`: they differ on 32-bit and Indexed documents.
        CanvasExtension::Gray => json!("gray"),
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

/// The canvas extension an `extensionColor` value names: a name, or `#rrggbb` (an Other colour, even mid grey).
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
            CanvasExtension::Other(rgb.map(|b| f32::from(b) / 255.0))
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
    let params = &recorded_pixels(command, params, &app.session.active()?.doc);
    let percent = (command == IMAGE_COMMAND && recorded_percent(params).is_some())
        || (command == CANVAS_COMMAND && params.get("units").and_then(Value::as_str) == Some("percent"));
    let seeded = params.get("width").is_some() || params.get("height").is_some() || percent || (command == CANVAS_COMMAND && params.get("relative").is_some());
    // A recorded size is in pixels, whatever the ruler unit; a recorded percentage in percent. A step whose pixels
    // follow its resolution opens in inches, where a new resolution moves the pixels; one that sets the resolution
    // alone opens in pixels, where it doesn't (#11722).
    let keep_print_size = params.get("keepPrintSize").and_then(Value::as_bool) == Some(true);
    let resolution_only = params.get("resolution").is_some();
    let unit = match pref_unit(ur.rulers) {
        _ if percent => UnitKind::Percent,
        _ if seeded => UnitKind::Pixels,
        UnitKind::Pixels | UnitKind::Percent if keep_print_size => UnitKind::Inches,
        _ if resolution_only && !keep_print_size => UnitKind::Pixels,
        unit => unit,
    };
    let points = ur.point_size.per_inch();
    let columns = ColumnSize::new(ur.column_width, ur.gutter);
    let interpolation = prefs.general.image_interpolation;
    if command == IMAGE_COMMAND {
        app.ctx().data_mut(|data| data.insert_temp(egui::Id::unique(KEEP_PRINT_SIZE), keep_print_size));
    }
    let d = &app.session.active()?.doc;
    let size = PixelSize::new(d.size.width, d.size.height);
    let dpi = f64::from(d.resolution_dpi);
    let bytes_per_pixel = flat_bytes_per_pixel(d);
    let id = if command == IMAGE_COMMAND {
        // Indexed Color and Bitmap resample with Nearest Neighbor only, as the command does (#6019, #14791).
        let nearest_only = matches!(d.mode, photocraft_color::ColorMode::Indexed | photocraft_color::ColorMode::Bitmap);
        let mut method = resample_of(interpolation);
        if nearest_only && method != Resample::Automatic {
            method = Resample::NearestNeighbor;
        }
        let methods = if nearest_only { vec![Resample::Automatic, Resample::NearestNeighbor] } else { Vec::new() };
        let values = ImageSizeValues::new(size).pixels_per_inch(dpi).points_per_inch(points).unit(unit).method(method).column_size(columns);
        app.framework.dialogs.open(HostedImageSize::new(values, move |values: Bind<'_, ImageSizeValues>| {
            ImageSize::new(values).methods(methods.clone()).bytes_per_pixel(bytes_per_pixel)
        }))
    } else {
        let has_background = d.background().is_some();
        let mut values =
            CanvasSizeValues::new(size).pixels_per_inch(dpi).points_per_inch(points).unit(unit).has_background(has_background).column_size(columns);
        let relative = params.get("relative").and_then(Value::as_bool).unwrap_or(false);
        // A recorded step opens on its own values; the menu on what the last OK and run kept (#14581).
        if !seeded {
            values = kept_canvas(app, values, has_background);
        } else {
            values = values.relative(relative);
        }
        if let Some(anchor) = params.get("anchor").and_then(Value::as_str).and_then(anchor_from_key) {
            values = values.anchor(anchor);
        }
        if let Some(extension) = params.get("extensionColor").and_then(extension_of)
            && !(has_background && matches!(extension, CanvasExtension::Transparent))
        {
            values = values.extension(extension);
        }
        app.canvas_size_record = CanvasRecord { relative_step: relative.then_some(size), ..CanvasRecord::default() };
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

/// The percentage a step without a side scales both sides by (an explicit side wins, as in the command).
fn recorded_percent(params: &Value) -> Option<&Value> {
    params.get("percent").filter(|value| value.is_number() && params.get("width").is_none() && params.get("height").is_none())
}

/// Resolve Image Size points and mixed percentages. Canvas Size opens in the recorded units.
fn recorded_pixels(command: &str, params: &Value, d: &photocraft_doc::Document) -> Value {
    if command != IMAGE_COMMAND {
        return params.clone();
    }
    let Some(object) = params.as_object() else { return params.clone() };
    let mut p = object.clone();
    let side = |key: &str| p.get(key).and_then(Value::as_f64).filter(|v| v.is_finite());
    let (ow, oh) = (f64::from(d.size.width), f64::from(d.size.height));
    let units = p.get("units").and_then(Value::as_str);
    let (w, h) = {
        let (mut w, mut h) = (side("width"), side("height"));
        // A side alone, a percentage alone or Keep Print Size stays as typed: the dialog opens on it in its own unit,
        // and OK records it again (#11722). Points and a percentage beside one side resolve to pixels.
        if units != Some("pt") && (w.is_some() == h.is_some() || side("percent").is_none()) {
            return params.clone();
        }
        if units == Some("pt") {
            // Without resampling the command ignores the sides; points are 1/72 inch at this document's resolution.
            let scale = f64::from(d.resolution_dpi) / 72.0;
            let resample = p.get("resample").and_then(Value::as_str) != Some("none");
            w = w.filter(|_| resample).map(|v| v * scale);
            h = h.filter(|_| resample).map(|v| v * scale);
        }
        if let Some(pc) = side("percent").filter(|pc| *pc > 0.0) {
            w = w.or(Some(ow * pc / 100.0));
            h = h.or(Some(oh * pc / 100.0));
        }
        // A missing side keeps the aspect ratio, from the other side before rounding, as the command derives it.
        match (w, h) {
            (Some(w), None) => (Some(w), Some(w * oh / ow.max(1.0))),
            (None, Some(h)) => (Some(h * ow / oh.max(1.0)), Some(h)),
            sides => sides,
        }
    };
    for key in ["width", "height", "percent", "units", "relative"] {
        p.remove(key);
    }
    for (key, v) in [("width", w), ("height", h)] {
        if let Some(v) = v {
            p.insert(key.into(), json!(v.round().clamp(1.0, 300_000.0)));
        }
    }
    Value::Object(p)
}

/// The anchor an `image.canvasSize` anchor name stands for.
fn anchor_from_key(key: &str) -> Option<Anchor9> {
    [
        Anchor9::TopLeft,
        Anchor9::Top,
        Anchor9::TopRight,
        Anchor9::Left,
        Anchor9::Centre,
        Anchor9::Right,
        Anchor9::BottomLeft,
        Anchor9::Bottom,
        Anchor9::BottomRight,
    ]
    .into_iter()
    .find(|anchor| anchor_key(*anchor) == key)
}

/// Sets the recorded fields of `params` on the dialog `id`. A value the dialog refuses leaves the opening one.
fn seed(app: &mut PhotocraftApp, id: DialogId, image: bool, params: &Value) {
    let ctx = app.ctx().clone();
    // Resample first: it decides which fields take input.
    let keys: &[&str] = if image { &["resample", "constrain", "resolution", "width", "height", "scaleStyles"] } else { &["width", "height"] };
    // A step with both sides is a fixed size: with the sides linked, the height would move the width again, and OK
    // would record the height alone. A percentage is typed into the Width, which the dialog opened in percent.
    let both = params.get("width").is_some() && params.get("height").is_some();
    let percent = recorded_percent(params).filter(|_| image);
    for key in keys {
        let value = match *key {
            "constrain" if image && both => Some(Value::Bool(false)),
            "width" => params.get("width").or(percent).cloned(),
            key => params.get(key).cloned(),
        };
        let Some(value) = value.filter(|v| !v.is_null() || *key == "resample") else { continue };
        let value = match (*key, value.as_str()) {
            ("resample", Some("none")) => Value::Null,
            ("resample", Some(name)) => resample_from_key(name).and_then(|m| serde_json::to_value(m).ok()).unwrap_or_else(|| value.clone()),
            _ => value.clone(),
        };
        let typed = value.as_f64();
        if app.framework.dialogs.set_json_field(&ctx, id, key, value).is_ok() && !image {
            remember_canvas_fields(app, id, typed.map(|value| (*key, value)));
        }
    }
}

/// The form keeps only the last typed value. On editing the other row it displays
/// the first as a percentage of rounded pixels. Keep the original input while it
/// still explains that readout, including a zero or negative input clamped to 1 px.
pub(crate) fn remember_canvas_fields(app: &mut PhotocraftApp, id: DialogId, edited: Option<(&str, f64)>) {
    use craft::ui::dialog::StackDialog as _;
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
            let mut value = edited.filter(|(field, _)| *field == name).map_or(shown[index], |(_, typed)| typed);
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
                            |(field, _)| field == name,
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
///
/// The size is what the user asked for, so that a recorded step does the same to an image of another size (#11722,
/// #15451, #11721): with the sides linked, the side typed alone (its pixels) or the percentage typed; `keepPrintSize`
/// when the pixels only followed a new resolution, or a reopened `keepPrintSize` step was confirmed unchanged; no size
/// and Resample off when the size stayed (an action file states a resolution alone that way). Otherwise both sides.
fn image_params(app: &PhotocraftApp, r: &ImageSizeResult) -> Value {
    let doc = app.session.active().map(|st| (st.doc.size, f64::from(st.doc.resolution_dpi)));
    let own = doc.map(|(_, dpi)| dpi);
    let resolution = if r.resolution_changed { r.pixels_per_inch } else { own.unwrap_or(r.pixels_per_inch) };
    let mut params = json!({
        "resolution": resolution,
        "resample": r.resample.map_or("none", resample_key),
        "scaleStyles": r.scale_styles,
    });
    let kept_print_size = app.ctx().data(|data| data.get_temp::<bool>(egui::Id::unique(KEEP_PRINT_SIZE))).unwrap_or(false);
    let same = |size: photocraft_doc::Size| (size.width, size.height) == (r.size.width, r.size.height);
    let size = match (r.linked && r.resample.is_some(), r.typed, doc) {
        (true, Some(TypedSide { unit: UnitKind::Percent, value, .. }), _) => json!({"percent": value}),
        (true, Some(TypedSide { width: true, .. }), _) => json!({"width": r.size.width}),
        (true, Some(_), _) => json!({"height": r.size.height}),
        (true, None, Some((size, dpi))) if r.resolution_changed && follows_resolution(size, dpi, r) => json!({"keepPrintSize": true}),
        (true, None, Some((size, _))) if kept_print_size && same(size) => json!({"keepPrintSize": true}),
        (_, None, Some((size, _))) if same(size) => json!({"resample": "none"}),
        _ => json!({"width": r.size.width, "height": r.size.height}),
    };
    if let (Some(params), Value::Object(size)) = (params.as_object_mut(), size) {
        params.extend(size);
    }
    params
}

/// Whether `r`'s size is `size` at `dpi` scaled to `r`'s resolution: the print size kept, as Image Size does in a
/// physical unit with Resample on.
fn follows_resolution(size: photocraft_doc::Size, dpi: f64, r: &ImageSizeResult) -> bool {
    let scaled = |side: u32| (f64::from(side) * r.pixels_per_inch / dpi.max(1.0)).round();
    scaled(size.width) == f64::from(r.size.width) && scaled(size.height) == f64::from(r.size.height)
}

/// The `image.canvasSize` parameters of a result. The size is absolute, except for percentages
/// and for a reopened relative step.
fn canvas_params(r: &CanvasSizeResult, record: &CanvasRecord) -> Value {
    let extension = extension_param(&r.extension);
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
#[path = "image_size_resample_by_mode_tests.rs"]
mod image_size_resample_by_mode_tests;

#[cfg(test)]
#[path = "image_size_scale_styles_tests.rs"]
mod image_size_scale_styles_tests;

#[cfg(test)]
#[path = "number_field_letters_layers_image_size_tests.rs"]
mod number_field_letters_layers_image_size_tests;

#[cfg(test)]
mod canvas_sticky_tests;
