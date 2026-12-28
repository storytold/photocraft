//! Hue/Saturation preset files: the Hue/Saturation dialog's gear menu (Save Preset…, Load
//! Preset…, separator, Delete Current Preset — photocraft #14756).
//!
//! The file is a `.ahu` file ([`EXT`]): the 100-byte Hue/Saturation block of the PSD file format
//! specification, read and written by [`photocraft_io::ahu_preset`]. The commands take and give
//! the values in the form [`image.adjustments.hueSaturation`] takes, so a preset loaded here applies
//! through that command. A saved preset joins no list: the dialog has no Preset dropdown yet
//! (#9245), so Delete Current Preset stays greyed and has no command.
//!
//! [`image.adjustments.hueSaturation`]: crate::adjust_params

use serde_json::{Value, json};

use super::{always, bad};
use crate::adjust_params;
use crate::commands::CommandSpec;
use crate::{Result, Session};
use photocraft_doc::adjust::{HUE_SATURATION_COLORIZE_DEFAULTS, HUE_SATURATION_MASTER_DEFAULTS};
use photocraft_io::ahu_preset;

/// The extension of a Hue/Saturation preset file.
pub const EXT: &str = ahu_preset::EXT;

/// The preset file of `values`, given as `image.adjustments.hueSaturation` takes them.
pub fn to_bytes(cmd: &str, values: &Value) -> Result<Vec<u8>> {
    let adj = adjust_params::from_params("hueSaturation", values, None, photocraft_doc::ColorMode::Rgb)?;
    ahu_preset::write(&adj).ok_or_else(|| bad(cmd, "the values are not a Hue/Saturation adjustment"))
}

/// The values a preset file holds, as `image.adjustments.hueSaturation` takes them, with both the
/// master and the Colorize set named, so applying them over an existing adjustment replaces both.
pub fn from_bytes(cmd: &str, bytes: &[u8]) -> Result<Value> {
    let adj = ahu_preset::read(bytes).map_err(|e| bad(cmd, e))?;
    let mut values = adjust_params::to_params(&adj);
    for (key, [hue, saturation, lightness]) in [("masterValues", HUE_SATURATION_MASTER_DEFAULTS), ("colorizeValues", HUE_SATURATION_COLORIZE_DEFAULTS)] {
        if values.get(key).is_none() {
            values[key] = json!({"hue": hue, "saturation": saturation, "lightness": lightness});
        }
    }
    Ok(values)
}

fn save(_: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "hueSaturation.presets.save";
    let values = p
        .get("hueSaturation")
        .filter(|v| !v.is_null())
        .ok_or_else(|| bad(CMD, "missing `hueSaturation` (the values as image.adjustments.hueSaturation takes them)"))?;
    let bytes = to_bytes(CMD, values)?;
    match p.get("path") {
        None | Some(Value::Null) => Ok(json!({"data": photocraft_paint::tile::b64_encode(&bytes), "bytes": bytes.len()})),
        Some(Value::String(path)) if !path.trim().is_empty() => {
            crate::file_cmds::write_file(path.trim(), &bytes)?;
            Ok(json!({"path": path.trim(), "bytes": bytes.len()}))
        }
        Some(_) => Err(bad(CMD, "`path` must be a non-empty file name")),
    }
}

fn load(_: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "hueSaturation.presets.load";
    let (bytes, name) = crate::preset_import_cmds::file_bytes_limited(p, CMD, &format!(".{EXT} file"), ahu_preset::LEN as u64)?;
    Ok(json!({"name": name, "hueSaturation": from_bytes(CMD, &bytes)?}))
}

/// The gear menu's file commands (#14756). Neither changes the session: Save writes a file (or
/// answers with its bytes), Load answers with the values for the dialog to apply.
pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec {
            id: "hueSaturation.presets.save",
            label: "Save Hue/Saturation Preset…",
            menu: &[],
            shortcut: None,
            params: r##"{"hueSaturation":{params for image.adjustments.hueSaturation},"path":".ahu file"?} → {path | data (base64 when no path), bytes} (Hue/Saturation dialog › gear › Save Preset…; the 100-byte Hue/Saturation layout of the PSD file format)"##,
            enabled: always,
            run: save,
            journal: false,
        },
        CommandSpec {
            id: "hueSaturation.presets.load",
            label: "Load Hue/Saturation Preset…",
            menu: &[],
            shortcut: None,
            params: r##"{"path":".ahu file"?,"data":base64 bytes?} → {name (the file's name, empty for data), hueSaturation (params for image.adjustments.hueSaturation)} (Hue/Saturation dialog › gear › Load Preset…; a file that is not 100 bytes of that layout, or holds values out of range, is an error)"##,
            enabled: always,
            run: load,
            journal: false,
        },
    ]
}
