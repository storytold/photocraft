//! Layer Comps to Files' Include ICC Profile and per-type options (#13949): a checkbox below File Type, ticked and
//! shown for every type, then a "<Type> Options:" section with the chosen type's settings and the reference
//! application's defaults. Each type keeps its own settings (its own rows, keyed `<type>.<param>`), so switching the
//! type and back keeps them; the command gets the plain params of the chosen type only.
//!
//! The editor of a recorded step (Record Again, or playback with the step's dialog on) has rows for the plain params the
//! step holds ([`recorded`]), so OK sends no option the step lacks.

use super::{DialogFields, Label, Param, ParamKind, Value, artboard_formats, folder, opts};
use craft::ui::value_drag::SliderScale;
use serde_json::Map;

/// The File Type values with options, as the form's `format` choice holds them.
const KINDS: [&str; 8] = ["bmp", "jpg", "pdf", "psd", "tga", "tiff", "png8", "png24"];

fn quality_row(key: impl Into<String>) -> Param {
    Param::new(key, tl!("Quality"), ParamKind::range(0.0, 12.0, 8.0, SliderScale::Linear)).decimals(1)
}

/// The reference application's choices; the ones the encoders can't write yet (16-bit BMP and Targa, JPEG compression
/// in a TIFF) show greyed, so the dialog never sends a choice the command refuses.
fn depth_row(key: impl Into<String>) -> Param {
    Param::new(key, tl!("Depth"), ParamKind::radio(opts(&[("16", tl!("16bit")), ("24", tl!("24bit")), ("32", tl!("32bit"))]), Some("24".to_owned())))
        .disabled_option("16", tl!("Not available yet"))
}

fn encoding_row(key: impl Into<String>) -> Param {
    Param::new(key, tl!("Encoding"), ParamKind::radio(opts(&[("zip", tl!("ZIP")), ("jpeg", tl!("JPEG"))]), Some("jpeg".to_owned())))
}

fn compression_row(key: impl Into<String>) -> Param {
    let compression = opts(&[("none", tl!("None")), ("lzw", tl!("LZW")), ("zip", tl!("ZIP")), ("jpeg", tl!("JPEG"))]);
    Param::new(key, tl!("Image Compression"), ParamKind::choice(compression, Some("none".to_owned()))).disabled_option("jpeg", tl!("Not available yet"))
}

/// The rows and opening values of a recorded step's editor: a row for each plain param of `step`, and Destination,
/// which the command needs. A param without a row (`comps`), and a value its row can't hold (a quality past 12), goes
/// to the command as it was recorded.
pub(super) fn recorded(step: &Map<String, Value>) -> (Vec<Param>, DialogFields) {
    let mut formats = artboard_formats();
    // A step may name a type the dialog's list lacks (`png`, `jpeg`, `targa`): the list takes it, so it is kept.
    if let Some(format) = step.get("format").and_then(Value::as_str)
        && !formats.iter().any(|(id, _)| id == format)
    {
        formats.push((format.to_owned(), Label::from(format.to_owned())));
    }
    let bool_row = |key: &str, label: &'static str| Param::new(key, label, ParamKind::bool(false));
    let mut rows = vec![
        folder("dir", tl!("Destination"), ""),
        Param::new("prefix", tl!("File Name Prefix"), ParamKind::text("")),
        bool_row("index", tl!("File Name Prefix:")),
        bool_row("selectedOnly", tl!("Selected Layer Comps Only")),
        Param::new("format", tl!("File Type:"), ParamKind::choice(formats, None)),
        bool_row("iccProfile", tl!("Include ICC Profile")),
        quality_row("quality"),
        encoding_row("encoding"),
        bool_row("maximizeCompatibility", tl!("Maximize Compatibility")),
        compression_row("tiffCompression"),
        bool_row("tiffLayers", tl!("Tiff Layers")),
        bool_row("transparency", tl!("Transparency")),
        bool_row("pngInterlaced", tl!("Interlaced")),
    ];
    rows.retain(|row| row.key == "dir" || step.get(&row.key).is_some_and(|value| crate::filter_dialog::field_for(row, value).is_some()));
    // The two depths share a label, so each keeps its type's title. They come last: a section runs to the next one.
    for (key, title) in [("bmpBits", tl!("BMP Options:")), ("tgaBits", tl!("Targa Options:"))] {
        let row = depth_row(key);
        if step.get(key).is_some_and(|value| crate::filter_dialog::field_for(&row, value).is_some()) {
            rows.extend([Param::section(Label::from(title)), row]);
        }
    }
    let mut fields = DialogFields::new();
    crate::filter_dialog::overlay(&rows, step, &mut fields);
    (rows, fields)
}

