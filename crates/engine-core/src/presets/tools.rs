//! Window › Tool Presets: a tool plus its options under a name.
//!
//! The engine doesn't know the shell's options-bar fields, so a preset's `options` are opaque
//! JSON that the frontend writes and reads back (the desktop shell stores its `ToolOptions` under
//! `"toolOptions"`). Three keys the engine understands itself: `"brush"` (brush settings, applied
//! to the session brush like `tools.setBrush`), `"foreground"` (Include Color) and, in presets of the
//! Gradient tool, `"gradient"` (the tool's gradient itself, so deleting it from the Gradients panel
//! leaves the preset whole).
//!
//! The Crop tool's options-bar presets (New / Delete Crop Preset…) are tool presets of the
//! `"crop"` tool, as in Photoshop, so they also show in the Tool Presets panel.

use crate::preset_store::PresetStoreExt;
use crate::presets::PresetsExt;
use crate::presets::presets_changed;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::cell::OnceCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use super::gradients::{GradientPreset, StopColor};
use super::{Group, Named, always, bad, edit_groups, req_str, str_param};
use crate::commands::CommandSpec;
use crate::{Result, Session};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, craft_ui_macros::PlainData)]
pub struct ToolPreset {
    pub name: String,
    /// Tool name as the shell spells it (`"brush"`, `"eraser"`, `"gradient"`, …), case-insensitive.
    pub tool: String,
    #[serde(default)]
    #[plain_data(assume = "JSON values: plain data")]
    pub options: Value,
}

impl Named for ToolPreset {
    fn name(&self) -> &str {
        &self.name
    }
    fn set_name(&mut self, n: String) {
        self.name = n;
    }
}

/// The most tool presets kept (saving more is refused; a larger preferences file loads the first).
pub const MAX_PRESETS: usize = 1000;

/// A preset name: trimmed, 1–[`MAX_NAME`](crate::brush_preset_cmds::MAX_NAME) characters.
pub(crate) fn checked_name(name: &str, cmd: &str) -> Result<String> {
    let name = name.trim();
    if name.is_empty() {
        return Err(bad(cmd, "the preset name is empty"));
    }
    if name.chars().count() > crate::brush_preset_cmds::MAX_NAME {
        return Err(bad(cmd, format!("preset names are at most {} characters", crate::brush_preset_cmds::MAX_NAME)));
    }
    Ok(name.to_string())
}

/// The most characters a tool preset name keeps when it is made or renamed: a longer name is cut, not refused.
pub const MAX_TOOL_PRESET_NAME: usize = 240;

/// A new or renamed preset's name: trimmed, cut to its first [`MAX_TOOL_PRESET_NAME`] characters and trimmed again;
/// an empty name is refused.
fn cut_name(name: &str, cmd: &str) -> Result<String> {
    let name = name.trim();
    if name.is_empty() {
        return Err(bad(cmd, "the preset name is empty"));
    }
    let cut: String = name.chars().take(MAX_TOOL_PRESET_NAME).collect();
    Ok(cut.trim_end().to_string())
}

/// Read saved tool presets entry by entry, preserving duplicate names and order.
/// One exactly empty name created by inline rename survives reload; whitespace-only names still do not.
pub(crate) fn load(value: Value) -> Vec<ToolPreset> {
    let Some(entries) = value.as_array() else { return Vec::new() };
    let mut presets: Vec<ToolPreset> = Vec::new();
    for entry in entries {
        if presets.len() >= MAX_PRESETS {
            break;
        }
        let Ok(mut preset) = serde_json::from_value::<ToolPreset>(entry.clone()) else { continue };
        take_real_name(&mut preset);
        let name = if preset.name.is_empty() {
            String::new()
        } else {
            let Ok(name) = checked_name(&preset.name, "") else { continue };
            name
        };
        if preset.tool.trim().is_empty() || (name.is_empty() && presets.iter().any(|p| p.name.is_empty())) {
            continue;
        }
        if !preset.options.is_object() {
            preset.options = json!({});
        }
        preset.name = name;
        presets.push(preset);
    }
    presets
}

/// The key in a saved preset's `options` that marks a preset [`to_saved`] renamed: `{"name": its name, "as": the name it
/// is saved under}`.
const SAME_NAME: &str = "sameNamePreset";

/// `presets` as the preferences hold them. Builds from before presets could share a name (#28405) keep only the first
/// preset of each name and write that list back, so the later ones are saved under a numbered name of their own, with
/// their real name in the `options`, which those builds keep as they are. [`load`] gives the names back.
pub(super) fn to_saved(presets: &[ToolPreset]) -> Vec<ToolPreset> {
    let mut taken: std::collections::HashSet<String> = presets.iter().map(|preset| preset.name.clone()).collect();
    let mut seen = std::collections::HashSet::new();
    let mut saved = presets.to_vec();
    // The numbers have one width, so an older build that sorts the list by name (Sort by Tool) keeps the rows of a name in
    // their order: "Ink 02" sorts before "Ink 10", where "Ink 2" would sort after it.
    let width = (presets.len() + 1).to_string().len();
    for preset in &mut saved {
        if seen.insert(preset.name.clone()) {
            continue;
        }
        let stem: String = preset.name.chars().take(MAX_TOOL_PRESET_NAME).collect();
        let Some(name) = (2..=presets.len() + 1).map(|n| format!("{} {n:0width$}", stem.trim_end()).trim().to_owned()).find(|name| !taken.contains(name))
        else {
            continue;
        };
        if !preset.options.is_object() {
            preset.options = json!({});
        }
        preset.options[SAME_NAME] = json!({"name": preset.name, "as": name});
        taken.insert(name.clone());
        preset.name = name;
    }
    saved
}

/// Undoes [`to_saved`] for one preset, and drops the marker either way, so no list in a session holds one. One that an
/// older build renamed since keeps its new name.
pub(crate) fn take_real_name(preset: &mut ToolPreset) {
    let Some(mark) = preset.options.as_object_mut().and_then(|options| options.remove(SAME_NAME)) else { return };
    if mark["as"] == preset.name.as_str()
        && let Some(name) = mark["name"].as_str()
    {
        preset.name = name.to_owned();
    }
}

fn norm(t: &str) -> String {
    t.to_ascii_lowercase().replace([' ', '_', '-'], "").trim_end_matches("tool").to_string()
}

/// The order of tools measured for Sort by Tool in the reference application, which is not the
/// toolbar's, spelled as [`norm`] spells the shell's tool ids.
const MEASURED: &[&str] = &[
    "healing",
    "rectmarquee",
    "magneticlasso",
    "crop",
    "paintbucket",
    "pen",
    "type",
    "verticaltype",
    "rectangle",
    "ellipseshape",
    "polygon",
    "line",
    "customshape",
    "gradient",
    "brush",
    "backgrounderaser",
];

/// Where Sort by Tool puts `tool`: the measured tools first, in their order, then the rest in
/// toolbar order ([`DEFAULT_TOOLBAR`](crate::prefs::DEFAULT_TOOLBAR)), then a tool the toolbar
/// doesn't have.
fn rank(tool: &str) -> usize {
    static RANKS: LazyLock<HashMap<String, usize>> = LazyLock::new(|| {
        let mut ranks: HashMap<String, usize> = MEASURED.iter().enumerate().map(|(at, t)| (t.to_string(), at)).collect();
        let rest = crate::prefs::DEFAULT_TOOLBAR.iter().flat_map(|group| group.iter()).map(|t| norm(t)).filter(|t| !MEASURED.contains(&t.as_str()));
        for (at, t) in rest.enumerate() {
            ranks.entry(t).or_insert(MEASURED.len() + at);
        }
        ranks
    });
    RANKS.get(&norm(tool)).copied().unwrap_or(usize::MAX)
}

/// Where Sort by Tool puts a preset: by tool ([`rank`]), then by name.
fn sort_key(p: &ToolPreset) -> (usize, String, String) {
    (rank(&p.tool), p.name.to_lowercase(), p.name.clone())
}

/// Sorts `presets` by tool, then by name, as Sort by Tool does.
pub(crate) fn sort(presets: &mut [ToolPreset]) {
    presets.sort_by_cached_key(sort_key);
}

