//! Duotone presets: the Duotone Options dialog's Preset list and gear menu (Save Preset…, Load Preset…, separator,
//! Delete Current Preset — photocraft #29015).
//!
//! A preset is a name, a type and the inks in the form [`image.mode.duotone`] already takes (`inks: [{name, color:
//! "#rrggbb", curve: [[gray, ink], …]}]`, percent), so the file holds no second ink model. Unlike the command, which
//! fills missing inks with built-in ones, a preset is complete: it holds exactly one ink per ink of its type, each with
//! a name, a colour and a curve. The file ([`EXT`], `Untitled.pcduo`) is UTF-8 JSON, checked through the command's own
//! parser ([`crate::mode_cmds::inks_of_params`]):
//!
//! ```text
//! { "photoCraftDuotonePreset": 1, "name": "Sepia", "type": "duotone", "inks": [{ "name": "Black", "color": "#000000", "curve": [[0,0],[100,100]] }, …] }
//! ```
//!
//! The presets the user saved or loaded are the [`PresetState::duotone_presets`](super::PresetState::duotone_presets)
//! list; like the other user preset sets it persists with the preferences. The preset the commands last selected is
//! [`PresetState::duotone_preset`](super::PresetState::duotone_preset), kept for the session only: the dialog opens on
//! Custom every time, as the reference application does. Deleting a preset drops it from the list; the file on disk is
//! the user's and stays. Overprint colours are not part of a preset yet (#29012 adds them to the dialog); the versioned
//! format can add them as an optional key.
//!
//! [`image.mode.duotone`]: crate::mode_cmds

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{PresetsExt, always, bad, presets_changed};
use crate::commands::CommandSpec;
use crate::{EngineError, Result, Session};

/// The extension of PhotoCraft's duotone preset file.
pub const EXT: &str = "pcduo";
/// The file format this reads and writes.
const VERSION: u32 = 1;
/// Largest accepted preset file: four inks with long curves fit many times over.
pub const MAX_FILE_BYTES: u64 = 64 * 1024;
/// Most duotone presets the user list holds.
pub const MAX_PRESETS: usize = 1000;
/// Longest preset name kept, in characters.
const MAX_NAME: usize = 255;
/// Most points an ink's curve may hold in a preset: the dialog's curve has at most 13.
const MAX_CURVE_POINTS: usize = 256;

/// The types, by ink count.
pub const TYPES: [&str; 4] = ["monotone", "duotone", "tritone", "quadtone"];

/// One duotone preset: a name, a type and its inks as `image.mode.duotone` takes them.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, craft_ui_macros::PlainData)]
pub struct DuotonePreset {
    pub name: String,
    /// `monotone`, `duotone`, `tritone` or `quadtone`.
    #[serde(rename = "type")]
    pub kind: String,
    /// One `{name, color, curve}` per ink of the type.
    #[plain_data(assume = "JSON values: plain data")]
    pub inks: Value,
}

/// The file's JSON shape.
#[derive(Serialize, Deserialize)]
struct File {
    #[serde(rename = "photoCraftDuotonePreset")]
    version: u32,
    #[serde(default)]
    name: Option<String>,
    #[serde(rename = "type")]
    kind: Value,
    inks: Value,
}

/// The presets PhotoCraft ships, shown between Default and the user's presets. None yet: which ones to ship is a
/// maintainer decision (#29015), and the list works without any.
pub fn shipped() -> Vec<DuotonePreset> {
    Vec::new()
}

/// The Default entry: Monotone with one black ink named "Black" and a straight curve.
pub fn default_preset() -> DuotonePreset {
    DuotonePreset {
        name: "Default".into(),
        kind: "monotone".into(),
        inks: json!([{"name": "Black", "color": "#000000", "curve": [[0.0, 0.0], [100.0, 100.0]]}]),
    }
}

/// The ink count of a type, `None` for a name that is not one.
pub fn ink_count(kind: &str) -> Option<usize> {
    TYPES.iter().position(|t| *t == kind).map(|i| i + 1)
}

/// `#rrggbb`, exactly: the form the dialog and the command write.
fn is_hex(text: &str) -> bool {
    text.len() == 7 && text.starts_with('#') && text.chars().skip(1).all(|c| c.is_ascii_hexdigit())
}

