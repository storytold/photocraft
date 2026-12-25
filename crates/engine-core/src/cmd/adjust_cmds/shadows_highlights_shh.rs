//! Shadows/Highlights settings files (`.SHH`), as the reference application's dialog loads and saves them (#26568).
//!
//! 56 bytes, big-endian: a u16 10 and a u8 1, then i32 Shadows Amount, 50, Tone and Radius, i32 Highlights Amount,
//! 50, Tone and Radius, f32 Black Clip and White Clip, i32 Midtone and Color, and five zero bytes. The meaning of the
//! header, of the two fields that hold 50 and of the tail was not measured: they are written as seen and not checked
//! when reading.

use serde_json::{Map, Value, json};

use super::bad;
use crate::commands::CommandSpec;
use crate::{Result, Session};

/// The file extension the dialog's pickers filter by.
pub const EXT: &str = "shh";
/// The size of every settings file.
pub const SIZE: usize = 56;

const SAVE: &str = "shadowsHighlights.presets.save";
const LOAD: &str = "shadowsHighlights.presets.load";

/// A whole-number field of the file: its parameter, the dialog's range and the default.
struct Whole {
    key: &'static str,
    min: f64,
    max: f64,
    default: f64,
}

const fn whole(key: &'static str, min: f64, max: f64, default: f64) -> Whole {
    Whole { key, min, max, default }
}

/// The i32 fields before the clips, in file order; `None` is a field that holds 50.
const TONES: [Option<Whole>; 8] = [
    Some(whole("shadowAmount", 0.0, 100.0, 35.0)),
    None,
    Some(whole("shadowTone", 0.0, 100.0, 50.0)),
    Some(whole("shadowRadius", 0.0, 2500.0, 30.0)),
    Some(whole("highlightAmount", 0.0, 100.0, 0.0)),
    None,
    Some(whole("highlightTone", 0.0, 100.0, 50.0)),
    Some(whole("highlightRadius", 0.0, 2500.0, 30.0)),
];
/// The f32 clips, in file order.
const CLIPS: [Whole; 2] = [whole("blackClip", 0.0, 50.0, 0.01), whole("whiteClip", 0.0, 50.0, 0.01)];
/// The i32 fields after the clips, in file order.
const AFTER: [Whole; 2] = [whole("midtone", -100.0, 100.0, 0.0), whole("color", -100.0, 100.0, 20.0)];

/// The value of `field` in `p`, or why it can't be saved.
fn given(cmd: &str, p: &Value, field: &Whole) -> Result<f64> {
    if p.get(field.key).is_some_and(|v| !v.is_null() && !v.is_number()) {
        return Err(bad(cmd, format!("`{}` must be a number", field.key)));
    }
    let v = p.get(field.key).and_then(Value::as_f64).unwrap_or(field.default);
    if !(field.min..=field.max).contains(&v) {
        return Err(bad(cmd, format!("`{}` must be between {} and {}", field.key, field.min, field.max)));
    }
    Ok(v)
}

/// The settings `p` gives (the defaults for the rest) as an `.SHH` file.
pub fn to_bytes(p: &Value) -> Result<Vec<u8>> {
    let mut out = Vec::with_capacity(SIZE);
    out.extend_from_slice(&10u16.to_be_bytes());
    out.push(1);
    for field in &TONES {
        let v = match field {
            Some(field) => given(SAVE, p, field)?.round() as i32,
            None => 50,
        };
        out.extend_from_slice(&v.to_be_bytes());
    }
    for field in &CLIPS {
        out.extend_from_slice(&(given(SAVE, p, field)? as f32).to_be_bytes());
    }
    for field in &AFTER {
        out.extend_from_slice(&(given(SAVE, p, field)?.round() as i32).to_be_bytes());
    }
    out.resize(SIZE, 0);
    Ok(out)
}