/// Add `preset` to `presets`: at its sorted place while Sort by Tool is on (`sorted`), else at the end.
pub(crate) fn insert(presets: &mut Vec<ToolPreset>, preset: ToolPreset, sorted: bool) {
    let at = if sorted {
        let key = sort_key(&preset);
        presets.partition_point(|p| sort_key(p) <= key)
    } else {
        presets.len()
    };
    presets.insert(at, preset);
}

/// The starting presets (our own names and values), for the tools the reference application's
/// default set covers, in its order. The Brush, Eraser and Clone Stamp have none (#17812). The
/// Crop preset stores no ratio, so the Crop options bar's saved-preset list stays empty. The options a
/// preset leaves out are at the tool's defaults when it is chosen ([`is_bundled`]).
pub fn builtin() -> Vec<ToolPreset> {
    let brush = |size: f32, hardness: f32| json!({"brush": {"size": size, "hardness": hardness}});
    let options = |o: Value| json!({ "toolOptions": o });
    let preset = |name: &str, tool: &str, options: Value| ToolPreset { name: name.into(), tool: tool.into(), options };
    vec![
        preset("Healing 30 px", "healing", brush(30.0, 1.0)),
        preset("Square Selection", "rectMarquee", options(json!({"marquee_style": "fixedRatio", "marquee_width": 1.0, "marquee_height": 1.0}))),
        preset("Selection 1920 x 1080 px", "rectMarquee", options(json!({"marquee_style": "fixedSize", "marquee_width": 1920.0, "marquee_height": 1080.0}))),
        preset("Magnetic Lasso Feathered 2 px", "magneticLasso", options(json!({"feather": 2.0}))),
        preset("Crop Keeping Pixels", "crop", options(json!({"crop": {"deletePixels": false}}))),
        preset("Fill Exact Color", "paintBucket", options(json!({"tolerance": 0.0, "anti_alias": false}))),
        preset("Fill All Matching Pixels", "paintBucket", options(json!({"contiguous": false}))),
        preset("Pen Shape Layer", "pen", options(json!({"vector_mode": "shape"}))),
        preset("Body Text 12 pt", "type", options(json!({"type_size": 12.0}))),
        preset("Heading 36 pt", "type", options(json!({"type_size": 36.0}))),
        preset("Vertical Text 24 pt", "verticalType", options(json!({"type_size": 24.0}))),
        preset("Rounded Rectangle 16 px", "rectangle", options(json!({"corner_radius": 16.0}))),
        preset("Ellipse Work Path", "ellipseShape", options(json!({"shape_mode": "path"}))),
        preset("Hexagon", "polygon", options(json!({"polygon_sides": 6}))),
        preset("Octagon", "polygon", options(json!({"polygon_sides": 8}))),
        preset("Arrow 3 px", "line", options(json!({"line_weight": 3.0, "arrow_end": true}))),
        preset("Line 8 px", "line", options(json!({"line_weight": 8.0}))),
        preset("Custom Shape Work Path", "customShape", options(json!({"shape_mode": "path"}))),
        preset("Radial Gradient", "gradient", options(json!({"gradient_style": "radial"}))),
        preset("Reflected Gradient", "gradient", options(json!({"gradient_style": "reflected"}))),
        preset("Background Eraser Once 40 px", "backgroundEraser", {
            let mut o = brush(40.0, 1.0);
            o["toolOptions"] = json!({"bg_sampling": "once"});
            o
        }),
    ]
}

/// Whether a preset is one of ours: it has the tool and the options of a preset in [`builtin`] or a bundled set,
/// under any name. Those name only the options that differ from the tool's defaults, so the shell puts the tool's
/// other options back to their defaults when one is chosen (#31884). A user's preset without an option leaves that
/// option alone instead.
pub fn is_bundled(preset: &ToolPreset) -> bool {
    static BUNDLED: LazyLock<Vec<ToolPreset>> = LazyLock::new(|| [builtin(), print_size_set(), type_set()].concat());
    BUNDLED.iter().any(|bundled| norm(&bundled.tool) == norm(&preset.tool) && same_options(&bundled.options, &preset.options))
}

/// Whether two presets' options are the same. Saving a number as JSON text can change its last digit.
fn same_options(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Object(a), Value::Object(b)) => a.len() == b.len() && a.iter().all(|(key, a)| b.get(key).is_some_and(|b| same_options(a, b))),
        (Value::Number(a), Value::Number(b)) => match (a.as_f64(), b.as_f64()) {
            (Some(a), Some(b)) => (a - b).abs() <= 1e-9 * a.abs().max(1.0),
            _ => a == b,
        },
        (a, b) => a == b,
    }
}

/// The id `tool.presets.loadSet` takes for [`print_size_set`].
pub const PRINT_SIZE_SET: &str = "printSize";

/// The resolution the print-size marquee presets are sized at: the marquee keeps its Fixed Size
/// in pixels and shows it in the stored unit at the document's resolution.
const PRINT_SIZE_PPI: f64 = 300.0;

/// The bundled print-size set (#19810): Rectangular Marquee presets at 4 x 6 in, 5 x 7 in,
/// 8 x 10 in, A3 and A4, then Crop presets at the same sizes in the same order (our own names).
/// A marquee preset is a Fixed Size shown in inches or millimetres; a crop preset is a W x H
/// with no resolution, so the document's resolution applies.
pub fn print_size_set() -> Vec<ToolPreset> {
    use crate::prefs::Unit;
    // (name of the size, width, height, unit)
    let sizes: [(&str, f64, f64, Unit); 5] = [
        ("4 x 6 in", 4.0, 6.0, Unit::Inches),
        ("5 x 7 in", 5.0, 7.0, Unit::Inches),
        ("8 x 10 in", 8.0, 10.0, Unit::Inches),
        ("A3 297 x 420 mm", 297.0, 420.0, Unit::Millimeters),
        ("A4 210 x 297 mm", 210.0, 297.0, Unit::Millimeters),
    ];
    let px = |v: f64, unit: Unit| unit.to_px(v, PRINT_SIZE_PPI, 0.0, 72.0);
    let text = |v: f64, unit: Unit| format!("{v} {}", unit.suffix());
    let marquees = sizes.iter().map(|&(size, w, h, unit)| ToolPreset {
        name: format!("Selection {size}"),
        tool: "rectMarquee".into(),
        options: json!({"toolOptions": {
            "marquee_style": "fixedSize",
            "marquee_width": px(w, unit),
            "marquee_height": px(h, unit),
            "marquee_unit": unit.name(),
            "marquee_height_unit": unit.name(),
        }}),
    });
    let crops = sizes.iter().map(|&(size, w, h, unit)| ToolPreset {
        name: format!("Crop {size}"),
        tool: "crop".into(),
        options: json!({"toolOptions": {"crop_ratio": "whr", "crop_width": text(w, unit), "crop_height": text(h, unit)}}),
    });
    marquees.chain(crops).collect()
}

/// The id `tool.presets.loadSet` takes for [`type_set`].
pub const TYPE_SET: &str = "type";

/// The bundled type set (#17820): Horizontal Type presets in the two families every install has, the bundled Inter in
/// each of its bundled styles and JetBrains Mono, at 9, 12, 24 and 48 pt (our own choice and names), family by family,
/// style by style, smallest size first.
pub fn type_set() -> Vec<ToolPreset> {
    const FAMILIES: [(&str, &[&str]); 2] = [("Inter", &["Regular", "Medium", "SemiBold"]), ("JetBrains Mono", &["Regular"])];
    const SIZES: [f32; 4] = [9.0, 12.0, 24.0, 48.0];
    FAMILIES
        .iter()
        .flat_map(|&(family, styles)| styles.iter().map(move |&style| (family, style)))
        .flat_map(|(family, style)| {
            SIZES.iter().map(move |&size| ToolPreset {
                name: format!("Type {family} {style} {size} pt"),
                tool: "type".into(),
                options: json!({"toolOptions": {"type_font": family, "type_style": style, "type_size": size}}),
            })
        })
        .collect()
}