/// A value in tenths of a percent, as the dialog's fields hold it: a stored 0.7 is 69.99999… as f64.
fn tenths(v: f32) -> f64 {
    (f64::from(v) * 1000.0).round() / 10.0
}

/// `kind` and `inks` checked as a complete preset, in the form the command writes them back: every ink has a name, a
/// `#rrggbb` colour and a curve of two or more points from 0 to 100. The check runs before the command's parser,
/// which would fill a missing ink, name or colour with a built-in one.
pub fn normalized(cmd: &str, kind: &Value, inks: &Value) -> Result<(String, Value)> {
    let kind = kind.as_str().map(str::trim).ok_or_else(|| bad(cmd, "`type` must be \"monotone\", \"duotone\", \"tritone\" or \"quadtone\""))?;
    let n = ink_count(kind).ok_or_else(|| bad(cmd, format!("`type` must be \"monotone\", \"duotone\", \"tritone\" or \"quadtone\", not \"{kind}\"")))?;
    let list = inks.as_array().ok_or_else(|| bad(cmd, "`inks` must be a list of {name, color, curve}"))?;
    if list.len() != n {
        return Err(bad(cmd, format!("a {kind} preset holds {n} ink(s), not {}", list.len())));
    }
    for (i, ink) in list.iter().enumerate() {
        let at = i + 1;
        let object = ink.as_object().ok_or_else(|| bad(cmd, format!("ink {at} must be an object with name, color and curve")))?;
        match object.get("name").and_then(Value::as_str) {
            Some(name) if !name.trim().is_empty() => {}
            _ => return Err(bad(cmd, format!("ink {at} has no name"))),
        }
        match object.get("color").and_then(Value::as_str) {
            Some(color) if is_hex(color) => {}
            _ => return Err(bad(cmd, format!("ink {at}'s color must be \"#rrggbb\""))),
        }
        let points = object.get("curve").and_then(Value::as_array).ok_or_else(|| bad(cmd, format!("ink {at} has no curve")))?;
        if points.len() < 2 || points.len() > MAX_CURVE_POINTS {
            return Err(bad(cmd, format!("ink {at}'s curve must hold 2 to {MAX_CURVE_POINTS} points")));
        }
        for point in points {
            let pair = point.as_array().filter(|pair| pair.len() == 2);
            let numbers: Option<Vec<f64>> = pair.map(|pair| pair.iter().filter_map(Value::as_f64).collect());
            match numbers {
                Some(xy) if xy.len() == 2 && xy.iter().all(|v| v.is_finite() && (0.0..=100.0).contains(v)) => {}
                _ => return Err(bad(cmd, format!("ink {at}'s curve points must be [gray, ink] pairs from 0 to 100"))),
            }
        }
    }
    let parsed = crate::mode_cmds::inks_of_params(inks, n)?;
    let canonical: Vec<Value> = parsed
        .iter()
        .map(|ink| {
            let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
            let [r, g, b] = ink.color;
            let curve: Vec<[f64; 2]> = ink.curve.iter().map(|p| [tenths(p.input), tenths(p.output)]).collect();
            json!({"name": ink.name.trim(), "color": format!("#{:02x}{:02x}{:02x}", byte(r), byte(g), byte(b)), "curve": curve})
        })
        .collect();
    Ok((kind.to_string(), Value::Array(canonical)))
}

/// The preset as file bytes.
pub fn to_bytes(preset: &DuotonePreset) -> Result<Vec<u8>> {
    let file = File { version: VERSION, name: Some(preset.name.clone()), kind: json!(preset.kind), inks: preset.inks.clone() };
    let write_error = |e: serde_json::Error| EngineError::Other(format!("cannot write the duotone preset: {e}"));
    let mut bytes = serde_json::to_vec_pretty(&file).map_err(write_error)?;
    // A preset whose indented form is over the limit is written compact (one that loaded from a compact file near the limit).
    if bytes.len() as u64 > MAX_FILE_BYTES {
        bytes = serde_json::to_vec(&file).map_err(write_error)?;
    }
    // A file `from_bytes` would refuse is never written, a preview included (ink names are only limited to not blank).
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err(EngineError::Other(format!("the duotone preset is larger than {MAX_FILE_BYTES} bytes once written; shorten the ink names")));
    }
    Ok(bytes)
}

