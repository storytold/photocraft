//! Selective Color presets. The caller owns the file and exchanges its bytes with
//! the engine. Only the named settings live in the user's preset list.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{PresetsExt, always, bad, presets_changed};
use crate::adjust_cmds::RANGES;
use crate::commands::CommandSpec;
use crate::preset_import_cmds::{UniqueNames, file_bytes_limited};
use crate::{Result, Session};

pub const EXT: &str = "pcsc";
pub const MAX_FILE_BYTES: u64 = 64 * 1024;
const MAX_PRESETS: usize = 1000;
const SAVE: &str = "selectiveColor.presets.save";
const LOAD: &str = "selectiveColor.presets.load";
const DELETE: &str = "selectiveColor.presets.delete";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, craft_ui_macros::PlainData)]
#[serde(deny_unknown_fields)]
pub struct Preset {
    pub name: String,
    /// The complete parameters for image.adjustments.selectiveColor.
    #[plain_data(assume = "JSON values: plain data")]
    pub settings: Value,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    #[serde(rename = "photoCraftSelectiveColorPreset")]
    version: u32,
    preset: Preset,
}

fn names(list: &[Preset]) -> UniqueNames {
    UniqueNames::new(["Default", "Custom"].into_iter().chain(list.iter().map(|p| p.name.as_str())))
}

// Unlike a partial adjustment command, a preset replaces every row. Never
// default missing ranges, clamp bad values or accept extra keys like a target.
fn checked(cmd: &str, mut preset: Preset, names: &mut UniqueNames) -> Result<Preset> {
    let name = preset.name.trim();
    if name.is_empty() || name.chars().count() > 255 || name.chars().any(char::is_control) {
        return Err(bad(cmd, "give a preset name of 1 to 255 printable characters"));
    }
    let settings = &preset.settings;
    if !matches!(settings["method"].as_str(), Some("relative" | "absolute")) || settings.as_object().is_none_or(|fields| fields.len() != RANGES.len() + 1) {
        return Err(bad(cmd, "expected method (relative or absolute) and all nine color ranges"));
    }
    for key in RANGES {
        let valid = settings[key].as_array().is_some_and(|row| row.len() == 4 && row.iter().all(|v| v.as_f64().is_some_and(|n| (-100.0..=100.0).contains(&n))));
        if !valid {
            return Err(bad(cmd, format!("expected four percentages in -100..100 for {key}")));
        }
    }
    preset.name = names.unique(name);
    if preset.name.chars().count() > 255 {
        return Err(bad(cmd, "choose a shorter or unique preset name"));
    }
    Ok(preset)
}

pub(super) fn from_json(saved: Vec<Value>) -> Vec<Preset> {
    let mut names = names(&[]);
    saved.into_iter().take(MAX_PRESETS).filter_map(|v| checked(LOAD, serde_json::from_value(v).ok()?, &mut names).ok()).collect()
}

fn list(s: &mut Session, _: &Value) -> Result<Value> {
    let presets = &s.presets().selective_color_presets;
    Ok(json!({"count": presets.len(), "presets": presets}))
}

/// The picker needs a free slot before it writes a file and adds the preset.
pub fn is_full(s: &Session) -> bool {
    s.presets().selective_color_presets.len() >= MAX_PRESETS
}

fn record(s: &mut Session, cmd: &str, preset: Preset) -> Result<()> {
    if is_full(s) {
        return Err(bad(cmd, "the Selective Color preset list is full"));
    }
    s.presets_mut().selective_color_presets.push(preset);
    presets_changed(s);
    Ok(())
}

fn save(s: &mut Session, p: &Value) -> Result<Value> {
    let name = p["name"].as_str().ok_or_else(|| bad(SAVE, "give a preset name"))?;
    let preset = Preset { name: name.to_owned(), settings: p["settings"].clone() };
    let preset = checked(SAVE, preset, &mut names(&s.presets().selective_color_presets))?;
    let file = File { version: 1, preset };
    let bytes = serde_json::to_vec_pretty(&file).map_err(|e| bad(SAVE, e.to_string()))?;
    let out = json!({"name": file.preset.name, "data": photocraft_paint::tile::b64_encode(&bytes)});
    match p.get("record") {
        None | Some(Value::Null | Value::Bool(true)) => record(s, SAVE, file.preset)?,
        Some(Value::Bool(false)) => {}
        _ => return Err(bad(SAVE, "record must be true or false")),
    }
    Ok(out)
}

fn load(s: &mut Session, p: &Value) -> Result<Value> {
    // Require inline bytes before calling the importer, which otherwise falls back to a file.
    if !p["data"].is_string() {
        return Err(bad(LOAD, "give base64 preset data"));
    }
    let (bytes, _) = file_bytes_limited(p, LOAD, EXT, MAX_FILE_BYTES)?;
    let file: File = serde_json::from_slice(&bytes).map_err(|e| bad(LOAD, format!("invalid Selective Color preset: {e}")))?;
    if file.version != 1 {
        return Err(bad(LOAD, "unsupported Selective Color preset version"));
    }
    let preset = checked(LOAD, file.preset, &mut names(&s.presets().selective_color_presets))?;
    let out = json!(preset);
    record(s, LOAD, preset)?;
    Ok(out)
}

fn delete(s: &mut Session, p: &Value) -> Result<Value> {
    let name = p["name"].as_str().ok_or_else(|| bad(DELETE, "give a saved preset name"))?;
    let list = &s.presets().selective_color_presets;
    let at = list.iter().position(|preset| preset.name == name).ok_or_else(|| bad(DELETE, "no such Selective Color preset"))?;
    s.presets_mut().selective_color_presets.remove(at);
    presets_changed(s);
    Ok(json!({"deleted": name, "count": s.presets().selective_color_presets.len()}))
}

pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec {
            id: "selectiveColor.presets.list",
            label: "List Selective Color Presets",
            menu: &[],
            shortcut: None,
            params: "{} → {count, presets:[{name, settings}]}",
            enabled: always,
            run: list,
            journal: false,
        },
        CommandSpec {
            id: SAVE,
            label: "Save Selective Color Preset…",
            menu: &[],
            shortcut: None,
            params: r#"{"name":str,"settings":json,"record":bool?} → {name, data: base64 .pcsc} (settings: method and all nine CMYK rows for image.adjustments.selectiveColor; record defaults to true, false previews only)"#,
            enabled: always,
            run: save,
            journal: true,
        },
        CommandSpec {
            id: LOAD,
            label: "Load Selective Color Preset…",
            menu: &[],
            shortcut: None,
            params: r#"{"data":base64} → {name, settings: image.adjustments.selectiveColor parameters} (.pcsc bytes)"#,
            enabled: always,
            run: load,
            journal: true,
        },
        CommandSpec {
            id: DELETE,
            label: "Delete Selective Color Preset",
            menu: &[],
            shortcut: None,
            params: r#"{"name":str} → {deleted, count} (remove from the list only, keep the file)"#,
            enabled: always,
            run: delete,
            journal: true,
        },
    ]
}