/// The tool presets as they were when last loaded or saved (#26029), in a session slot. `None`: not loaded or saved in
/// this session, so the list a session starts with, the default presets, is what a change is measured against.
#[derive(Default)]
struct LoadedToolPresets(Option<Vec<ToolPreset>>);

/// Notes the tool presets as they are now as loaded or saved: [`tool_presets_changed`] is false until the next change.
pub fn mark_tool_presets_loaded(s: &mut Session) {
    let now = s.presets().tool_presets.clone();
    s.slot_or_default_mut::<LoadedToolPresets>().0 = Some(now);
}

/// Whether the tool presets differ from what they were when last loaded (the preferences at startup, a reset, a set or a
/// file) or saved: only then does replacing them ask to save them first. An append onto presets that already differed
/// leaves them changed, since the presets they held still are in no file.
pub fn tool_presets_changed(s: &Session) -> bool {
    match &s.slot_or_default::<LoadedToolPresets>().0 {
        Some(loaded) => *loaded != s.presets().tool_presets,
        None => s.presets().tool_presets != builtin(),
    }
}

/// How a set comes into the list: in place of it, or after it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Replace,
    Append,
}

/// The `mode` param: `"append"` or `"replace"`, else `default` when it is left out (`None`: it is required).
fn mode_param(p: &Value, cmd: &str, default: Option<Mode>) -> Result<Mode> {
    match (p.get("mode"), default) {
        (None | Some(Value::Null), Some(mode)) => Ok(mode),
        (Some(Value::String(m)), _) if m == "replace" => Ok(Mode::Replace),
        (Some(Value::String(m)), _) if m == "append" => Ok(Mode::Append),
        (None | Some(Value::Null), None) => Err(bad(cmd, "missing `mode` (\"append\" or \"replace\")")),
        (Some(other), _) => Err(bad(cmd, format!("`mode` is \"append\" or \"replace\", not {other}"))),
    }
}

/// Resolve an optional occurrence among exact name matches. Legacy calls select the first.
pub fn preset_index(presets: &[ToolPreset], name: &str, occurrence: usize) -> Option<usize> {
    presets.iter().enumerate().filter(|(_, p)| p.name == name).nth(occurrence).map(|(i, _)| i)
}

fn requested_index(presets: &[ToolPreset], name: &str, p: &Value, cmd: &str) -> Result<usize> {
    let occurrence = match p.get("occurrence") {
        None | Some(Value::Null) => 0,
        Some(v) => v.as_u64().and_then(|n| usize::try_from(n).ok()).ok_or_else(|| bad(cmd, "`occurrence` must be a non-negative integer"))?,
    };
    preset_index(presets, name, occurrence).ok_or_else(|| bad(cmd, format!("no tool preset \"{name}\" at occurrence {occurrence}")))
}

/// Replace installs the set. Append inserts each row at the end or in tool order when sorting is on.
/// Every preset keeps its name, also one the list already has: a row is addressed by its name and occurrence
/// (see [`preset_index`]).
/// A list that would pass `MAX_PRESETS` is refused and nothing changes.
fn take_in(s: &mut Session, set: Vec<ToolPreset>, mode: Mode, cmd: &str) -> Result<usize> {
    let added = set.len();
    let before = if mode == Mode::Replace { 0 } else { s.presets().tool_presets.len() };
    if before + added > MAX_PRESETS {
        return Err(bad(cmd, format!("at most {MAX_PRESETS} tool presets can be saved; delete some first")));
    }
    // An append keeps the presets the list holds that no file has, so a list with unsaved changes stays changed.
    let unsaved = tool_presets_changed(s);
    let sorted = s.presets().tool_presets_sorted;
    let presets = match mode {
        Mode::Replace => {
            let mut presets = set;
            if sorted {
                sort(&mut presets);
            }
            presets
        }
        Mode::Append => {
            let mut presets = s.presets().tool_presets.clone();
            if sorted {
                sort(&mut presets);
            }
            for preset in set {
                insert(&mut presets, preset, sorted);
            }
            presets
        }
    };
    s.presets_mut().tool_presets = presets;
    if mode == Mode::Replace || !unsaved {
        mark_tool_presets_loaded(s);
    }
    presets_changed(s);
    Ok(added)
}

/// `tool.presets.loadSet`: replace the list with a bundled set, or append the set after the last
/// row in its order (see [`take_in`]).
fn load_set(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "tool.presets.loadSet";
    let set = match req_str(p, "set", CMD)? {
        PRINT_SIZE_SET => print_size_set(),
        TYPE_SET => type_set(),
        other => return Err(bad(CMD, format!("no bundled tool preset set \"{other}\" (sets: \"{PRINT_SIZE_SET}\", \"{TYPE_SET}\")"))),
    };
    let mode = mode_param(p, CMD, None)?;
    let added = take_in(s, set, mode, CMD)?;
    Ok(json!({"presets": s.presets().tool_presets.len(), "added": added}))
}

/// The largest tool preset set file `tool.presets.load` reads.
pub const MAX_SET_BYTES: u64 = 16 << 20;

/// The most sets saved outside the tool presets folder that are remembered; saving another forgets the oldest.
pub const MAX_SAVED_SETS: usize = 100;

/// The most set files listed from the tool presets folder, the first by name.
pub const MAX_FOLDER_SETS: usize = 1000;

/// The extension of a saved tool preset set: the preset file Edit › Presets › Export/Import Presets writes, holding tool
/// presets alone.
pub const SET_EXTENSION: &str = "pcpresets";

/// The name a saved set is listed under: its file name without the extension. The system's own path rules apply: a
/// backslash is part of a file name where it separates no folders.
pub fn saved_set_name(path: &str) -> String {
    Path::new(path).file_stem().map_or_else(|| path.to_owned(), |name| name.to_string_lossy().into_owned())
}

/// The user's tool preset sets, as (name, path), by name: every set file in the tool presets folder, whoever wrote it,
/// and the sets `tool.presets.save` wrote elsewhere, while their file exists. Reads the disk at each call. A folder that
/// is there but can't be listed is an error, not an empty folder.
pub fn saved_sets(s: &Session) -> std::io::Result<Vec<(String, String)>> {
    let presets = s.presets();
    sets_on_disk(presets.tool_presets_folder.as_deref(), &presets.tool_preset_sets)
}

/// [`saved_sets`] without a session, so a thread of its own can read the disk: the sets in `folder` and those of the
/// `remembered` paths whose file exists. Fails when the folder exists and can't be read, so a caller keeps what it knew
/// instead of taking a partial list for the whole.
pub fn sets_on_disk(folder: Option<&Path>, remembered: &[String]) -> std::io::Result<Vec<(String, String)>> {
    let mut sets = match folder {
        Some(folder) => folder_sets(folder, MAX_FOLDER_SETS)?,
        None => Vec::new(),
    };
    let real = OnceCell::new();
    let elsewhere = remembered.iter().filter(|path| !in_folder(folder, &real, path) && still_there(path));
    sets.extend(elsewhere.map(|path| (saved_set_name(path), path.clone())));
    sets.sort_by_cached_key(|(name, path)| set_order(name, path));
    Ok(sets)
}

/// The key sets are sorted by: the name, upper and lower case alike.
fn set_order(name: &str, path: &str) -> (String, String, String) {
    (name.to_lowercase(), name.to_owned(), path.to_owned())
}

/// Whether `path` has a set file's extension, in upper or lower case.
fn is_set_file(path: &Path) -> bool {
    path.extension().is_some_and(|extension| extension.eq_ignore_ascii_case(SET_EXTENSION))
}

/// The set files directly in `folder`, the first `most` by name; none when it is not there (the first Load, Save or
/// Replace dialog makes it, see [`dialog_folder`]). A folder or an entry that can't be read is an error. A file whose
/// path is not Unicode is left out: no command could name it. However many files there are, only `most` are kept in
/// memory, and only one that would be among them is looked at.
fn folder_sets(folder: &Path, most: usize) -> std::io::Result<Vec<(String, String)>> {
    let entries = match std::fs::read_dir(folder) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    let mut first = std::collections::BTreeSet::new();
    for entry in entries {
        let path = entry?.path();
        if !is_set_file(&path) {
            continue;
        }
        let Some(text) = path.to_str() else { continue };
        let key = set_order(&saved_set_name(text), text);
        let listed = first.len() < most || first.last().is_some_and(|last| key < *last);
        if listed && path.is_file() {
            first.insert(key);
            if first.len() > most {
                first.pop_last();
            }
        }
    }
    Ok(first.into_iter().map(|(_, name, path)| (name, path)).collect())
}