/// The preset in `bytes`, or why the file is not one. A file naming no preset comes back with an empty name, which
/// the caller fills in from the `name` parameter or the file's name.
pub fn from_bytes(bytes: &[u8]) -> Result<DuotonePreset> {
    // A file problem, worded as one (not as a parameter error of a command).
    let not_a_preset = |why: String| EngineError::Other(format!("not a duotone preset file: {why}"));
    if bytes.is_empty() {
        return Err(not_a_preset("the file is empty".into()));
    }
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err(not_a_preset(format!("the file is larger than {MAX_FILE_BYTES} bytes")));
    }
    let file: File = serde_json::from_slice(bytes).map_err(|e| not_a_preset(e.to_string()))?;
    if file.version != VERSION {
        return Err(not_a_preset(format!("format version {} is not supported", file.version)));
    }
    let (kind, inks) = normalized("duotone preset file", &file.kind, &file.inks).map_err(|e| match e {
        EngineError::BadParams { msg, .. } => not_a_preset(msg),
        other => other,
    })?;
    Ok(DuotonePreset { name: clip(file.name.unwrap_or_default().trim()), kind, inks })
}

/// The list as saved with the preferences.
pub fn to_json(list: &[DuotonePreset]) -> Value {
    json!(list)
}

/// A saved list, entry by entry: an unusable entry is skipped, the rest survive, and the list is cut to
/// [`MAX_PRESETS`].
pub fn from_json(saved: &Value) -> Vec<DuotonePreset> {
    let mut list: Vec<DuotonePreset> = Vec::new();
    for entry in saved.as_array().into_iter().flatten() {
        // Counted on the entries kept: a bad one does not use up a place.
        if list.len() >= MAX_PRESETS {
            break;
        }
        let Ok(preset) = serde_json::from_value::<DuotonePreset>(entry.clone()) else { continue };
        let Ok((kind, inks)) = normalized("duotone presets", &json!(preset.kind), &preset.inks) else { continue };
        let name = preset.name.trim();
        if name.is_empty() {
            continue;
        }
        list.push(DuotonePreset { name: unique(&list, &clip(name)), kind, inks });
    }
    list
}

/// A preset name unique in `list`: `base`, `base 2`, `base 3`… (the dialog and agents address presets by name). "Default"
/// and "Custom" count as taken: they are the list's own entries, and a user preset with the same English label could not
/// be told from them (the labels of a translated list are not compared). The suffix fits inside [`MAX_NAME`], so the name reads the same after the list is read back from the
/// preferences.
fn unique(list: &[DuotonePreset], base: &str) -> String {
    let taken = |n: &str| ["Default", "Custom"].contains(&n) || list.iter().any(|p| p.name == n);
    if !taken(base) {
        return base.to_string();
    }
    (2..)
        .find_map(|i| {
            let suffix = format!(" {i}");
            let room = MAX_NAME.saturating_sub(suffix.chars().count());
            let name = format!("{}{suffix}", base.chars().take(room).collect::<String>().trim_end());
            (!taken(&name)).then_some(name)
        })
        .unwrap_or_else(|| base.to_string())
}

/// `name` cut to [`MAX_NAME`] characters, without the spaces a cut can leave at its end (a delete by name trims them).
fn clip(name: &str) -> String {
    name.chars().take(MAX_NAME).collect::<String>().trim_end().to_string()
}

/// The preset list, with `preset` appended and made the current one.
fn select(s: &mut Session, preset: DuotonePreset) {
    s.presets_mut().duotone_presets.push(preset.clone());
    s.presets_mut().duotone_preset = Some(preset.name);
}

/// The path's file name without its extension, if it has one.
fn stem(path: &str) -> Option<String> {
    std::path::Path::new(path).file_stem().map(|s| s.to_string_lossy().trim().to_string()).filter(|s| !s.is_empty())
}