/// The rows below File Type: Include ICC Profile, then each type's section and settings, shown only for that type.
pub(super) fn rows() -> Vec<Param> {
    let of = |kind: &str, param: &str, label: &'static str, row: ParamKind| Param::new(format!("{kind}.{param}"), label, row).visible_when("format", kind);
    let section = |kind: &str, title: &'static str| Param::section(Label::from(title)).visible_when("format", kind);
    // A shared row under its type's key, shown for that type.
    let typed = |kind: &str, param: &str, row: fn(String) -> Param| row(format!("{kind}.{param}")).visible_when("format", kind);
    let quality = |kind: &str| typed(kind, "quality", quality_row);
    let depth = |kind: &str, param: &str| typed(kind, param, depth_row);
    let png = |kind: &str, title: &'static str| {
        [
            section(kind, title),
            of(kind, "transparency", tl!("Transparency"), ParamKind::bool(true)),
            of(kind, "pngInterlaced", tl!("Interlaced"), ParamKind::bool(false)),
        ]
    };
    let mut rows = vec![
        Param::new("iccProfile", tl!("Include ICC Profile"), ParamKind::bool(true)),
        section("bmp", tl!("BMP Options:")),
        depth("bmp", "bmpBits"),
        section("jpg", tl!("JPEG Options:")),
        quality("jpg"),
        section("pdf", tl!("PDF Options:")),
        typed("pdf", "encoding", encoding_row),
        quality("pdf"),
        section("psd", tl!("PSD Options:")),
        of("psd", "maximizeCompatibility", tl!("Maximize Compatibility"), ParamKind::bool(true)),
        section("tga", tl!("Targa Options:")),
        depth("tga", "tgaBits"),
        section("tiff", tl!("TIFF Options:")),
        typed("tiff", "tiffCompression", compression_row),
        // Greyed unless the compression is JPEG.
        quality("tiff").enabled_when("tiff.tiffCompression", "jpeg"),
    ];
    rows.extend(png("png8", tl!("PNG-8 Options:")));
    rows.extend(png("png24", tl!("PNG-24 Options:")));
    rows
}

/// The command params of the form's values `map`: the chosen type's settings under their plain names, every type's
/// own row keys removed. TIFF sends its quality only with JPEG compression, and the depths are numbers. Values from the
/// editor of a recorded step have no type rows: they are plain params already, and only the depths become numbers.
pub(crate) fn nest(map: &mut Map<String, Value>) {
    let own: Vec<String> = map.keys().filter(|k| k.split_once('.').is_some_and(|(kind, _)| KINDS.contains(&kind))).cloned().collect();
    if own.is_empty() {
        for param in ["bmpBits", "tgaBits"] {
            if let Some(value) = map.get_mut(param) {
                *value = depth_number(std::mem::take(value));
            }
        }
        return;
    }
    let chosen = map.get("format").and_then(Value::as_str).map(str::to_owned);
    let mut settings = Map::new();
    for key in own {
        let value = map.remove(&key);
        if let (Some((kind, param)), Some(value)) = (key.split_once('.'), value)
            && chosen.as_deref() == Some(kind)
        {
            settings.insert(param.to_owned(), value);
        }
    }
    // The quality comes from the options only.
    map.remove("quality");
    let jpeg_tiff = settings.get("tiffCompression").and_then(Value::as_str) == Some("jpeg");
    for (param, value) in settings {
        let value = match param.as_str() {
            "bmpBits" | "tgaBits" => depth_number(value),
            "quality" if chosen.as_deref() == Some("tiff") && !jpeg_tiff => continue,
            _ => value,
        };
        map.insert(param, value);
    }
}

/// A depth radio's value (`"24"`) as the number the command takes; anything else as it is.
fn depth_number(value: Value) -> Value {
    value.as_str().and_then(|bits| bits.parse::<u64>().ok()).map_or(value, Value::from)
}