/// Whether reading `folder` lists the set file `path`, also when the two spell the folder differently.
/// `real` keeps the folder's resolved path, so that many paths resolve it once.
fn in_folder(folder: Option<&Path>, real: &OnceCell<Option<PathBuf>>, path: &str) -> bool {
    let path = Path::new(path);
    let (Some(folder), Some(parent)) = (folder, path.parent()) else { return false };
    let real = || real.get_or_init(|| std::fs::canonicalize(folder).ok()).as_deref();
    let same = || real().is_some_and(|real| std::fs::canonicalize(parent).is_ok_and(|parent| parent == real));
    is_set_file(path) && (folder == parent || same())
}

/// Whether a remembered set's file still exists. The web build has no files to ask about and keeps every one.
fn still_there(path: &str) -> bool {
    cfg!(target_arch = "wasm32") || Path::new(path).is_file()
}

/// The tool presets folder for a file dialog to start in, made when it is not there yet. `None` without one, or when
/// it can't be made.
pub fn dialog_folder(s: &Session) -> Option<PathBuf> {
    let folder = s.presets().tool_presets_folder.clone()?;
    std::fs::create_dir_all(&folder).ok()?;
    Some(folder)
}

/// Restores what a preferences file holds of the Tool Presets panel: the presets (entry by entry, see [`load`]), Sort
/// by Tool and the saved sets (without blank paths and at most the newest [`MAX_SAVED_SETS`], so a hand-edited file
/// can't make the list unbounded). What the file leaves out stays. A sorted list the file left out (the built-in set,
/// in its own order) comes back sorted.
pub(crate) fn restore(st: &mut super::PresetState, presets: Option<Value>, sorted: Option<bool>, sets: Option<Vec<String>>) {
    if let Some(presets) = presets {
        st.tool_presets = load(presets);
    }
    if let Some(sorted) = sorted {
        st.tool_presets_sorted = sorted;
    }
    if let Some(mut sets) = sets {
        sets.retain(|path| !path.trim().is_empty());
        let over = sets.len().saturating_sub(MAX_SAVED_SETS);
        sets.drain(..over);
        st.tool_preset_sets = sets;
    }
    if st.tool_presets_sorted {
        sort(&mut st.tool_presets);
    }
}

/// Lists `path` among the saved sets (once, as the newest), forgetting the oldest past [`MAX_SAVED_SETS`]. A file in the
/// tool presets folder is listed from there and takes no place among them.
fn remember_set(s: &mut Session, path: &str) {
    if in_folder(s.presets().tool_presets_folder.as_deref(), &OnceCell::new(), path) {
        return;
    }
    let st = &mut **s.presets_mut();
    st.tool_preset_sets.retain(|known| known != path);
    st.tool_preset_sets.push(path.to_string());
    let over = st.tool_preset_sets.len().saturating_sub(MAX_SAVED_SETS);
    st.tool_preset_sets.drain(..over);
    presets_changed(s);
}

/// `tool.presets.save`: every tool preset (also those Current Tool Only hides) as a preset file, written to `path` and
/// listed among the saved sets, or handed back as base64 `data`. `listOnly` lists a file the caller has written itself.
fn save(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "tool.presets.save";
    let path = match p.get("path") {
        None | Some(Value::Null) => None,
        Some(Value::String(path)) if !path.trim().is_empty() => Some(path.clone()),
        Some(_) => return Err(bad(CMD, "`path` must be a file path")),
    };
    let list_only = match p.get("listOnly") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => return Err(bad(CMD, "`listOnly` must be true or false")),
    };
    let count = s.presets().tool_presets.len();
    if list_only {
        let path = path.ok_or_else(|| bad(CMD, "`listOnly` needs the `path` of the written file"))?;
        remember_set(s, &path);
        return Ok(json!({"count": count, "path": path, "name": saved_set_name(&path)}));
    }
    let file = crate::edit_menu_cmds::PresetFile {
        format: crate::edit_menu_cmds::PRESET_FORMAT.into(),
        version: 1,
        tool_presets: s.presets().tool_presets.clone(),
        ..Default::default()
    };
    let bytes = serde_json::to_vec_pretty(&file).map_err(|e| crate::EngineError::Other(e.to_string()))?;
    match path {
        Some(path) => {
            crate::file_cmds::write_file(&path, &bytes)?;
            remember_set(s, &path);
            mark_tool_presets_loaded(s);
            Ok(json!({"count": count, "path": path, "name": saved_set_name(&path)}))
        }
        None => Ok(json!({"count": count, "data": photocraft_paint::tile::b64_encode(&bytes)})),
    }
}

/// `tool.presets.load`: the tool presets of a preset file, appended (the default) or in place of the list (see
/// [`take_in`]). A file that is not a preset file, holds no tool presets or holds a damaged one is refused as a whole
/// and the list stays as it was.
fn load_file(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "tool.presets.load";
    let mode = mode_param(p, CMD, Some(Mode::Append))?;
    let (bytes, _) = crate::preset_import_cmds::file_bytes_limited(p, CMD, "a .pcpresets file", MAX_SET_BYTES)?;
    let refused = || bad(CMD, "not a tool preset file (a .pcpresets file Save Tool Presets… or Export Presets wrote)");
    let file: crate::edit_menu_cmds::PresetFile = serde_json::from_slice(&bytes).map_err(|_| refused())?;
    if file.format != crate::edit_menu_cmds::PRESET_FORMAT {
        return Err(refused());
    }
    if file.tool_presets.is_empty() {
        return Err(bad(CMD, "the file holds no tool presets"));
    }
    let mut set = Vec::with_capacity(file.tool_presets.len());
    for mut preset in file.tool_presets {
        // A preset an older build saved under a numbered name has its real name back, and no marker stays in its options.
        take_real_name(&mut preset);
        preset.name = checked_name(&preset.name, CMD)?;
        if preset.tool.trim().is_empty() || !preset.options.is_object() {
            return Err(bad(CMD, format!("tool preset \"{}\" has no tool or no options", preset.name)));
        }
        set.push(preset);
    }
    let added = take_in(s, set, mode, CMD)?;
    Ok(json!({"presets": s.presets().tool_presets.len(), "added": added}))
}

fn list(s: &mut Session, p: &Value) -> Result<Value> {
    let filter = str_param(p, "tool").map(norm);
    // Counted over the whole list, as [`preset_index`] counts, also when `tool` leaves rows out.
    let mut seen = HashMap::<&str, usize>::new();
    let mut items = Vec::new();
    for t in &s.presets().tool_presets {
        let count = seen.entry(&t.name).or_default();
        let occurrence = *count;
        *count += 1;
        if filter.as_ref().is_none_or(|f| norm(&t.tool) == *f) {
            items.push(json!({"name": t.name, "tool": t.tool, "occurrence": occurrence}));
        }
    }
    let sets = saved_sets(s).map_err(|error| crate::EngineError::Other(format!("tool.presets.list: the tool presets folder can't be read: {error}")))?;
    let sets: Vec<Value> = sets.into_iter().map(|(name, path)| json!({"name": name, "path": path})).collect();
    Ok(json!({"presets": items, "sortByTool": s.presets().tool_presets_sorted, "sets": sets, "changed": tool_presets_changed(s)}))
}

