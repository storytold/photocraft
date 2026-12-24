//! Layer Comps to Files' Include ICC Profile and per-type options (#13949): a checkbox below File Type, ticked and
//! shown for every type, then a "<Type> Options:" section with the chosen type's settings and the reference
//! application's defaults. Each type keeps its own settings (its own rows, keyed `<type>.<param>`), so switching the
//! type and back keeps them; the command gets the plain params of the chosen type only.

use super::{Label, Param, ParamKind, Value, opts};
use craft::ui::value_drag::SliderScale;
use serde_json::Map;

/// The File Type values with options, as the form's `format` choice holds them.
const KINDS: [&str; 8] = ["bmp", "jpg", "pdf", "psd", "tga", "tiff", "png8", "png24"];

/// The rows below File Type: Include ICC Profile, then each type's section and settings, shown only for that type.
pub(super) fn rows() -> Vec<Param> {
    let of = |kind: &str, param: &str, label: &'static str, row: ParamKind| Param::new(format!("{kind}.{param}"), label, row).visible_when("format", kind);
    let section = |kind: &str, title: &'static str| Param::section(Label::from(title)).visible_when("format", kind);
    let quality = |kind: &str| of(kind, "quality", tl!("Quality"), ParamKind::range(0.0, 12.0, 8.0, SliderScale::Linear)).decimals(1);
    // The reference application's choices; the ones the encoders can't write yet (16-bit BMP and Targa, JPEG
    // compression in a TIFF) show greyed, so the dialog never sends a choice the command refuses.
    let depth = |kind: &str, param: &str| {
        of(kind, param, tl!("Depth"), ParamKind::radio(opts(&[("16", tl!("16bit")), ("24", tl!("24bit")), ("32", tl!("32bit"))]), Some("24".to_owned())))
            .disabled_option("16", tl!("Not available yet"))
    };
    let compression = opts(&[("none", tl!("None")), ("lzw", tl!("LZW")), ("zip", tl!("ZIP")), ("jpeg", tl!("JPEG"))]);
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
        of("pdf", "encoding", tl!("Encoding"), ParamKind::radio(opts(&[("zip", tl!("ZIP")), ("jpeg", tl!("JPEG"))]), Some("jpeg".to_owned()))),
        // Greyed unless the encoding is JPEG: ZIP writes the lossless page and never reads it.
        quality("pdf").enabled_when("pdf.encoding", "jpeg"),
        section("psd", tl!("PSD Options:")),
        of("psd", "maximizeCompatibility", tl!("Maximize Compatibility"), ParamKind::bool(true)),
        section("tga", tl!("Targa Options:")),
        depth("tga", "tgaBits"),
        section("tiff", tl!("TIFF Options:")),
        of("tiff", "tiffCompression", tl!("Image Compression"), ParamKind::choice(compression, Some("none".to_owned())))
            .disabled_option("jpeg", tl!("Not available yet")),
        // Greyed unless the compression is JPEG.
        quality("tiff").enabled_when("tiff.tiffCompression", "jpeg"),
    ];
    rows.extend(png("png8", tl!("PNG-8 Options:")));
    rows.extend(png("png24", tl!("PNG-24 Options:")));
    rows
}

/// The command params of the form's values `map`: the chosen type's settings under their plain names, every type's
/// own row keys removed. TIFF sends its quality only with JPEG compression, and the depths are numbers. Values from the
/// editor of a recorded step have no type rows and go to the command as they are.
pub(crate) fn nest(map: &mut Map<String, Value>) {
    let own: Vec<String> = map.keys().filter(|k| k.split_once('.').is_some_and(|(kind, _)| KINDS.contains(&kind))).cloned().collect();
    if own.is_empty() {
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
            "bmpBits" | "tgaBits" => value.as_str().and_then(|bits| bits.parse::<u64>().ok()).map_or(value, Value::from),
            "quality" if chosen.as_deref() == Some("tiff") && !jpeg_tiff => continue,
            _ => value,
        };
        map.insert(param, value);
    }
}