/// A `name` parameter: absent, blank or of another type.
fn name_param(cmd: &str, p: &Value) -> Result<Option<String>> {
    match p.get("name") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(n)) if !n.trim().is_empty() => Ok(Some(n.trim().to_string())),
        Some(_) => Err(bad(cmd, "`name` must be a non-empty string")),
    }
}

/// A `path` parameter: absent, blank or of another type.
fn path_param(cmd: &str, p: &Value) -> Result<Option<String>> {
    match p.get("path") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) if !s.trim().is_empty() => Ok(Some(s.trim().to_string())),
        Some(_) => Err(bad(cmd, "`path` must be a non-empty file name")),
    }
}

/// A preset as the commands answer with it.
fn entry(preset: &DuotonePreset) -> Value {
    json!({"name": preset.name, "type": preset.kind, "inks": preset.inks})
}

fn list(s: &mut Session, _: &Value) -> Result<Value> {
    let presets = &s.presets().duotone_presets;
    Ok(json!({
        "count": presets.len(),
        "current": s.presets().duotone_preset,
        "default": entry(&default_preset()),
        "shipped": shipped().iter().map(entry).collect::<Vec<_>>(),
        "presets": presets.iter().map(entry).collect::<Vec<_>>(),
    }))
}

fn save(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "duotone.presets.save";
    let kind = p.get("type").ok_or_else(|| bad(CMD, "missing `type` (monotone|duotone|tritone|quadtone)"))?;
    let inks = p.get("inks").ok_or_else(|| bad(CMD, "missing `inks` (one {name, color, curve} per ink of the type)"))?;
    let (kind, inks) = normalized(CMD, kind, inks)?;
    let path = path_param(CMD, p)?;
    let name = name_param(CMD, p)?.or_else(|| path.as_deref().and_then(stem));
    // `record: false` only answers with the bytes: a dialog that writes the file itself asks first, so a failed or
    // cancelled write leaves the user's preset list exactly as it was.
    let record = match p.get("record") {
        None | Some(Value::Null) => true,
        Some(Value::Bool(b)) => *b,
        Some(_) => return Err(bad(CMD, "`record` must be true or false")),
    };
    // Checked for a preview too: a dialog asking for bytes of a preset it could not record is told before it writes.
    if s.presets().duotone_presets.len() >= MAX_PRESETS {
        return Err(bad(CMD, format!("the duotone preset list is full ({MAX_PRESETS} presets)")));
    }
    let base = name.unwrap_or_else(|| format!("Duotone {}", s.presets().duotone_presets.len() + 1));
    let wanted = clip(base.trim());
    let name = unique(&s.presets().duotone_presets, &wanted);
    // The file holds the name that was asked for; only the list entry is made unique (saving to Warm.pcduo while a
    // "Warm" is listed writes "Warm", and loading it elsewhere gives it back).
    let bytes = to_bytes(&DuotonePreset { name: wanted, kind: kind.clone(), inks: inks.clone() })?;
    let preset = DuotonePreset { name: name.clone(), kind, inks };
    // The file first: a path that cannot be written leaves the user list alone. A preview (`record: false`) writes no
    // file, even with a path: it only answers with the bytes.
    let path = path.filter(|_| record);
    if let Some(path) = &path {
        crate::file_cmds::write_file(path, &bytes)?;
    }
    let mut out = json!({"name": name, "count": s.presets().duotone_presets.len()});
    match path {
        Some(path) => out["path"] = json!(path),
        None => out["data"] = json!(photocraft_paint::tile::b64_encode(&bytes)),
    }
    if record {
        select(s, preset);
        presets_changed(s);
        out["count"] = json!(s.presets().duotone_presets.len());
        out["current"] = json!(s.presets().duotone_preset);
    }
    Ok(out)
}