fn new_preset(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "tool.presets.new";
    let tool = req_str(p, "tool", CMD)?.to_string();
    let mut options = p.get("options").cloned().unwrap_or_else(|| json!({}));
    if !options.is_object() {
        return Err(bad(CMD, "`options` must be an object"));
    }
    // Only [`to_saved`] writes this key: a preset made with it would be renamed at the next load.
    if options.get(SAME_NAME).is_some() {
        return Err(bad(CMD, format!("`options` must not use the reserved key `{SAME_NAME}`")));
    }
    // Brush-based tools carry the current brush unless the caller sent one.
    let brushy = [
        "brush",
        "pencil",
        "eraser",
        "clonestamp",
        "healing",
        "spothealing",
        "historybrush",
        "arthistorybrush",
        "blur",
        "sharpen",
        "smudge",
        "dodge",
        "burn",
        "sponge",
        "mixerbrush",
        "colorreplacement",
        "backgrounderaser",
    ];
    if options.get("brush").is_none() && brushy.contains(&norm(&tool).as_str()) {
        options["brush"] = serde_json::to_value(&*s.tools.brush).unwrap_or(Value::Null);
    }
    if options.get("gradient").is_none() && is_gradient_tool(&tool) {
        options["gradient"] = serde_json::to_value(&s.presets().gradient).unwrap_or(Value::Null);
    }
    if p.get("includeColor").and_then(Value::as_bool).unwrap_or(false) {
        let f = s.tools.foreground;
        options["foreground"] = json!(f);
    }
    if s.presets().tool_presets.len() >= MAX_PRESETS {
        return Err(bad(CMD, format!("at most {MAX_PRESETS} tool presets can be saved; delete some first")));
    }
    let base = match p.get("name") {
        None | Some(Value::Null) => tool.clone(),
        Some(Value::String(n)) if n.trim().is_empty() => tool.clone(),
        Some(Value::String(n)) => cut_name(n, CMD)?,
        Some(_) => return Err(bad(CMD, "`name` must be a string")),
    };
    let groups = [Group::new("", s.presets().tool_presets.clone())];
    let name = super::unique_name(&groups, &base);
    let st = &mut **s.presets_mut();
    insert(&mut st.tool_presets, ToolPreset { name: name.clone(), tool: tool.clone(), options }, st.tool_presets_sorted);
    presets_changed(s);
    Ok(json!({"name": name, "tool": tool}))
}

/// Whether a stored `foreground` is `[r, g, b]` or `[r, g, b, a]` numbers, the only form
/// choosing a preset accepts.
fn is_stored_color(value: &Value) -> bool {
    value.as_array().is_some_and(|channels| matches!(channels.len(), 3 | 4) && channels.iter().all(Value::is_number))
}

fn is_gradient_tool(tool: &str) -> bool {
    norm(tool) == "gradient"
}

/// The gradient a Gradient tool preset stores; `None` for other tools' presets and for one saved without a gradient.
fn stored_gradient(t: &ToolPreset, cmd: &str) -> Result<Option<GradientPreset>> {
    let Some(value) = t.options.get("gradient").filter(|v| !v.is_null() && is_gradient_tool(&t.tool)) else { return Ok(None) };
    let damaged = || bad(cmd, format!("tool preset \"{}\": its `gradient` is damaged", t.name));
    let gradient = GradientPreset::deserialize(value).map_err(|_| damaged())?;
    // Channels are 0..1, give or take a rounding error: a 0..255 colour would paint as a flat, clipped band.
    let sound_color = |c: &StopColor| match c {
        StopColor::Rgb(rgb) => rgb.iter().all(|v| (-0.001..=1.001).contains(v)),
        StopColor::Foreground | StopColor::Background => true,
    };
    let sound = gradient.stops.len() >= 2
        && gradient.stops.iter().all(|(at, color)| at.is_finite() && sound_color(color))
        && gradient.opacity.iter().all(|(at, opacity)| at.is_finite() && opacity.is_finite())
        && gradient.color_midpoints.iter().chain(&gradient.opacity_midpoints).all(|v| v.is_finite());
    if sound { Ok(Some(gradient)) } else { Err(damaged()) }
}

fn select(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "tool.presets.select";
    let name = preset_key(p, CMD)?;
    let defer_brush = match p.get("deferBrush") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(on)) => *on,
        Some(_) => return Err(bad(CMD, "`deferBrush` must be true or false")),
    };
    let at = requested_index(&s.presets().tool_presets, name, p, CMD)?;
    let t = s.presets().tool_presets[at].clone();
    // Validate before applying the brush too: an invalid colour must leave the preset unapplied.
    let foreground = match t.options.get("foreground") {
        None => s.tools.foreground,
        Some(value) => {
            if !is_stored_color(value) {
                return Err(bad(CMD, "`foreground` must be [r, g, b] or [r, g, b, a] numbers"));
            }
            crate::commands::color_param(CMD, &t.options, "foreground", s.tools.foreground)?
        }
    };
    let gradient = stored_gradient(&t, CMD)?;
    // The desktop shell can hand over the destination tool's typed brush and apply the
    // preset brush after switching tools. Headless callers have no shell, so a deferred
    // request without that handoff still applies the brush here.
    let mut apply_brush = true;
    if defer_brush && let Some(patch) = t.options.get("brush").filter(|b| b.is_object()) {
        let staged = s.take_tool_preset_brush_base(name);
        if staged.is_some() || p.get("brushBase").is_some() {
            apply_brush = false;
            let base = match staged {
                Some(base) => base,
                None => match p.get("brushBase") {
                    Some(value) => serde_json::from_value::<photocraft_paint::BrushSettings>(value.clone())
                        .map_err(|e| bad(CMD, format!("invalid destination brush: {e}")))?,
                    None => (*s.tools.brush).clone(),
                },
            };
            let mut brush = brush_over(&base, patch).map_err(|e| bad(CMD, format!("tool preset \"{}\": {e}", t.name)))?;
            crate::brush_defs::validate_brush(&brush, CMD).map_err(|e| naming(e, &t.name))?;
            s.load_brush_tips(&mut brush).map_err(|e| bad(CMD, format!("tool preset \"{}\": {e}", t.name)))?;
        }
    }
    if let Some(b) = t.options.get("brush").filter(|b| b.is_object()).filter(|_| apply_brush) {
        super::call(s, "tools.setBrush", json!({"brush": b}))?;
        // A tool preset stores brush settings, not a library-preset selection. Do not let a later
        // unnamed Update Brush save these settings over the previously selected library preset.
        s.tools.current_preset = None;
        s.tools.current_preset_occurrence = 0;
        s.tools.pending_preset_entry = None;
        s.tools.brush_changed();
    }
    if t.options.get("foreground").is_some() {
        // The preset's colour is a new pick: the model a former foreground was picked in goes with it.
        s.tools.model_roles[0] = None;
    }
    s.tools.foreground = foreground;
    // The tool's gradient alone: the active layer, even a gradient fill, stays as it is.
    if let Some(gradient) = gradient.filter(|g| *g != s.presets().gradient) {
        s.presets_mut().gradient = gradient;
        presets_changed(s);
    }
    Ok(json!({"name": t.name, "tool": t.tool, "options": t.options}))
}

/// `brushBase` is a transient desktop preflight input, not part of the recorded preset choice.
pub(crate) fn journal_params(_: &Session, id: &str, params: &mut Value) {
    if id == "tool.presets.select"
        && let Some(object) = params.as_object_mut()
    {
        object.remove("brushBase");
    }
}

impl Session {
    /// Stage the desktop's typed destination brush for the immediately following deferred select.
    pub fn stage_tool_preset_brush_base(&mut self, preset: &str, base: photocraft_paint::BrushSettings) -> bool {
        if self.staged_tool_preset_brush_base.is_some() {
            return false;
        }
        self.staged_tool_preset_brush_base = Some((preset.to_owned(), base));
        true
    }

    /// Clear an unused staged brush if selection fails before consuming the handoff.
    pub fn clear_staged_tool_preset_brush_base(&mut self, preset: &str) {
        if self.staged_tool_preset_brush_base.as_ref().is_some_and(|(name, _)| name == preset) {
            self.staged_tool_preset_brush_base = None;
        }
    }

    fn take_tool_preset_brush_base(&mut self, preset: &str) -> Option<photocraft_paint::BrushSettings> {
        match self.staged_tool_preset_brush_base.take() {
            Some((name, base)) if name == preset => Some(base),
            Some(staged) => {
                self.staged_tool_preset_brush_base = Some(staged);
                None
            }
            None => None,
        }
    }
}

/// Empty is a real tool-preset identity. Whitespace-only keys must not alias it; non-empty keys keep their existing parsing.
fn preset_key<'a>(p: &'a Value, cmd: &str) -> Result<&'a str> {
    match p.get("preset").and_then(Value::as_str) {
        Some("") => Ok(""),
        _ => req_str(p, "preset", cmd),
    }
}