/// The ten settings of an `.SHH` file, as `image.adjustments.shadowsHighlights` takes them, or why the file is not one.
pub fn from_bytes(bytes: &[u8]) -> std::result::Result<Value, String> {
    if bytes.len() != SIZE {
        return Err(format!("not a Shadows/Highlights settings file: it has {} bytes, and one has {SIZE}", bytes.len()));
    }
    let word = |at: usize| -> [u8; 4] {
        let mut word = [0; 4];
        word.copy_from_slice(&bytes[at..at + 4]);
        word
    };
    let check = |field: &Whole, v: f64| -> std::result::Result<f64, String> {
        if v.is_finite() && (field.min..=field.max).contains(&v) {
            Ok(v)
        } else {
            Err(format!("the file's {} ({v}) is outside {} to {}", field.key, field.min, field.max))
        }
    };
    let mut out = Map::new();
    let mut at = 3;
    for field in &TONES {
        if let Some(field) = field {
            out.insert(field.key.into(), json!(check(field, f64::from(i32::from_be_bytes(word(at))))?));
        }
        at += 4;
    }
    for field in &CLIPS {
        out.insert(field.key.into(), json!(check(field, f64::from(f32::from_be_bytes(word(at))))?));
        at += 4;
    }
    for field in &AFTER {
        out.insert(field.key.into(), json!(check(field, f64::from(i32::from_be_bytes(word(at))))?));
        at += 4;
    }
    Ok(Value::Object(out))
}

/// The ten settings `p` gives as an `.SHH` file, written to `path` or returned as base64 `data`.
fn save(_: &mut Session, p: &Value) -> Result<Value> {
    let bytes = to_bytes(p)?;
    match p.get("path") {
        None | Some(Value::Null) => Ok(json!({"data": photocraft_paint::tile::b64_encode(&bytes)})),
        Some(Value::String(path)) if !path.trim().is_empty() => {
            crate::file_cmds::write_file(path, &bytes)?;
            Ok(json!({"path": path}))
        }
        Some(_) => Err(bad(SAVE, "`path` must be a non-empty file name")),
    }
}

/// The ten settings of the `.SHH` file at `path` or in base64 `data`.
fn load(_: &mut Session, p: &Value) -> Result<Value> {
    // One byte past the size, so an oversized file is told apart from a 56-byte one.
    let (bytes, _) = crate::preset_import_cmds::file_bytes_limited(p, LOAD, ".SHH file", SIZE as u64 + 1)?;
    from_bytes(&bytes).map_err(|e| bad(LOAD, e))
}

/// The Shadows/Highlights dialog's Load… and Save…, for agents and the CLI too.
pub(super) fn specs() -> [CommandSpec; 2] {
    [
        CommandSpec {
            id: SAVE,
            label: "Save Shadows/Highlights Settings…",
            menu: &[],
            shortcut: None,
            params: r##"{"shadowAmount":0..100=35,"shadowTone":0..100=50,"shadowRadius":0..2500=30,"highlightAmount":0..100=0,"highlightTone":0..100=50,"highlightRadius":0..2500=30,"color":-100..100=20,"midtone":-100..100=0,"blackClip":0..50=0.01,"whiteClip":0..50=0.01,"path":".SHH file"?} → {path} | {data (base64, when no path)} (Shadows/Highlights dialog › Save…: the 56-byte settings file; amounts, tones, radii, Midtone and Color are stored as whole numbers)"##,
            enabled: crate::cmd::always,
            run: save,
            journal: false,
        },
        CommandSpec {
            id: LOAD,
            label: "Load Shadows/Highlights Settings…",
            menu: &[],
            shortcut: None,
            params: r##"{"path":".SHH file"?,"data":base64 bytes?} → {shadowAmount, shadowTone, shadowRadius, highlightAmount, highlightTone, highlightRadius, blackClip, whiteClip, midtone, color} (Shadows/Highlights dialog › Load…: params for image.adjustments.shadowsHighlights; a file that is not 56 bytes or holds a value outside the dialog's ranges is an error)"##,
            enabled: crate::cmd::always,
            run: load,
            journal: false,
        },
    ]
}