fn load(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "duotone.presets.load";
    let (bytes, file_stem) = crate::preset_import_cmds::file_bytes_limited(p, CMD, &format!(".{EXT} file"), MAX_FILE_BYTES)?;
    let mut preset = from_bytes(&bytes)?;
    // A file that names no preset is named after the file; a host that sends the bytes as `data` (the web) names it.
    // A `name` that is not text is refused whatever the file holds.
    let given = name_param(CMD, p)?;
    if preset.name.is_empty() {
        preset.name = clip(given.as_deref().unwrap_or(file_stem.trim()).trim());
    }
    if preset.name.is_empty() {
        preset.name = format!("Duotone {}", s.presets().duotone_presets.len() + 1);
    }
    if s.presets().duotone_presets.len() >= MAX_PRESETS {
        return Err(bad(CMD, format!("the duotone preset list is full ({MAX_PRESETS} presets)")));
    }
    preset.name = unique(&s.presets().duotone_presets, &preset.name);
    let out = entry(&preset);
    select(s, preset);
    presets_changed(s);
    let mut out = out;
    out["count"] = json!(s.presets().duotone_presets.len());
    out["current"] = json!(s.presets().duotone_preset);
    Ok(out)
}

fn delete(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "duotone.presets.delete";
    let name = match p.get("name") {
        None | Some(Value::Null) => s.presets().duotone_preset.clone().ok_or_else(|| bad(CMD, "no duotone preset is current (see duotone.presets.list)"))?,
        Some(Value::String(n)) if !n.trim().is_empty() => n.trim().to_string(),
        Some(_) => return Err(bad(CMD, "`name` must be a preset name")),
    };
    let at = s
        .presets()
        .duotone_presets
        .iter()
        .position(|preset| preset.name == name)
        .ok_or_else(|| bad(CMD, format!("no user duotone preset \"{name}\" (see duotone.presets.list)")))?;
    s.presets_mut().duotone_presets.remove(at);
    if s.presets().duotone_preset.as_deref() == Some(name.as_str()) {
        s.presets_mut().duotone_preset = None;
    }
    presets_changed(s);
    Ok(json!({"deleted": name, "count": s.presets().duotone_presets.len(), "current": s.presets().duotone_preset}))
}

/// The Preset list's and gear menu's commands (#29015). The three that change the user's list, which persists with
/// the preferences, are recorded in the session journal like the other preset commands; the list is a query.
pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec {
            id: "duotone.presets.list",
            label: "List Duotone Presets",
            menu: &[],
            shortcut: None,
            params: r##"{} → {count, current: name|null, default: {name, type, inks}, shipped: [{name, type, inks}], presets: [{name, type: "monotone"|"duotone"|"tritone"|"quadtone", inks: [{name, color: "#rrggbb", curve: [[gray 0..100, ink 0..100], …]}] (params for image.mode.duotone)}]}"##,
            enabled: always,
            run: list,
            journal: false,
        },
        CommandSpec {
            id: "duotone.presets.save",
            label: "Save Duotone Preset…",
            menu: &[],
            shortcut: None,
            params: r##"{"type":"monotone"|"duotone"|"tritone"|"quadtone","inks":[{"name":str,"color":"#rrggbb","curve":[[gray 0..100,ink 0..100],…] (2 or more points)}] (exactly one per ink of the type),"name":str? (default: `path`'s file name),"path":".pcduo file"?,"record":bool (default true; false only answers with the bytes and writes no file, for a host that writes the file itself)} → {name (made unique), count, current (when recorded), path | data (base64 when no path)} (Duotone Options › gear › Save Preset…)"##,
            enabled: always,
            run: save,
            journal: true,
        },
        CommandSpec {
            id: "duotone.presets.load",
            label: "Load Duotone Preset…",
            menu: &[],
            shortcut: None,
            params: r##"{"path":".pcduo file"?,"data":base64 bytes?,"name":str? (for a file that names no preset; default: the file's name)} → {name, type, inks (params for image.mode.duotone), count, current} (Duotone Options › gear › Load Preset…)"##,
            enabled: always,
            run: load,
            journal: true,
        },
        CommandSpec {
            id: "duotone.presets.delete",
            label: "Delete Current Duotone Preset",
            menu: &[],
            shortcut: None,
            params: r##"{"name":str? (default: the preset last saved or loaded by a command; Duotone Options always names the one it shows)} → {deleted, count, current|null} (Duotone Options › gear › Delete Current Preset; the preset's file on disk is left alone)"##,
            enabled: always,
            run: delete,
            journal: true,
        },
    ]
}