/// Names the tool preset at `at` `name`, unless another preset has that name. Its own name is always accepted, also
/// when it shares it.
fn rename_at(s: &mut Session, at: usize, name: &str, cmd: &str) -> Result<()> {
    let presets = &s.presets().tool_presets;
    if presets.get(at).is_some_and(|preset| preset.name != name) && presets.iter().any(|preset| preset.name == name) {
        return Err(bad(cmd, format!("a preset named \"{name}\" already exists")));
    }
    let st = &mut **s.presets_mut();
    let Some(preset) = st.tool_presets.get_mut(at) else { return Err(bad(cmd, format!("no preset {at}"))) };
    let renamed = preset.name != name;
    preset.name = name.to_owned();
    if st.tool_presets_sorted {
        sort(&mut st.tool_presets);
    } else if renamed {
        // Only the renamed preset moves: other tools and the neighbours keep their manual order.
        let tool = norm(&preset.tool);
        let key = sort_key(preset);
        let different = |p: &ToolPreset| norm(&p.tool) != tool;
        let start = st.tool_presets[..at].iter().rposition(different).map_or(0, |i| i + 1);
        let end = st.tool_presets[at..].iter().position(different).map_or(st.tool_presets.len(), |i| at + i);
        let preset = st.tool_presets.remove(at);
        let to = st.tool_presets[start..end - 1].iter().position(|p| sort_key(p) > key).map_or(end - 1, |i| start + i);
        st.tool_presets.insert(to, preset);
    }
    presets_changed(s);
    Ok(())
}

fn edit(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "tool.presets.edit";
    let action = req_str(p, "action", CMD)?.to_string();
    if !matches!(action.as_str(), "rename" | "delete") {
        return Err(bad(CMD, "tool presets support rename and delete"));
    }
    if action == "rename" {
        let from = preset_key(p, CMD)?;
        let allow_empty = p.get("allowEmptyName").and_then(Value::as_bool) == Some(true);
        // A longer name is cut, not refused.
        let name = match p.get("name").and_then(Value::as_str) {
            Some("") if allow_empty => String::new(),
            _ => cut_name(req_str(p, "name", CMD)?, CMD)?,
        };
        // Tool presets have only the unnamed store: preserve the shared edit path's refusal of a named group.
        if str_param(p, "group").is_some() {
            return Err(bad(CMD, format!("no preset \"{from}\"")));
        }
        let at = requested_index(&s.presets().tool_presets, from, p, CMD)?;
        rename_at(s, at, &name, CMD)?;
        return Ok(json!({"name": name}));
    }
    if p.get("occurrence").is_some_and(|v| !v.is_null()) {
        if str_param(p, "group").is_some() {
            return Err(bad(CMD, "tool presets have no named groups"));
        }
        let name = preset_key(p, CMD)?;
        let at = requested_index(&s.presets().tool_presets, name, p, CMD)?;
        s.presets_mut().tool_presets.remove(at);
        presets_changed(s);
        return Ok(json!({"deleted": 1}));
    }
    // The shared scalar-name parser rejects empty names. Its array delete already addresses exact names, including empty.
    let exact_empty = (p.get("preset").and_then(Value::as_str) == Some("")).then(|| {
        let mut params = p.clone();
        params["preset"] = json!([""]);
        params
    });
    let mut groups = vec![Group::new("", std::mem::take(&mut s.presets_mut().tool_presets))];
    let r = edit_groups(&mut groups, &action, exact_empty.as_ref().unwrap_or(p), CMD);
    let st = &mut **s.presets_mut();
    st.tool_presets = groups.pop().map(|g| g.items).unwrap_or_default();
    let r = r?;
    if st.tool_presets_sorted {
        sort(&mut st.tool_presets);
    }
    presets_changed(s);
    Ok(r)
}

/// Preset Manager: renames the tool preset at `at` as the Tool Presets panel does (`tool.presets.edit`), but by its
/// row: a loaded set can hold a name twice.
pub(crate) fn manager_rename(s: &mut Session, at: usize, name: &str, cmd: &str) -> Result<()> {
    let name = cut_name(name, cmd)?;
    rename_at(s, at, &name, cmd)
}

/// Preset Manager: deletes the tool preset at `at`, by its row as [`manager_rename`] does.
pub(crate) fn manager_delete(s: &mut Session, at: usize, cmd: &str) -> Result<()> {
    if at >= s.presets().tool_presets.len() {
        return Err(bad(cmd, format!("no preset {at}")));
    }
    s.presets_mut().tool_presets.remove(at);
    presets_changed(s);
    Ok(())
}

/// Preset Manager: moves the tool preset at `at` to `to`.
pub(crate) fn manager_move(s: &mut Session, at: usize, to: usize, cmd: &str) -> Result<()> {
    // With Sort by Tool on the list is kept in tool order: a move would be undone by the next rename, delete or load.
    if s.presets().tool_presets_sorted {
        return Err(bad(cmd, "turn off Sort by Tool before moving a tool preset"));
    }
    crate::move_item(&mut s.presets_mut().tool_presets, at, to).ok_or_else(|| bad(cmd, format!("no preset {at}")))?;
    presets_changed(s);
    Ok(())
}

/// The tools whose presets Convert All turns into brush presets: the ones measured in the
/// reference application (#19841). Presets of other brush tools, Healing Brush and Background
/// Eraser among them, are not converted.
const CONVERTIBLE: &[&str] = &["brush", "pencil", "eraser", "mixerbrush", "clonestamp", "historybrush", "blur", "dodge"];

/// The brush group Convert All fills; a further run takes `… 2`, `… 3` (the first free number).
pub const CONVERTED_GROUP: &str = "Converted Tool Presets";

fn convertible(t: &ToolPreset) -> bool {
    CONVERTIBLE.contains(&norm(&t.tool).as_str())
}

/// What Convert All answers when no tool preset can become a brush preset; the Tool Presets panel shows it in its alert.
pub const NOTHING_TO_CONVERT: &str = "No tool preset can become a brush preset, so nothing was converted.";

/// Deep-merge `patch` into `base` (objects merge key by key; anything else replaces). Mirrors
/// `merge` in engine-paint's `brush_cmds.rs`, which `tool.presets.select` applies through.
fn merge(base: &mut Value, patch: &Value) {
    match (base, patch) {
        // A different variant of an externally tagged enum (`{"tile":…}` → `{"procedural":…}`)
        // replaces the old one instead of merging into a two-variant object.
        (Value::Object(b), Value::Object(p)) if b.len() == 1 && p.len() == 1 && b.keys().next() != p.keys().next() => {
            *b = p.clone();
        }
        (Value::Object(b), Value::Object(p)) => {
            for (k, v) in p {
                match b.get_mut(k) {
                    Some(bv) if bv.is_object() && v.is_object() => merge(bv, v),
                    _ => {
                        b.insert(k.clone(), v.clone());
                    }
                }
            }
        }
        (b, p) => *b = p.clone(),
    }
}

/// `patch` laid over `base` as `tool.presets.select` lays it (through `tools.setBrush`, whose
/// `merge_brush` in engine-paint's `brush_cmds.rs` this mirrors): a legacy `pose.overrideTilt`
/// sets the axes the patch leaves out, and a new size without its own `dualBrush.size` resizes an
/// enabled Dual Brush in proportion.
fn brush_over(base: &photocraft_paint::BrushSettings, patch: &Value) -> std::result::Result<photocraft_paint::BrushSettings, String> {
    // Bitmaps the patch doesn't touch (sampled tips, pattern tiles: up to megabytes of base64) skip
    // the JSON round trip, as in `merge_brush`.
    let touches = |path: &[&str]| {
        let mut v = patch;
        for k in path {
            match v.get(k) {
                Some(x) => v = x,
                // A non-object on the way replaces the whole section.
                None => return !v.is_object(),
            }
        }
        true
    };
    let mut light = base.clone();
    let tip = (!touches(&["tip"])).then(|| std::mem::take(&mut light.tip));
    let dual_tip = (!touches(&["dualBrush", "tip"])).then(|| std::mem::take(&mut light.dual_brush.tip));
    let pattern = (!touches(&["texture", "pattern"])).then(|| std::mem::take(&mut light.texture.pattern));
    let mut v = serde_json::to_value(&light).map_err(|e| e.to_string())?;
    merge(&mut v, patch);
    if let Some(pose_patch) = patch.get("pose").and_then(Value::as_object)
        && let Some(legacy) = pose_patch.get("overrideTilt")
        && let Some(pose) = v.get_mut("pose").and_then(Value::as_object_mut)
    {
        for axis in ["overrideTiltX", "overrideTiltY"] {
            if !pose_patch.contains_key(axis) {
                pose.insert(axis.to_string(), legacy.clone());
            }
        }
    }
    let mut out: photocraft_paint::BrushSettings = serde_json::from_value(v).map_err(|e| e.to_string())?;
    if let Some(t) = tip {
        out.tip = t;
    }
    out.drop_stale_tip_name(touches(&["tip"]) && !touches(&["tipName"]));
    if let Some(t) = dual_tip {
        out.dual_brush.tip = t;
    }
    if let Some(p) = pattern {
        out.texture.pattern = p;
    } else if !touches(&["texture", "patternId"]) {
        // The patch's own pattern is not the library's any more, as in `merge_brush`.
        out.texture.pattern_id = None;
    }
    let dual_size_set = patch.get("dualBrush").is_some_and(|d| !d.is_object() || d.get("size").is_some());
    if patch.get("size").is_some() && !dual_size_set {
        let new_size = out.size;
        out.size = base.size;
        out.resize_with_dual_brush(new_size);
    }
    Ok(out)
}

/// `e` with the tool preset's name in front of a bad-parameters message, so a refused Convert All
/// says which preset is at fault.
fn naming(e: crate::EngineError, preset: &str) -> crate::EngineError {
    match e {
        crate::EngineError::BadParams { cmd, msg } => crate::EngineError::BadParams { cmd, msg: format!("tool preset \"{preset}\": {msg}") },
        other => other,
    }
}

/// `base`, or `base 2`, `base 3`… the first `taken` does not claim and that fits a brush preset
/// name: an overlong numbered name has its base cut short to make room for the number.
fn fitting_name(base: &str, taken: impl Fn(&str) -> bool) -> String {
    let name = super::unique_name_by(base, &taken);
    if name.chars().count() <= crate::brush_preset_cmds::MAX_NAME {
        return name;
    }
    let cut = |i: usize| {
        let suffix = format!(" {i}");
        let room = crate::brush_preset_cmds::MAX_NAME.saturating_sub(suffix.chars().count());
        format!("{}{suffix}", base.chars().take(room).collect::<String>())
    };
    (2..).map(cut).find(|n| !taken(n)).unwrap_or(name)
}

/// The brush preset a tool preset converts to: its stored brush over the current one (what
/// choosing the preset gives the tool) and, when it includes colour, that colour. Size and tool
/// settings are captured only when the stored brush sets them, so picking the converted preset
/// keeps the tool's values for the rest, as choosing the tool preset does.
fn converted(s: &Session, t: &ToolPreset, name: String, group: &str, cmd: &str) -> Result<photocraft_paint::BrushPreset> {
    let mut brush = (*s.tools.brush).clone();
    let patch = t.options.get("brush").filter(|b| b.is_object());
    if let Some(patch) = patch {
        brush = brush_over(&brush, patch).map_err(|e| bad(cmd, format!("tool preset \"{}\": {e}", t.name)))?;
    }
    crate::brush_defs::validate_brush(&brush, cmd).map_err(|e| naming(e, &t.name))?;
    if patch.is_some() {
        // The painting tools' Opacity takes 1-100 %, as `tools.setBrush` floors it.
        brush.opacity = brush.opacity.max(0.01);
    }
    let color = match t.options.get("foreground") {
        None => false,
        Some(value) if is_stored_color(value) => {
            brush.color = crate::commands::color_param(cmd, &t.options, "foreground", s.tools.foreground).map_err(|e| naming(e, &t.name))?;
            true
        }
        Some(_) => return Err(bad(cmd, format!("tool preset \"{}\": `foreground` must be [r, g, b] or [r, g, b, a] numbers", t.name))),
    };
    let sets = |keys: &[&str]| patch.is_some_and(|p| keys.iter().any(|k| p.get(k).is_some()));
    let captures = photocraft_paint::PresetCaptures {
        size: sets(&["size"]),
        tool_settings: sets(&["mode", "opacity", "flow", "pressureSize", "pressureOpacity"]),
        color,
        pattern: None,
        eraser_mode: None,
    };
    Ok(photocraft_paint::BrushPreset { name, brush, builtin: false, group: group.to_string(), folder: Vec::new(), captures })
}

/// Convert All to Brush Presets: one brush preset per brush-tool preset, in the Tool Presets
/// order and with exactly their names, appended in a new group at the end of the brush list. The
/// tool presets stay. A brush preset that already has the name stays too (#20690): brush presets may
/// share a name, and the commands tell them apart by occurrence.
///
/// `remove` then deletes the converted tool presets, and only those (#19840). With no tool preset to convert it is
/// refused with [`NOTHING_TO_CONVERT`] and changes nothing; the command itself stays enabled, as in the reference.
fn convert_all(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "tool.presets.convertAll";
    let remove = match p.get("remove") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(on)) => *on,
        Some(_) => return Err(bad(CMD, "`remove` must be true or false")),
    };
    let sources: Vec<ToolPreset> = s.presets().tool_presets.iter().filter(|t| convertible(t)).cloned().collect();
    if sources.is_empty() {
        return Err(bad(CMD, NOTHING_TO_CONVERT));
    }
    let group = super::unique_name_by(CONVERTED_GROUP, |g| s.tools.presets.iter().any(|p| p.group == g));
    let mut made: Vec<photocraft_paint::BrushPreset> = Vec::with_capacity(sources.len());
    for t in &sources {
        let name = if t.name.is_empty() {
            // Brush preset commands require a nonempty name. Use the tool name as when creating a preset without a
            // name, numbered when a brush preset has it.
            fitting_name(t.tool.trim(), |n| s.tools.presets.iter().chain(&made).any(|p| p.name.eq_ignore_ascii_case(n)))
        } else {
            t.name.chars().take(crate::brush_preset_cmds::MAX_NAME).collect()
        };
        made.push(converted(s, t, name, &group, CMD)?);
    }
    let names: Vec<String> = made.iter().map(|p| p.name.clone()).collect();
    std::sync::Arc::make_mut(&mut *s.tools.presets).extend(made);
    s.brush_presets_changed();
    let removed: Vec<String> = if remove {
        let st = &mut **s.presets_mut();
        let mut gone = Vec::with_capacity(sources.len());
        st.tool_presets.retain(|t| {
            let converted = sources.contains(t);
            if converted {
                gone.push(t.name.clone());
            }
            !converted
        });
        presets_changed(s);
        gone
    } else {
        Vec::new()
    };
    Ok(json!({"group": group, "converted": names, "count": names.len(), "removed": removed}))
}

/// Whether a preset of `tool` converts to a brush preset: the tools Convert All takes (#19841, #17817).
pub fn converts_to_brush_preset(tool: &str) -> bool {
    CONVERTIBLE.contains(&norm(tool).as_str())
}

/// Convert to Brush Preset: one named tool preset of a brush tool becomes a brush preset of the same name (numbered
/// when the name is taken, unlike Convert All, which keeps it) at the end of the brush presets. The tool preset, the
/// current brush and the foreground stay as they were.
fn convert(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "tool.presets.convert";
    let name = req_str(p, "preset", CMD)?;
    let at = requested_index(&s.presets().tool_presets, name, p, CMD)?;
    let t = s.presets().tool_presets[at].clone();
    if !converts_to_brush_preset(&t.tool) {
        return Err(bad(CMD, format!("\"{name}\" is a preset of the {} tool: only brush tool presets convert to brush presets", t.tool)));
    }
    let taken: std::collections::HashSet<String> = s.tools.presets.iter().map(|p| p.name.to_lowercase()).collect();
    let preset_name = fitting_name(&t.name, |n| taken.contains(&n.to_lowercase()));
    let made = converted(s, &t, preset_name.clone(), "", CMD)?;
    std::sync::Arc::make_mut(&mut *s.tools.presets).push(made);
    s.brush_presets_changed();
    Ok(json!({"name": preset_name, "preset": t.name, "count": s.tools.presets.len()}))
}

/// `tool.presets.reset`: the default presets in place of the list, or (`append`) after it (see [`take_in`]).
fn reset(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "tool.presets.reset";
    let mode = mode_param(p, CMD, Some(Mode::Replace))?;
    let added = take_in(s, builtin(), mode, CMD)?;
    Ok(json!({"presets": s.presets().tool_presets.len(), "added": added}))
}

/// Sort by Tool: on, it sorts the list by tool, then by name, and later presets go to their sorted
/// place; off, the list keeps its current order and later presets go to the end.
fn sort_by_tool(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "tool.presets.sortByTool";
    let on = match p.get("on") {
        None | Some(Value::Null) => !s.presets().tool_presets_sorted,
        Some(Value::Bool(on)) => *on,
        Some(_) => return Err(bad(CMD, "`on` must be true or false")),
    };
    let st = &mut **s.presets_mut();
    st.tool_presets_sorted = on;
    if on {
        sort(&mut st.tool_presets);
    }
    presets_changed(s);
    Ok(json!({"on": on}))
}

pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec {
            id: "tool.presets.list",
            label: "Tool Presets",
            menu: &[],
            shortcut: None,
            params: r##"{"tool":name? (Current Tool Only)} → {presets:[{name,tool,occurrence}],sortByTool,sets:[{name,path}] (the set files in the tool presets folder and those tool.presets.save wrote elsewhere, by name),changed (the list differs from when it was last loaded or saved: a reset, a set or a file in place of it, or appended to an unchanged list, and a save to a `path`, count as that)} (occurrence addresses the row in select, edit and convert: its zero-based place among all rows of that name)"##,
            enabled: always,
            run: list,
            journal: false,
        },
        CommandSpec {
            id: "tool.presets.new",
            label: "New Tool Preset…",
            menu: &[],
            shortcut: None,
            params: r##"{"name":str?=tool (a longer name is cut to 240 characters; a taken name gets " 2", " 3"…),"tool":name ("crop" for Crop presets),"options":{…}? (opaque, but the key sameNamePreset is reserved and refused; "brush" defaults to the current brush for painting tools, "gradient" to the current gradient for the gradient tool),"includeColor":bool=false}"##,
            enabled: always,
            run: new_preset,
            journal: true,
        },
        CommandSpec {
            id: "tool.presets.select",
            label: "Select Tool Preset",
            menu: &[],
            shortcut: None,
            params: r##"{"preset":name,"occurrence":integer?=0,"deferBrush":bool=false} → {name,tool,options} (occurrence is a zero-based exact-name match; applies "brush", "foreground" and a gradient preset's "gradient"; the shell switches tool and options. In recorded Actions, deferBrush lets a following brush step apply the preset brush after the tool switch.)"##,
            enabled: always,
            run: select,
            journal: true,
        },
        CommandSpec {
            id: "tool.presets.edit",
            label: "Edit Tool Presets",
            menu: &[],
            shortcut: None,
            params: r##"{"action":"rename|delete","preset":name|[names] (exact empty name is addressable),"occurrence":integer?=0 (zero-based exact-name match for a scalar preset),"name":str (rename; a longer name is cut to 240 characters),"allowEmptyName":bool=false (rename only; accepts an exactly empty inline name)}"##,
            enabled: always,
            run: edit,
            journal: true,
        },
        CommandSpec {
            id: "tool.presets.reset",
            label: "Reset Tool Presets",
            menu: &[],
            shortcut: None,
            params: r##"{"mode":"replace|append"="replace"} → {presets,added} (append adds the defaults after the last row; every name stays as it is, also a taken one: address such a row with `occurrence`)"##,
            enabled: always,
            run: reset,
            journal: true,
        },
        CommandSpec {
            id: "tool.presets.load",
            label: "Load Tool Presets",
            menu: &[],
            shortcut: None,
            params: r##"{"path":".pcpresets file"?,"data":base64 bytes?,"mode":"append|replace"="append"} → {presets,added} (the file's tool presets; every name stays as it is, also a taken one: address such a row with `occurrence`; a file that is not a preset file or holds a damaged preset changes nothing)"##,
            enabled: always,
            run: load_file,
            journal: true,
        },
        CommandSpec {
            id: "tool.presets.save",
            label: "Save Tool Presets",
            menu: &[],
            shortcut: None,
            params: r##"{"path":".pcpresets file"? (written and listed among the saved sets; else the bytes come back as base64 `data`),"listOnly":bool=false (list `path`, written by the caller, without writing)} → {count,path,name|data} (every tool preset, also those Current Tool Only hides)"##,
            enabled: always,
            run: save,
            journal: false,
        },
        CommandSpec {
            id: "tool.presets.sortByTool",
            label: "Sort by Tool",
            menu: &[],
            shortcut: None,
            params: r##"{"on":bool? (default: toggle)} → {on} (on sorts by tool, then by name, and later presets go to their sorted place; off keeps the current order; saved with the presets)"##,
            enabled: always,
            run: sort_by_tool,
            journal: true,
        },
        CommandSpec {
            id: "tool.presets.convertAll",
            label: "Convert All to Brush Presets",
            menu: &[],
            shortcut: None,
            params: r##"{"remove":bool=false (then delete the converted tool presets)} → {group,converted:[names],count,removed:[tool preset names]} (one brush preset per Brush, Pencil, Eraser, Mixer Brush, Clone Stamp, History Brush, Blur and Dodge tool preset, in list order, into a new group "Converted Tool Presets", then "… 2", "… 3"; each named exactly as its tool preset, also when a brush preset has that name already (an unnamed one gets its tool's name, numbered when a brush preset has it); the other tool presets stay; with none of those tools' presets it is refused and changes nothing)"##,
            enabled: always,
            run: convert_all,
            journal: true,
        },
        CommandSpec {
            id: "tool.presets.convert",
            label: "Convert to Brush Preset",
            menu: &[],
            shortcut: None,
            params: r##"{"preset":name (a tool preset of a brush tool),"occurrence":integer?=0 (zero-based exact-name match)} → {name (the new brush preset, last in the list; a taken name gets " 2", " 3"…),preset,count} (the tool preset stays)"##,
            enabled: always,
            run: convert,
            journal: true,
        },
        CommandSpec {
            id: "tool.presets.loadSet",
            label: "Load Tool Preset Set",
            menu: &[],
            shortcut: None,
            params: r##"{"set":"printSize|type","mode":"append|replace"} → {presets,added} (append adds the set after the last row in its order; every name stays as it is, also a taken one: address such a row with `occurrence`)"##,
            enabled: always,
            run: load_set,
            journal: true,
        },
    ]
}

#[cfg(test)]
#[path = "background_eraser_tool_preset_brush_tests.rs"]
mod background_eraser_tool_preset_brush_tests;

#[cfg(test)]
#[path = "tool_presets_sort_by_tool_tests.rs"]
mod tool_presets_sort_by_tool_tests;

#[cfg(test)]
#[path = "tool_presets_default_set_tests.rs"]
mod tool_presets_default_set_tests;

#[cfg(test)]
#[path = "tool_presets_convert_all_group_tests.rs"]
mod tool_presets_convert_all_group_tests;

#[cfg(test)]
#[path = "tool_presets_convert_all_confirm_tests.rs"]
mod tool_presets_convert_all_confirm_tests;

#[cfg(test)]
#[path = "tool_preset_sets_tests.rs"]
mod tool_preset_sets_tests;

#[cfg(test)]
#[path = "tool_preset_sets_folder_tests.rs"]
mod tool_preset_sets_folder_tests;

#[cfg(test)]
#[path = "tool_presets_append_duplicates_tests.rs"]
mod tool_presets_append_duplicates_tests;

#[cfg(test)]
#[path = "tool_presets_gradient_tests.rs"]
mod tool_presets_gradient_tests;
