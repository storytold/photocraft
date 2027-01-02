//! Importing and exporting Photoshop preset files.
//!
//! - `brush.presets.importAbr` adds the presets of an `.abr` file (v1, v2, v6+) to the brush
//!   library as one group named after the file, with the file's own folders nested inside it
//!   as Photoshop does (Brushes panel › Import Brushes…, Preset Manager). Parsing lives in
//!   `photocraft-psd` (`abr`), the mapping onto [`BrushSettings`] in `photocraft-io` (`abr_map`).
//! - `brush.presets.importImage` turns an image file (anything File › Open reads: PNG, JPEG,
//!   TIFF, PSD…) into a sampled-tip brush preset, as Edit › Define Brush Preset does with a
//!   selection: dark pixels paint, white and transparent ones don't (TOOL-213-12).
//! - `brush.presets.exportAbr` writes chosen brushes, groups or folders as an `.abr` file
//!   (version 6) that the import reads back, with their tips, textures and folders.
//! - `gradient.presets.importGrd` adds the gradients of a `.grd` file (version 5) to the
//!   Gradients panel library under its file group: the file's top folders become subgroups, deeper
//!   folders stay on each preset for a later export.
//! - `gradient.presets.exportGrd` writes the selected gradients and groups as a version 5 `.grd`
//!   with the folder hierarchy block (#17725); no history state.
//!
//! [`BrushSettings`]: photocraft_paint::BrushSettings

use crate::preset_store::PresetStoreExt;
use crate::presets::PresetsExt;
use crate::presets::presets_changed;
use serde_json::{Value, json};

use crate::commands::CommandSpec;
use crate::error::bytes_text;
use crate::{EngineError, Result, Session};

fn bad(cmd: &str, msg: impl Into<String>) -> EngineError {
    EngineError::BadParams { cmd: cmd.into(), msg: msg.into() }
}

fn always(_: &Session) -> std::result::Result<(), String> {
    Ok(())
}

/// Largest accepted file (Photoshop's biggest bundled sets are well under this).
pub const MAX_FILE_BYTES: u64 = 512 << 20;
/// Largest accepted `.abr` file: brush libraries of large sampled tips outgrow [`MAX_FILE_BYTES`].
/// Tied to the decoder's sample budget (1 GiB, 512 MiB on 32-bit targets) so it never refuses
/// what this accepts.
pub const MAX_ABR_FILE_BYTES: u64 = if cfg!(target_pointer_width = "64") { 1 << 30 } else { 512 << 20 };

/// File bytes from `data` (base64) or `path`, plus a default group name.
pub(crate) fn file_bytes(p: &Value, cmd: &str, what: &str) -> Result<(Vec<u8>, String)> {
    file_bytes_limited(p, cmd, what, MAX_FILE_BYTES)
}

/// Load preset bytes with a format-specific limit; `data` takes precedence over `path`.
/// Inline base64 returns an empty group name; a file returns its filename stem.
/// The encoded-length check bounds base64 allocation, then decoded length is checked exactly.
/// File reads are capped at `max_bytes + 1` so growth after the metadata check is still rejected.
/// This helper does not authorize paths; automation callers must enforce their workspace policy.
pub(crate) fn file_bytes_limited(p: &Value, cmd: &str, what: &str, max_bytes: u64) -> Result<(Vec<u8>, String)> {
    if let Some(d) = p.get("data") {
        let s = d.as_str().ok_or_else(|| bad(cmd, "`data` must be a base64 string"))?;
        if s.len() as u64 > max_bytes / 3 * 4 + 4 {
            return Err(bad(cmd, format!("`data` is too large (the limit is {})", bytes_text(&max_bytes))));
        }
        let bytes = photocraft_paint::tile::b64_decode(s).ok_or_else(|| bad(cmd, "`data` is not valid base64"))?;
        if bytes.len() as u64 > max_bytes {
            return Err(bad(cmd, format!("`data` is too large (the limit is {})", bytes_text(&max_bytes))));
        }
        return Ok((bytes, String::new()));
    }
    let path =
        p.get("path").and_then(Value::as_str).filter(|s| !s.trim().is_empty()).ok_or_else(|| bad(cmd, format!("give `path` ({what}) or `data` (base64)")))?;
    let (file, len) = photocraft_format::read::open_regular_file(std::path::Path::new(path)).map_err(|e| EngineError::Other(format!("{path}: {e}")))?;
    if len > max_bytes {
        return Err(bad(cmd, format!("{path}: file too large ({len} bytes; the limit is {})", bytes_text(&max_bytes))));
    }
    let bytes = read_preset_bytes(file, cmd, path, max_bytes)?;
    let stem = std::path::Path::new(path).file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    Ok((bytes, stem))
}

/// Bound the actual stream independently of metadata, which can become stale before reading.
/// One extra byte distinguishes an exact-limit file from an oversized or growing input.
fn read_preset_bytes(reader: impl std::io::Read, cmd: &str, path: &str, max_bytes: u64) -> Result<Vec<u8>> {
    use std::io::Read;
    let mut bytes = Vec::new();
    reader.take(max_bytes.saturating_add(1)).read_to_end(&mut bytes).map_err(|error| EngineError::Other(format!("{path}: {error}")))?;
    if bytes.len() as u64 > max_bytes {
        return Err(bad(cmd, format!("{path}: file too large (the limit is {})", bytes_text(&max_bytes))));
    }
    Ok(bytes)
}

/// The preset names in use, for naming new presets.
pub(crate) struct UniqueNames {
    /// Every name in use, normalized according to the comparison mode.
    taken: std::collections::HashSet<String>,
    /// The next number to try for each normalized repeated name.
    next: std::collections::HashMap<String, usize>,
    exact: bool,
}

impl UniqueNames {
    pub(crate) fn new<'a>(names: impl IntoIterator<Item = &'a str>) -> Self {
        UniqueNames { taken: names.into_iter().map(str::to_ascii_lowercase).collect(), next: std::collections::HashMap::new(), exact: false }
    }

    pub(crate) fn new_exact<'a>(names: impl IntoIterator<Item = &'a str>) -> Self {
        UniqueNames { taken: names.into_iter().map(str::to_string).collect(), next: std::collections::HashMap::new(), exact: true }
    }

    /// A name not in use under the selected comparison mode: `name`, `name 2`, `name 3`… It is in use from then on.
    pub(crate) fn unique(&mut self, name: &str) -> String {
        let key = if self.exact { name.to_string() } else { name.to_ascii_lowercase() };
        if self.taken.insert(key.clone()) {
            return name.to_string();
        }
        // Resume numbering per name, so a file of identical names stays linear.
        let from = self.next.get(&key).copied().unwrap_or(2);
        let i = (from..).find(|i| !self.taken.contains(&format!("{key} {i}"))).unwrap_or(from);
        self.taken.insert(format!("{key} {i}"));
        self.next.insert(key, i + 1);
        format!("{name} {i}")
    }
}

fn import_abr(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "brush.presets.importAbr";
    let label = "Import Brushes";
    // A background job when started with `Session::start` (#210): reading and decoding the
    // file run on a worker, cancellable before each brush; the library changes on apply.
    let params = p.clone();
    // Only the keys the apply step reads: `data` can be a ~1.3 GiB base64 string.
    let params_apply = json!({ "replace": p.get("replace"), "select": p.get("select") });
    crate::jobs::run(
        s,
        label,
        false,
        move |ctx| {
            ctx.progress(0.0, "Importing brushes");
            let p = &params;
            let (bytes, stem) = file_bytes_limited(p, cmd, ".abr file", MAX_ABR_FILE_BYTES)?;
            let group = match p.get("group") {
                Some(v) => v.as_str().map(str::trim).filter(|g| !g.is_empty()).ok_or_else(|| bad(cmd, "`group` must be a non-empty string"))?.to_string(),
                None if !stem.trim().is_empty() => stem.trim().to_owned(),
                None => "Imported Brushes".to_string(),
            };
            ctx.check()?;
            let imp = ctx
                .stage(0.05, 1.0, "Importing brushes", |ctl| photocraft_io::abr_map::read_abr_with(&bytes, &group, ctl))
                .map_err(|e| if ctx.cancelled() { EngineError::Cancelled } else { bad(cmd, e) })?;
            Ok((group, imp))
        },
        move |s, (group, imp)| add_abr_presets(s, &params_apply, group, imp),
    )
}

/// A UTF-8 prefix that fits both the import budget and the group command's name limit.
fn group_prefix(name: &str, max_bytes: usize, max_chars: usize) -> &str {
    let bytes = &name[..name.floor_char_boundary(max_bytes)];
    let end = if bytes.len() > max_chars { bytes.char_indices().nth(max_chars).map_or(bytes.len(), |(i, _)| i) } else { bytes.len() };
    if end < name.len() { name[..end].trim_end() } else { name }
}

/// `name`, or `name 2`, `name 3`… (`name (2)`, `name (3)`… when `parens`) when `taken` says it is in use.
fn free_group(name: &str, max_bytes: usize, max_chars: usize, parens: bool, taken: impl Fn(&str) -> bool) -> String {
    let name = group_prefix(name, max_bytes, max_chars);
    if !taken(name) {
        return name.to_string();
    }
    (2..=u32::MAX)
        .map(|i| {
            let suffix = if parens { format!(" ({i})") } else { format!(" {i}") };
            // The suffix is ASCII and uses the same number of bytes and characters.
            let prefix = group_prefix(name, max_bytes.saturating_sub(suffix.len()), max_chars.saturating_sub(suffix.len()));
            format!("{prefix}{suffix}")
        })
        .find(|g| !taken(g))
        .unwrap_or_else(|| name.to_string())
}

fn add_abr_presets(s: &mut Session, p: &Value, group: String, imp: photocraft_io::abr_map::AbrImport) -> Result<Value> {
    // Refuse empty/all-unsupported files before `replace` can delete the existing group (#35774).
    if imp.presets.is_empty() {
        let detail = if imp.warnings.is_empty() {
            "the file holds no brushes PhotoCraft can use".to_string()
        } else {
            format!("the file holds no brushes PhotoCraft can use: {}", imp.warnings.join("; "))
        };
        return Err(bad("brush.presets.importAbr", detail));
    }
    let max_bytes = photocraft_io::abr_map::MAX_GROUP_NAME_BYTES;
    let max_chars = super::brush_preset_cmds::MAX_NAME;
    // A file whose name matches a group already in the library becomes a new group beside it, as
    // in Photoshop, unless `replace` asks to drop that group's own presets first: the group name
    // is only the file name, and the library is outside document history (#10640).
    // The brush to select is ready before the library changes: a tip that fails to load leaves the
    // library as it was, so a retry can't add the group twice.
    let picked = match imp.presets.first() {
        Some(pr) if p.get("select").and_then(Value::as_bool).unwrap_or(false) => {
            let mut b = pr.picked_over(&s.tools.brush);
            // Opacity takes 1-100 %, as `tools.setBrush` floors it: a preset saved at 0 % would show
            // 1 % but paint nothing (#11812).
            b.opacity = b.opacity.max(0.01);
            s.load_brush_tips(&mut b).map_err(|e| bad("brush.presets.importAbr", e))?;
            Some(b)
        }
        _ => None,
    };
    let group = if p.get("replace").and_then(Value::as_bool).unwrap_or(false) {
        let bounded = group_prefix(&group, max_bytes, max_chars);
        // A legacy or renamed group can be longer than the ABR import cap. Do not delete another
        // group that happens to match its shortened destination, or mix the two on import.
        if bounded != group.as_str() && s.tools.presets.iter().any(|x| x.group == bounded) {
            return Err(bad("brush.presets.importAbr", "the replacement group name is too long and its shortened name is already in use"));
        }
        crate::brush_preset_cmds::preserve_selection(s, |s| {
            std::sync::Arc::make_mut(&mut *s.tools.presets).retain(|x| x.builtin || x.group != group);
            // Before the new names arrive: a reference to a replaced preset mustn't land on its namesake.
            s.tools.forget_missing_presets();
        });
        bounded.to_owned()
    } else {
        // One pass over the library, not one per numbered candidate.
        let groups: std::collections::HashSet<&str> = s.tools.presets.iter().map(|x| x.group.as_str()).collect();
        free_group(&group, max_bytes, max_chars, false, |g| groups.contains(g))
    };
    let mut taken = UniqueNames::new(s.tools.presets.iter().map(|x| x.name.as_str()));
    let mut names = Vec::with_capacity(imp.presets.len());
    for mut preset in imp.presets {
        preset.group.clone_from(&group);
        preset.name = taken.unique(&preset.name);
        names.push(preset.name.clone());
        std::sync::Arc::make_mut(&mut *s.tools.presets).push(preset);
    }
    s.brush_presets_changed();
    if let Some(b) = picked
        && let Some(first) = names.first()
    {
        *s.tools.brush = b;
        // The picked preset is current, like Define Brush Preset's (an unnamed Update targets it).
        // Its name was made unique above, so it is the first entry of that name.
        s.tools.current_preset = Some(first.clone());
        s.tools.current_preset_occurrence = 0;
        s.tools.pending_preset_entry = None;
        s.tools.brush_changed();
    }
    // Distinct folder paths the file brought (its Photoshop folders, nested inside `group`).
    let folders: std::collections::BTreeSet<&[String]> =
        s.tools.presets.iter().filter(|x| !x.builtin && x.group == group).flat_map(|x| (1..=x.folder.len()).filter_map(|d| x.folder.get(..d))).collect();
    let folders = folders.len();
    Ok(json!({ "group": group, "imported": names, "count": names.len(), "folders": folders, "version": imp.version, "warnings": imp.warnings }))
}

const EXPORT_ABR: &str = "brush.presets.exportAbr";

/// Writes the brushes named in `presets` and those in `groups` (a folder includes the folders
/// below it), in library order, each inside its group's folder of the file. With neither, it writes
/// the current preset.
fn export_abr(s: &mut Session, p: &Value) -> Result<Value> {
    let path = export_path(p, EXPORT_ABR)?;
    let groups = selected_groups(p, EXPORT_ABR)?;
    let names = selected_names(p, "presets", EXPORT_ABR)?;
    let current = if p.get("presets").is_none() && p.get("groups").is_none() { s.tools.current_preset_index() } else { None };
    let mut missing_groups = groups.clone();
    let mut missing_names = names.clone();
    let mut picked = Vec::new();
    for (i, preset) in s.tools.presets.iter().enumerate() {
        let folder: Vec<&str> = std::iter::once(preset.group.as_str()).filter(|g| !g.is_empty()).chain(preset.folder.iter().map(String::as_str)).collect();
        let mut chosen = current == Some(i) || names.contains(preset.name.as_str());
        missing_names.remove(preset.name.as_str());
        // An ungrouped brush's folders are no group's, so `groups` can't name them.
        if !preset.group.is_empty() {
            for depth in 1..=folder.len() {
                missing_groups.remove(&folder[..depth]);
                chosen |= groups.contains(&folder[..depth]);
            }
        }
        if chosen {
            picked.push((i, folder.into_iter().map(str::to_owned).collect::<Vec<_>>()));
        }
    }
    if let Some(path) = missing_groups.first() {
        return Err(bad(EXPORT_ABR, format!("unknown brush group {}", group_label(path))));
    }
    if let Some(name) = missing_names.first() {
        return Err(bad(EXPORT_ABR, format!("unknown brush preset {name:?}")));
    }
    if picked.is_empty() {
        return Err(bad(EXPORT_ABR, "select at least one brush"));
    }
    let mut writer = photocraft_io::abr_map::export::AbrWriter::default();
    for (i, folder) in picked {
        let Some(mut preset) = s.tools.presets.get(i).cloned() else { continue };
        // The library keeps previews of stored tips (#1843): the file needs the real ones.
        s.load_brush_tips(&mut preset.brush).map_err(|e| bad(EXPORT_ABR, format!("brush preset {:?}: {e}", preset.name)))?;
        writer.add(&preset, folder).map_err(|e| bad(EXPORT_ABR, e))?;
    }
    let file = writer.finish().map_err(|e| bad(EXPORT_ABR, e))?;
    // Never write a file the import refuses.
    if file.bytes.len() as u64 > MAX_ABR_FILE_BYTES {
        return Err(bad(EXPORT_ABR, format!("the file would be too large (the limit is {}): export fewer brushes at a time", bytes_text(&MAX_ABR_FILE_BYTES))));
    }
    let mut result = json!({ "count": file.count, "bytes": file.bytes.len(), "warnings": file.warnings });
    if let Some(path) = path {
        super::file_cmds::write_file(path, &file.bytes)?;
        result["path"] = json!(path);
    } else {
        result["data"] = json!(photocraft_paint::tile::b64_encode(&file.bytes));
    }
    Ok(result)
}

/// Largest canvas (268 MP) a brush may be made from.
const MAX_BRUSH_SOURCE_PIXELS: u64 = 1 << 28;

/// The image's paint amount (darkness × alpha of its composite, as Define Brush Preset reads a
/// selection), cropped to the painted extent. The composite is rendered in bands twice: once to
/// find the painted bounds, then only those, so a large mostly-white image never needs a
/// full-size buffer.
fn image_paint(doc: &photocraft_doc::Document, cmd: &str) -> Result<(Vec<f32>, usize, usize)> {
    // The whole canvas is rendered (twice) to find the painted part: a sparse native file declares
    // its canvas, so refuse one far past any brush source before rendering it.
    let canvas = doc.bounds();
    if u64::from(canvas.width()) * u64::from(canvas.height()) > MAX_BRUSH_SOURCE_PIXELS {
        return Err(bad(cmd, format!("the image's {}×{} canvas is too large to make a brush from", canvas.width(), canvas.height())));
    }
    let paint = |c: [f32; 4]| ((1.0 - photocraft_color::blend::lum([c[0], c[1], c[2]])) * c[3]).clamp(0.0, 1.0);
    let mut bounds: Option<photocraft_geom::Rect> = None;
    let _ = photocraft_compose::render_bands(doc, doc.bounds(), 0, |band| -> std::result::Result<(), ()> {
        let w = band.rect.width() as usize;
        for (i, c) in band.px.iter().enumerate() {
            if paint(*c) > 1e-4 {
                let (x, y) = (band.rect.x0 + (i % w.max(1)) as i32, band.rect.y0 + (i / w.max(1)) as i32);
                let px = photocraft_geom::Rect::new(x, y, x.saturating_add(1), y.saturating_add(1));
                bounds = Some(bounds.map_or(px, |b| b.union(&px)));
            }
        }
        Ok(())
    });
    let area = bounds.ok_or_else(|| bad(cmd, "the image contains no paint (all white or transparent)"))?;
    let max = crate::brush_defs::MAX_TIP;
    if area.width().max(area.height()) > max {
        return Err(bad(cmd, format!("the painted part of the image is too large for a brush tip ({}×{}; max {max} px)", area.width(), area.height())));
    }
    let (w, h) = (area.width() as usize, area.height() as usize);
    let mut v = vec![0.0f32; w * h];
    let _ = photocraft_compose::render_bands(doc, area, 0, |band| -> std::result::Result<(), ()> {
        let bw = band.rect.width() as usize;
        for (i, c) in band.px.iter().enumerate() {
            let (x, y) = ((band.rect.x0 - area.x0) as usize + i % bw.max(1), (band.rect.y0 - area.y0) as usize + i / bw.max(1));
            if let Some(out) = v.get_mut(y * w + x) {
                *out = paint(*c);
            }
        }
        Ok(())
    });
    Ok((v, w, h))
}

/// Brushes panel › Import Brushes… with an image file: a new sampled-tip preset named after the
/// file (never overwriting one), made the current brush unless `select` is false.
fn import_image(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "brush.presets.importImage";
    let (bytes, stem) = file_bytes(p, cmd, "image file")?;
    let file_name = match p.get("fileName") {
        None => None,
        Some(v) => Some(v.as_str().map(str::trim).filter(|n| !n.is_empty()).ok_or_else(|| bad(cmd, "`fileName` must be a non-empty string"))?),
    };
    // The decoder picks the format by content, falling back to the name's extension.
    let decode_name = p.get("path").and_then(Value::as_str).or(file_name).unwrap_or("image");
    let stem = if stem.is_empty() {
        file_name.and_then(|n| std::path::Path::new(n).file_stem()).map(|s| s.to_string_lossy().trim().to_string()).unwrap_or_default()
    } else {
        stem
    };
    let name = match p.get("name") {
        None if stem.is_empty() => "Imported Brush".to_string(),
        None => stem,
        Some(v) => v.as_str().map(str::trim).filter(|n| !n.is_empty()).ok_or_else(|| bad(cmd, "`name` must be a non-empty string"))?.to_string(),
    };
    let doc = crate::file_cmds::import(decode_name, &bytes)?;
    let (v, w, h) = image_paint(&doc, cmd)?;
    let (mut brush, tw, th) = crate::brush_defs::sampled_brush(cmd, &v, w, h)?;
    brush.tip_name = Some(name.clone());
    let name = UniqueNames::new(s.tools.presets.iter().map(|x| x.name.as_str())).unique(&name);
    let preset = photocraft_paint::BrushPreset {
        name: name.clone(),
        brush,
        builtin: false,
        group: String::new(),
        folder: Vec::new(),
        captures: photocraft_paint::PresetCaptures { tool_settings: false, ..Default::default() },
    };
    // Selected at once, the new tip keeps the options bar's tool settings, Smoothing and locked
    // sections, as a later pick does (#23118). The preset captures its size, so the tip keeps it.
    let picked = preset.picked_over(&s.tools.brush);
    std::sync::Arc::make_mut(&mut *s.tools.presets).push(preset);
    s.brush_presets_changed();
    if p.get("select").and_then(Value::as_bool).unwrap_or(true) {
        *s.tools.brush = picked;
        s.tools.current_preset = Some(name.clone());
        s.tools.current_preset_occurrence = 0;
        s.tools.pending_preset_entry = None;
        s.tools.brush_changed();
    }
    Ok(json!({ "name": name, "width": tw, "height": th }))
}

/// Preset-file command specs.
pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec {
            id: "brush.presets.importAbr",
            label: "Import Brushes…",
            menu: &[],
            shortcut: None,
            params: r##"{"path":".abr file"?,"data":base64 bytes?,"group":string?=file name,"replace":bool=false (first delete the non-built-in presets of a group of the same name; false imports beside it as <group> 2),"select":bool=false (make the first imported preset current)} → {group, imported, count, folders (nested folders kept from the file), version, warnings}"##,
            enabled: always,
            run: import_abr,
            journal: true,
        },
        CommandSpec {
            id: "brush.presets.importImage",
            label: "Import Brush from Image…",
            menu: &[],
            shortcut: None,
            params: r##"{"path":"image file (PNG, JPEG, TIFF, PSD…)"?,"data":base64 bytes?,"fileName":string? (with data: the file's name, for its format and the default preset name),"name":string?=file name,"select":bool=true (make it the current brush)} → {name, width, height}"##,
            enabled: always,
            run: import_image,
            journal: true,
        },
        CommandSpec {
            id: EXPORT_ABR,
            label: "Export Selected Brushes…",
            menu: &[],
            shortcut: None,
            params: r##"{"path":".abr file"?, "presets":[string]? (exact brush names), "groups":[string | [string]]? (exact group names or full folder paths, with the folders below them)} → {count, bytes, warnings (settings the format can't hold), path? or data (base64 with no path)}"##,
            enabled: always,
            run: export_abr,
            journal: false,
        },
        CommandSpec {
            id: "gradient.presets.importGrd",
            label: "Import Gradients…",
            menu: &[],
            shortcut: None,
            params: r##"{"path":".grd file"?,"data":base64 bytes?,"group":string?=file name,"replace":bool=false (first delete a group of the same name; false imports beside it as <group> (2))} → {group, imported, count, warnings}"##,
            enabled: always,
            run: import_grd,
            journal: true,
        },
        CommandSpec {
            id: EXPORT_GRD,
            label: "Export Selected Gradients…",
            menu: &[],
            shortcut: None,
            params: r##"{"path":".grd file"?, "presets":[string | [name] | [group, name] | [parent, subgroup, name]]? (legacy names, top-level names, a top-level preset of one group, or exact subgroup paths), "groups":[string | [string]]? (exact group names, or [group, subgroup, deeper folders…] paths)} → {count, bytes, path? or data (base64 with no path)}"##,
            enabled: always,
            run: export_grd,
            journal: false,
        },
    ]
}

// ------------------------------------------------------------------ gradients (.grd)

const EXPORT_GRD: &str = "gradient.presets.exportGrd";

/// The exact preset names listed under `key`, for an export command `cmd`.
fn selected_names<'a>(p: &'a Value, key: &str, cmd: &str) -> Result<std::collections::BTreeSet<&'a str>> {
    let Some(value) = p.get(key) else { return Ok(Default::default()) };
    let invalid = || bad(cmd, format!("`{key}` must be an array of non-empty names"));
    value.as_array().ok_or_else(invalid)?.iter().map(|entry| selection_name(entry).ok_or_else(invalid)).collect()
}

fn selection_name(value: &Value) -> Option<&str> {
    value.as_str().filter(|name| !name.trim().is_empty())
}

/// The groups and folder paths listed under `groups`, for an export command `cmd`.
fn selected_groups<'a>(p: &'a Value, cmd: &str) -> Result<std::collections::BTreeSet<Vec<&'a str>>> {
    let Some(value) = p.get("groups") else { return Ok(Default::default()) };
    let invalid = || bad(cmd, "`groups` must be an array of non-empty names or folder paths");
    value
        .as_array()
        .ok_or_else(invalid)?
        .iter()
        .map(|entry| match entry {
            Value::String(name) if !name.trim().is_empty() => Ok(vec![name.as_str()]),
            Value::Array(path) if !path.is_empty() => path.iter().map(|part| selection_name(part).ok_or_else(invalid)).collect(),
            _ => Err(invalid()),
        })
        .collect()
}

/// Preset selectors may be legacy names or exact row paths.
fn selected_gradient_presets(p: &Value) -> Result<std::collections::BTreeSet<(bool, Vec<&str>)>> {
    let Some(value) = p.get("presets") else { return Ok(Default::default()) };
    let invalid = || bad(EXPORT_GRD, "`presets` must contain names or preset paths");
    value
        .as_array()
        .ok_or_else(invalid)?
        .iter()
        .map(|entry| match entry {
            Value::String(name) if !name.trim().is_empty() => Ok((false, vec![name.as_str()])),
            Value::Array(path) if matches!(path.len(), 1..=3) => {
                path.iter().map(|part| selection_name(part).ok_or_else(invalid)).collect::<Result<Vec<_>>>().map(|parts| (true, parts))
            }
            _ => Err(invalid()),
        })
        .collect()
}

/// The file an export command `cmd` writes; `None` (no `path`, or null) asks for the bytes instead.
fn export_path<'a>(p: &'a Value, cmd: &str) -> Result<Option<&'a str>> {
    match p.get("path") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(path)) if !path.trim().is_empty() => Ok(Some(path)),
        Some(_) => Err(bad(cmd, "`path` must be a non-empty string")),
    }
}

/// How an error names the unknown group or folder `path`.
fn group_label(path: &[&str]) -> String {
    match path {
        [name] => format!("{name:?}"),
        _ => format!("{path:?}"),
    }
}

fn export_grd(s: &mut Session, p: &Value) -> Result<Value> {
    use crate::presets::gradients::StopColor;
    use craft_psd::grd::{GrdColor, GrdGradient, GrdStop};

    let path = export_path(p, EXPORT_GRD)?;
    let groups = selected_groups(p, EXPORT_GRD)?;
    let mut missing_groups = groups.clone();
    let mut missing_presets = selected_gradient_presets(p)?;
    let mut gradients = Vec::new();
    let mut folders = Vec::new();
    // The library in drawing order (a group's subgroups before its own presets, as `Group::all_items`), each preset
    // with the path of the group (and subgroup) holding it.
    let library = &s.presets().gradients;
    let mut entries: Vec<(Vec<&str>, &crate::presets::gradients::GradientPreset)> = Vec::new();
    for group in library {
        missing_groups.remove(&[group.name.as_str()][..]);
        for sub in &group.subgroups {
            missing_groups.remove(&[group.name.as_str(), sub.name.as_str()][..]);
            entries.extend(sub.items.iter().map(|preset| (vec![group.name.as_str(), sub.name.as_str()], preset)));
        }
        entries.extend(group.items.iter().map(|preset| (vec![group.name.as_str()], preset)));
    }
    for (base, preset) in entries {
        {
            let name = preset.name.as_str();
            let mut row_path = base.clone();
            row_path.push(name);
            // Consume each selector at its first match, even when another selector or group also selects this item.
            let legacy = missing_presets.remove(&(false, vec![name]));
            // A top-level preset's path is its name alone or its group and name; a subgroup preset's the group, subgroup
            // and name.
            let by_name = base.len() == 1 && missing_presets.remove(&(true, vec![name]));
            let by_row = missing_presets.remove(&(true, row_path));
            let exact = by_name || by_row;
            let folder_path: Vec<_> = base.into_iter().chain(preset.folder.iter().map(String::as_str)).collect();
            let mut group_selected = false;
            // Match exact path components. Selecting a folder includes its descendants.
            for depth in 1..=folder_path.len() {
                let prefix = &folder_path[..depth];
                missing_groups.remove(prefix);
                group_selected |= groups.contains(prefix);
            }
            if !group_selected && !exact && !legacy {
                continue;
            }
            let stops = preset
                .stops
                .iter()
                .enumerate()
                .map(|(index, &(location, color))| {
                    let color = match color {
                        StopColor::Foreground => GrdColor::Foreground,
                        StopColor::Background => GrdColor::Background,
                        StopColor::Rgb(rgb) => GrdColor::Rgb(rgb),
                    };
                    GrdStop { location, midpoint: preset.color_midpoints.get(index).copied().unwrap_or(0.5), color }
                })
                .collect();
            let opacity = preset
                .opacity
                .iter()
                .enumerate()
                .map(|(index, &(location, opacity))| (location, opacity, preset.opacity_midpoints.get(index).copied().unwrap_or(0.5)))
                .collect();
            gradients.push(GrdGradient { name: name.into(), noise: false, stops, opacity });
            folders.push(folder_path.into_iter().map(str::to_owned).collect());
        }
    }
    if let Some(path) = missing_groups.first() {
        return Err(bad(EXPORT_GRD, format!("unknown gradient group {}", group_label(path))));
    }
    if let Some(name) = missing_presets.first() {
        return Err(bad(EXPORT_GRD, format!("unknown gradient preset {name:?}")));
    }
    if gradients.is_empty() {
        return Err(bad(EXPORT_GRD, "select at least one gradient"));
    }
    let bytes = craft_psd::grd::write_with_folders(&gradients, &folders).map_err(|error| bad(EXPORT_GRD, error.to_string()))?;
    let mut result = json!({ "count": gradients.len(), "bytes": bytes.len() });
    if let Some(path) = path {
        super::file_cmds::write_file(path, &bytes)?;
        result["path"] = json!(path);
    } else {
        result["data"] = json!(photocraft_paint::tile::b64_encode(&bytes));
    }
    Ok(result)
}

fn hsb_to_rgb([h, s, v]: [f32; 3]) -> [f32; 3] {
    let h = h.rem_euclid(360.0) / 60.0;
    let c = v * s;
    let x = c * (1.0 - (h % 2.0 - 1.0).abs());
    let (r, g, b) = match h as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = v - c;
    [r + m, g + m, b + m]
}

/// CIE Lab (D50, as Photoshop stores it) to sRGB through XYZ with Bradford adaptation to D65.
fn lab_to_rgb([l, a, b]: [f32; 3]) -> [f32; 3] {
    let fy = (l + 16.0) / 116.0;
    let (fx, fz) = (fy + a / 500.0, fy - b / 200.0);
    let inv = |t: f32| if t > 6.0 / 29.0 { t * t * t } else { 3.0 * (6.0f32 / 29.0).powi(2) * (t - 4.0 / 29.0) };
    let (x, y, z) = (0.9642 * inv(fx), inv(fy), 0.8249 * inv(fz));
    // XYZ (D50) → linear sRGB (D65), Bradford-adapted matrix.
    let r = 3.1339 * x - 1.6169 * y - 0.4906 * z;
    let g = -0.9788 * x + 1.9161 * y + 0.0335 * z;
    let bb = 0.0719 * x - 0.2290 * y + 1.4052 * z;
    let gamma = |c: f32| {
        let c = c.clamp(0.0, 1.0);
        if c <= 0.003_130_8 { 12.92 * c } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 }
    };
    [gamma(r), gamma(g), gamma(bb)]
}

fn stop_color(c: craft_psd::grd::GrdColor) -> crate::presets::gradients::StopColor {
    use crate::presets::gradients::StopColor;
    use craft_psd::grd::GrdColor;
    let clamp = |c: [f32; 3]| StopColor::Rgb(c.map(|v| if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 }));
    match c {
        GrdColor::Foreground => StopColor::Foreground,
        GrdColor::Background => StopColor::Background,
        GrdColor::Rgb(c) => clamp(c),
        GrdColor::Hsb(c) => clamp(hsb_to_rgb(c)),
        // Naive (profile-free) ink → RGB, like an uncalibrated preview.
        GrdColor::Cmyk([c, m, y, k]) => clamp([(1.0 - c) * (1.0 - k), (1.0 - m) * (1.0 - k), (1.0 - y) * (1.0 - k)]),
        GrdColor::Lab(c) => clamp(lab_to_rgb(c)),
        GrdColor::Gray(g) => clamp([1.0 - g; 3]),
    }
}

fn retained_midpoints(midpoints: impl Iterator<Item = f32>) -> Vec<f32> {
    let values: Vec<_> = midpoints.collect();
    if values.iter().all(|&value| value == 0.5) { Vec::new() } else { values }
}

fn import_grd(s: &mut Session, p: &Value) -> Result<Value> {
    use crate::presets::{Group, gradients::GradientPreset};
    let cmd = "gradient.presets.importGrd";
    let (bytes, stem) = file_bytes(p, cmd, ".grd file")?;
    let group = match p.get("group") {
        Some(v) => v.as_str().map(str::trim).filter(|g| !g.is_empty()).ok_or_else(|| bad(cmd, "`group` must be a non-empty string"))?.to_string(),
        None if !stem.is_empty() => stem,
        None => "Imported Gradients".to_string(),
    };
    let (grads, mut folders, mut warnings) = match craft_psd::grd::parse_with_folders(&bytes) {
        Ok(file) => (file.gradients, file.folders, Vec::new()),
        Err(_) => {
            // A bad folder trailer should not prevent the presets from opening.
            let gradients = craft_psd::grd::parse(&bytes).map_err(|e| bad(cmd, format!("not a readable gradient file (.grd): {e}")))?;
            (gradients, Vec::new(), vec!["The gradient folder information could not be read. Presets were imported at the top level.".into()])
        }
    };
    // Same default as the group insertion below and the documented contract (#10640).
    let replace = p.get("replace").and_then(Value::as_bool).unwrap_or(false);
    let mut taken =
        UniqueNames::new_exact(s.presets().gradients.iter().filter(|g| !replace || g.name != group).flat_map(|g| g.all_items()).map(|i| i.name.as_str()));
    let original_names: Vec<String> =
        grads.iter().enumerate().map(|(i, g)| if g.name.trim().is_empty() { format!("Gradient {}", i + 1) } else { g.name.trim().to_string() }).collect();
    let mut reserved = taken.taken.clone();
    reserved.extend(original_names.iter().cloned());
    let mut items = Vec::new();
    let (mut noise, mut midpoints) = (0, false);
    for (i, g) in grads.iter().enumerate() {
        if g.noise || g.stops.len() < 2 {
            noise += 1;
            continue;
        }
        let mut color_stops: Vec<_> = g.stops.iter().collect();
        color_stops.sort_by(|a, b| a.location.total_cmp(&b.location));
        let mut opacity_stops = g.opacity.clone();
        opacity_stops.sort_by(|a, b| a.0.total_cmp(&b.0));
        let color_midpoints = retained_midpoints(color_stops.iter().map(|stop| stop.midpoint));
        let opacity_midpoints = retained_midpoints(opacity_stops.iter().map(|stop| stop.2));
        midpoints |= !color_midpoints.is_empty() || !opacity_midpoints.is_empty();
        let stops = color_stops.iter().map(|stop| (stop.location, stop_color(stop.color))).collect();
        let opacity = if opacity_midpoints.is_empty() && opacity_stops.iter().all(|stop| stop.1 >= 1.0) {
            Vec::new()
        } else {
            opacity_stops.into_iter().map(|(location, opacity, _)| (location, opacity)).collect()
        };
        let name = if g.name.trim().is_empty() { format!("Gradient {}", i + 1) } else { g.name.trim().to_string() };
        let name = if taken.taken.insert(name.clone()) {
            name
        } else {
            std::mem::swap(&mut taken.taken, &mut reserved);
            let unique = taken.unique(&name);
            std::mem::swap(&mut taken.taken, &mut reserved);
            taken.taken.insert(unique.clone());
            unique
        };
        let folder = folders.get_mut(i).map(std::mem::take).unwrap_or_default();
        items.push(GradientPreset { name, folder, stops, opacity, color_midpoints, opacity_midpoints });
    }
    if noise > 0 {
        warnings.push(format!("{noise} noise gradients are not supported and were skipped"));
    }
    if midpoints {
        warnings.push("colour and opacity midpoints other than 50 % are preserved for export and drawn at 50 %".to_string());
    }
    if items.is_empty() {
        return Err(bad(cmd, "the file holds no gradients PhotoCraft can use (noise gradients only)"));
    }
    let names: Vec<String> = items.iter().map(|g| g.name.clone()).collect();
    // The file's folders: its top folders become subgroups of the file's group (the panel draws one level of them);
    // deeper folders stay on each preset, so an export writes the whole path again.
    let mut imported = Group::new(&group, Vec::new());
    let mut deeper = false;
    for mut item in items {
        if item.folder.is_empty() {
            imported.items.push(item);
            continue;
        }
        let top = item.folder.remove(0);
        deeper |= !item.folder.is_empty();
        match imported.subgroups.iter_mut().find(|sub| sub.name == top) {
            Some(sub) => sub.items.push(item),
            None => imported.subgroups.push(Group::new(&top, vec![item])),
        }
    }
    if deeper {
        warnings.push("gradient folders inside folders are shown in their outer folder (an export keeps them)".to_string());
    }
    let st = s.presets_mut();
    // As with brushes: a new group beside one of the same name unless `replace` (#10640).
    let group = if replace {
        st.gradients.retain(|g| g.name != group);
        group
    } else {
        free_group(&group, usize::MAX, usize::MAX, true, |g| st.gradients.iter().any(|x| x.name == g))
    };
    imported.name.clone_from(&group);
    st.gradients.push(imported);
    presets_changed(s);
    Ok(json!({"group": group, "imported": names, "count": names.len(), "warnings": warnings}))
}

#[cfg(test)]
#[path = "gradient_export_grd_tests.rs"]
mod gradient_export_grd_tests;

#[cfg(test)]
#[path = "preset_import_group_suffix_tests.rs"]
mod preset_import_group_suffix_tests;

#[cfg(test)]
mod tests {
    /// A growing stream must fail the actual-read check after at most cap + 1 bytes;
    /// the exact-limit control stays valid, including a zero-byte budget.
    #[test]
    fn preset_stream_limit_does_not_depend_on_metadata() {
        for cap in [0_u64, 2] {
            let mut exact = std::io::Cursor::new(vec![7; cap as usize]);
            assert_eq!(super::read_preset_bytes(&mut exact, "test", "fixture", cap).unwrap(), vec![7; cap as usize]);
            let mut growing = std::io::Cursor::new(vec![7; 32]);
            let error = super::read_preset_bytes(&mut growing, "test", "fixture", cap).unwrap_err();
            assert!(error.to_string().contains("file too large"), "{error}");
            assert_eq!(growing.position(), cap + 1, "the reader must not consume the rest of a growing source");
        }
    }
    #[test]
    fn decoded_preset_data_cannot_exceed_its_format_budget() {
        // Both payloads have four encoded characters: checking base64 length alone is insufficient.
        let at_limit = serde_json::json!({"data": "AQI="});
        let over_limit = serde_json::json!({"data": "AQID"});
        assert_eq!(super::file_bytes_limited(&at_limit, "test", "preset", 2).unwrap().0, [1, 2]);
        assert!(super::file_bytes_limited(&over_limit, "test", "preset", 2).is_err());
    }
    use super::*;
    use craft_psd::abr::{AbrSample, LegacyBrush, LegacyTip, write_v12};

    fn abr_v2() -> Vec<u8> {
        let tip = AbrSample { id: String::new(), width: 6, height: 4, depth: 8, data: vec![255; 24] };
        write_v12(
            2,
            &[
                LegacyBrush { name: "Hard Round".into(), spacing: 25, anti_alias: true, tip: LegacyTip::Sampled(tip) },
                LegacyBrush {
                    name: String::new(),
                    spacing: 10,
                    anti_alias: true,
                    tip: LegacyTip::Computed { diameter: 9, hardness: 100, angle: 0, roundness: 100 },
                },
            ],
            true,
        )
        .unwrap()
    }

    #[test]
    fn selecting_an_imported_abr_without_tool_settings_keeps_the_options_bar() {
        let mut s = crate::session();
        s.tools.brush.mode = photocraft_doc::BlendMode::Multiply;
        s.tools.brush.opacity = 0.37;
        s.tools.brush.flow = 0.24;
        s.tools.brush.pressure_size = true;
        s.tools.brush.pressure_opacity = true;
        let previous = s.tools.brush.clone();
        let data = photocraft_paint::tile::b64_encode(&abr_v2());
        let result = s.execute("brush.presets.importAbr", json!({"data": data, "select": true})).unwrap();
        let name = result["imported"][0].as_str().unwrap();
        let imported = photocraft_paint::presets::find(&s.tools.presets, name).unwrap();
        let active = &s.tools.brush;
        assert_eq!(active.tip, imported.brush.tip, "import still selects the first brush tip");
        assert_eq!((active.mode, active.opacity, active.flow), (previous.mode, previous.opacity, previous.flow));
        assert_eq!((active.pressure_size, active.pressure_opacity), (previous.pressure_size, previous.pressure_opacity));
    }

    /// #11812: selecting an imported brush whose tool options hold 0 % opacity floors it at 1 %,
    /// the value its options-bar field shows, so it paints instead of laying down nothing.
    #[test]
    fn selecting_an_imported_zero_opacity_brush_floors_it_at_one_percent() {
        use craft_psd::descriptor::{Descriptor, UnicodeString, Value as D};
        let preset = |opacity: i32| {
            Descriptor::new("brushPreset")
                .with("Nm  ", D::Text(UnicodeString::new_nul("Faint")))
                .with("toolOptions", D::Descriptor(Descriptor::new("currentToolOptions").with("Opct", D::Integer(opacity))))
        };
        for (opacity, expected) in [(0, 0.01), (37, 0.37)] {
            let abr = craft_psd::abr::write_v6_folders(2, &[], &[], &[preset(opacity)], &[vec![]], true).unwrap();
            let mut s = crate::session();
            s.execute("brush.presets.importAbr", json!({"data": photocraft_paint::tile::b64_encode(&abr), "select": true})).unwrap();
            assert!((s.tools.brush.opacity - expected).abs() < 1e-6, "{opacity}: {}", s.tools.brush.opacity);
        }
    }

    /// Importing a file named like an existing group keeps that group's brushes, edited or moved
    /// in ones included: the new brushes become "Kit 2", "Kit 3"… Only `replace` drops them (#10640).
    #[test]
    fn reimport_keeps_the_groups_brushes_unless_replace() {
        let mut s = crate::session();
        let data = photocraft_paint::tile::b64_encode(&abr_v2());
        let builtin = s.tools.presets.iter().filter(|p| p.builtin).count();
        s.execute("brush.presets.importAbr", json!({"data": data, "group": "Kit"})).unwrap();
        // The user's own brush moved into the group.
        let mut own = s.tools.presets.iter().find(|p| p.group == "Kit").unwrap().clone();
        own.name = "My Ink".into();
        std::sync::Arc::make_mut(&mut *s.tools.presets).push(own);
        let r = s.execute("brush.presets.importAbr", json!({"data": data, "group": "Kit"})).unwrap();
        assert_eq!(r["group"], "Kit 2");
        let in_group = |s: &Session, g: &str| s.tools.presets.iter().filter(|p| p.group == g).count();
        assert_eq!((in_group(&s, "Kit"), in_group(&s, "Kit 2")), (3, 2));
        let r = s.execute("brush.presets.importAbr", json!({"data": data, "group": "Kit", "replace": false})).unwrap();
        assert_eq!(r["group"], "Kit 3");
        assert!(s.tools.presets.iter().any(|p| p.name == "My Ink" && p.group == "Kit"));
        // `replace` drops only that group's non-built-in presets.
        let r = s.execute("brush.presets.importAbr", json!({"data": data, "group": "Kit", "replace": true})).unwrap();
        assert_eq!(r["group"], "Kit");
        assert_eq!((in_group(&s, "Kit"), in_group(&s, "Kit 2"), in_group(&s, "Kit 3")), (2, 2, 2));
        assert!(!s.tools.presets.iter().any(|p| p.name == "My Ink"));
        assert_eq!(s.tools.presets.iter().filter(|p| p.builtin).count(), builtin);
    }

    #[test]
    fn abr_reimport_reserves_space_for_group_number_and_keeps_whole_characters() {
        let mut s = crate::session();
        let data = photocraft_paint::tile::b64_encode(&abr_v2());
        let long = format!("{}x extra", "筆".repeat(85));
        let base = format!("{}x", "筆".repeat(85));
        let second = format!("{} 2", "筆".repeat(84));
        let third = format!("{} 3", "筆".repeat(84));
        for (group, replace, expected) in [(&long, false, &base), (&long, false, &second), (&long, false, &third), (&base, true, &base)] {
            let out = s.execute("brush.presets.importAbr", json!({"data": data, "group": group, "replace": replace})).unwrap();
            assert_eq!(out["group"].as_str(), Some(expected.as_str()));
            assert_eq!(s.tools.presets.iter().filter(|p| !p.builtin && p.group == *expected).count(), 2);
        }
        assert!(s.tools.presets.iter().all(|p| p.group.len() <= photocraft_io::abr_map::MAX_GROUP_NAME_BYTES));
    }

    #[test]
    fn imported_group_names_fit_the_commands_that_refer_to_them() {
        let mut s = crate::session();
        let data = photocraft_paint::tile::b64_encode(&abr_v2());
        let long = format!("{} tail", "a".repeat(super::super::brush_preset_cmds::MAX_NAME));
        let base = s.execute("brush.presets.importAbr", json!({"data": data, "group": long})).unwrap();
        let numbered = s.execute("brush.presets.importAbr", json!({"data": data, "group": long})).unwrap();
        let mut renames = Vec::new();
        for (i, out) in [&base, &numbered].into_iter().enumerate() {
            let group = out["group"].as_str().unwrap();
            assert_eq!(group, group.trim_end());
            let new_name = format!("My Brushes {i}");
            s.execute("brush.presets.renameGroup", json!({"group": group, "newName": new_name})).unwrap();
            renames.push(new_name);
        }
        assert!(renames.iter().all(|name| s.tools.presets.iter().filter(|p| p.group == *name).count() == 2));
    }

    #[test]
    fn replacing_an_overlong_abr_group_cannot_remove_its_shorter_neighbor() {
        let mut s = crate::session();
        let data = photocraft_paint::tile::b64_encode(&abr_v2());
        let short = "筆".repeat(85);
        let long = "筆".repeat(86);
        s.execute("brush.presets.importAbr", json!({"data": data, "group": short})).unwrap();
        s.execute("brush.presets.importAbr", json!({"data": data, "group": "Copy"})).unwrap();
        s.execute("brush.presets.renameGroup", json!({"group": "Copy", "newName": long})).unwrap();
        let records = |s: &Session| s.tools.presets.iter().map(|p| (p.group.clone(), p.name.clone())).collect::<Vec<_>>();
        let original = records(&s);
        let error = s.execute("brush.presets.importAbr", json!({"data": data, "group": long, "replace": true})).unwrap_err();
        assert!(error.to_string().contains("shortened name is already in use"), "{error}");
        assert_eq!(records(&s), original, "neither group is changed");
        s.execute("brush.presets.deleteGroup", json!({"group": short})).unwrap();
        let out = s.execute("brush.presets.importAbr", json!({"data": data, "group": long, "replace": true})).unwrap();
        assert_eq!(out["group"], short);
        assert_eq!(s.tools.presets.iter().filter(|p| p.group == short).count(), 2);
        assert!(s.tools.presets.iter().all(|p| p.group != long));
    }

    #[test]
    fn free_group_numbers_past_taken_names() {
        let taken = ["Kit", "Kit (2)", "Kit 2"];
        assert_eq!(free_group("Set", usize::MAX, usize::MAX, true, |g| taken.contains(&g)), "Set");
        assert_eq!(free_group("Kit", usize::MAX, usize::MAX, true, |g| taken.contains(&g)), "Kit (3)");
        assert_eq!(free_group("Kit", usize::MAX, usize::MAX, false, |g| taken.contains(&g)), "Kit 3");
    }

    #[test]
    fn bad_params_fail_gracefully() {
        let mut s = crate::session();
        let n = s.tools.presets.len();
        for p in [
            json!({}),
            json!({"path": ""}),
            json!({"path": "/nonexistent/brushes.abr"}),
            json!({"data": 42}),
            json!({"data": "%%%not base64"}),
            json!({"data": ""}),
            json!({"data": "AAAA"}),
            json!({"data": photocraft_paint::tile::b64_encode(b"8BPS\0\x01junk")}),
            json!({"data": photocraft_paint::tile::b64_encode(&abr_v2()), "group": 5}),
            json!({"data": photocraft_paint::tile::b64_encode(&abr_v2()), "group": "  "}),
            json!({"data": photocraft_paint::tile::b64_encode(&abr_v2()[..20])}),
        ] {
            assert!(s.execute("brush.presets.importAbr", p.clone()).is_err(), "{p}");
        }
        assert_eq!(s.tools.presets.len(), n);
    }

    #[test]
    fn replacing_with_an_all_unsupported_abr_keeps_the_existing_group_and_errors() {
        use craft_psd::abr::write_v6;
        use craft_psd::descriptor::{Descriptor, UnicodeString, Value as DV};

        let text = |s: &str| DV::Text(UnicodeString::new_nul(s));
        let px = |v: f64| DV::UnitFloat { unit: *b"#Pxl", value: v };
        let pct = |v: f64| DV::UnitFloat { unit: *b"#Prc", value: v };
        let bristle = Descriptor::new("dBrush").with("Shp ", DV::Integer(0)).with("Dmtr", px(42.0)).with("Spcn", pct(2.0));
        let bristle_preset = Descriptor::new("brushPreset").with("Nm  ", text("Flat Fan")).with("Brsh", DV::Descriptor(bristle));
        let all_unsupported = photocraft_paint::tile::b64_encode(&write_v6(2, &[], &[], &[bristle_preset], true).unwrap());

        let missing_tip = Descriptor::new("sampledBrush").with("Dmtr", px(16.0)).with("Spcn", pct(25.0)).with("sampledData", text("$missing"));
        let missing_preset = Descriptor::new("brushPreset").with("Nm  ", text("Ghost Stamp")).with("Brsh", DV::Descriptor(missing_tip));
        let all_missing_tips = photocraft_paint::tile::b64_encode(&write_v6(2, &[], &[], &[missing_preset], true).unwrap());

        let empty_abr = photocraft_paint::tile::b64_encode(&write_v6(2, &[], &[], &[], true).unwrap());

        let mut s = crate::session();
        let seed_data = photocraft_paint::tile::b64_encode(&abr_v2());
        s.execute("brush.presets.importAbr", json!({"data": seed_data, "group": "Kit", "select": true})).unwrap();
        let mut own = s.tools.presets.iter().find(|p| p.group == "Kit").unwrap().clone();
        own.name = "My Kit Ink".into();
        std::sync::Arc::make_mut(&mut *s.tools.presets).push(own);

        let snapshot: Vec<_> = s.tools.presets.iter().map(|p| (p.group.clone(), p.name.clone(), p.builtin)).collect();
        let selected_before = s.tools.current_preset.clone();

        for (payload, expected_a, expected_b) in [
            (&all_unsupported, "no brushes PhotoCraft can use", "Flat Fan"),
            (&all_missing_tips, "no brushes PhotoCraft can use", "Ghost Stamp"),
            (&empty_abr, "holds no readable brushes", "not a readable brush file"),
        ] {
            for replace in [true, false] {
                let err = s
                    .execute("brush.presets.importAbr", json!({"data": payload, "group": "Kit", "replace": replace}))
                    .expect_err("all-unsupported .abr must return an error");
                let msg = err.to_string();
                assert!(msg.contains(expected_a) && msg.contains(expected_b), "replace={replace}: {msg}");
                let after: Vec<_> = s.tools.presets.iter().map(|p| (p.group.clone(), p.name.clone(), p.builtin)).collect();
                assert_eq!(after, snapshot, "replace={replace}: existing Kit group must stay intact");
                assert_eq!(s.tools.current_preset, selected_before, "replace={replace}: current brush selection must stay intact");
            }
        }
    }

    #[test]
    fn duplicate_gradient_names_remain_independently_selectable() {
        use craft_psd::grd::{GrdColor, GrdGradient, GrdStop, write};
        let gradients: Vec<_> = [0.2, 0.8]
            .into_iter()
            .map(|red| GrdGradient {
                name: "Duplicate".into(),
                stops: vec![
                    GrdStop { location: 0.0, midpoint: 0.5, color: GrdColor::Rgb([red, 0.0, 0.0]) },
                    GrdStop { location: 1.0, midpoint: 0.5, color: GrdColor::Rgb([1.0, 1.0, 1.0]) },
                ],
                ..Default::default()
            })
            .collect();
        let data = photocraft_paint::tile::b64_encode(&write(&gradients));
        let mut s = crate::session();
        // Re-importing over the group replaces it (`replace`, #10640), so it keeps the same names.
        for _ in 0..2 {
            let result = s.execute("gradient.presets.importGrd", json!({"data": data, "group": "Duplicates", "replace": true})).unwrap();
            assert_eq!(result["imported"], json!(["Duplicate", "Duplicate 2"]));
        }
        s.execute("gradient.presets.select", json!({"preset": "Duplicate"})).unwrap();
        let first = s.presets().gradient.clone();
        s.execute("gradient.presets.select", json!({"preset": "Duplicate 2"})).unwrap();
        assert_ne!(first.stops, s.presets().gradient.stops);
        let mut saved = s.presets().to_json(&s);
        let groups = saved["gradients"].as_array_mut().unwrap();
        let group = groups.iter_mut().find(|g| g["name"] == "Duplicates").unwrap();
        group["items"][1]["name"] = json!("Duplicate");
        s.load_presets_json(saved);
        let restored = s.presets().gradients.iter().find(|g| g.name == "Duplicates").unwrap();
        assert_eq!(restored.items[1].name, "Duplicate 2");
        assert_eq!(s.presets().gradient.name, "Duplicate 2");
        let result = s.execute("gradient.presets.importGrd", json!({"data": data, "group": "Other", "replace": false})).unwrap();
        assert_eq!(result["imported"], json!(["Duplicate 3", "Duplicate 4"]));
    }

    /// Re-importing without `replace` (the default) adds a sibling group, so its presets must get
    /// names distinct from the existing group's, keeping name-only selection unambiguous.
    #[test]
    fn default_gradient_reimport_keeps_names_unique_across_sibling_groups() {
        use craft_psd::grd::{GrdColor, GrdGradient, GrdStop, write};
        let gradients = vec![GrdGradient {
            name: "Sunset".into(),
            stops: vec![
                GrdStop { location: 0.0, midpoint: 0.5, color: GrdColor::Rgb([1.0, 0.0, 0.0]) },
                GrdStop { location: 1.0, midpoint: 0.5, color: GrdColor::Rgb([1.0, 1.0, 1.0]) },
            ],
            ..Default::default()
        }];
        let data = photocraft_paint::tile::b64_encode(&write(&gradients));
        let mut s = crate::session();
        let first = s.execute("gradient.presets.importGrd", json!({"data": data, "group": "Sky"})).unwrap();
        assert_eq!(first["imported"], json!(["Sunset"]));
        let second = s.execute("gradient.presets.importGrd", json!({"data": data, "group": "Sky"})).unwrap();
        assert_eq!(second["group"], json!("Sky (2)"));
        assert_eq!(second["imported"], json!(["Sunset 2"]));
        // Explicit `replace` drops the same-named group, so the original name is free again.
        let third = s.execute("gradient.presets.importGrd", json!({"data": data, "group": "Sky", "replace": true})).unwrap();
        assert_eq!(third["group"], json!("Sky"));
        assert_eq!(third["imported"], json!(["Sunset"]));
    }

    #[test]
    fn gradient_import_preserves_original_and_case_distinct_names() {
        use craft_psd::grd::{GrdColor, GrdGradient, GrdStop, write};
        let gradients: Vec<_> = ["Foo", "Foo", "Foo 2", "FOO"]
            .into_iter()
            .enumerate()
            .map(|(i, name)| GrdGradient {
                name: name.into(),
                stops: vec![
                    GrdStop { location: 0.0, midpoint: 0.5, color: GrdColor::Rgb([i as f32 / 4.0, 0.0, 0.0]) },
                    GrdStop { location: 1.0, midpoint: 0.5, color: GrdColor::Rgb([1.0, 1.0, 1.0]) },
                ],
                ..Default::default()
            })
            .collect();
        let mut s = crate::session();
        let result = s
            .execute(
                "gradient.presets.importGrd",
                json!({
                    "data": photocraft_paint::tile::b64_encode(&write(&gradients)), "group": "Names"
                }),
            )
            .unwrap();
        assert_eq!(result["imported"], json!(["Foo", "Foo 3", "Foo 2", "FOO"]));
        for (name, red) in [("Foo", 0.0), ("Foo 3", 0.25), ("Foo 2", 0.5), ("FOO", 0.75)] {
            s.execute("gradient.presets.select", json!({"preset": name})).unwrap();
            let current = s.presets().gradient.clone();
            assert_eq!(current.name, name);
            assert_eq!(current.stops[0].1, crate::presets::gradients::StopColor::Rgb([red, 0.0, 0.0]));
        }
        let mut tools = UniqueNames::new(["Foo"]);
        assert_eq!(tools.unique("FOO"), "FOO 2");
    }

    #[test]
    fn grd_import_adds_a_gradient_group() {
        use crate::presets::gradients::StopColor;
        use craft_psd::grd::{GrdColor, GrdGradient, GrdStop, write};
        let grads = vec![
            GrdGradient {
                name: "Ember".into(),
                noise: false,
                stops: vec![
                    GrdStop { location: 1.0, midpoint: 0.5, color: GrdColor::Rgb([1.0, 0.0, 0.0]) },
                    GrdStop { location: 0.0, midpoint: 0.5, color: GrdColor::Foreground },
                ],
                opacity: vec![(0.0, 1.0, 0.5), (1.0, 0.0, 0.5)],
            },
            GrdGradient { name: "Static".into(), noise: true, ..Default::default() },
        ];
        let mut s = crate::session();
        let data = photocraft_paint::tile::b64_encode(&write(&grads));
        let r = s.execute("gradient.presets.importGrd", json!({"data": data, "group": "Fire"})).unwrap();
        assert_eq!(r["imported"], json!(["Ember"]));
        assert_eq!(r["warnings"].as_array().map(Vec::len), Some(1));
        let g = s.presets().gradients.iter().find(|g| g.name == "Fire").unwrap();
        assert_eq!(g.items[0].stops, vec![(0.0, StopColor::Foreground), (1.0, StopColor::Rgb([1.0, 0.0, 0.0]))]);
        assert_eq!(g.items[0].opacity, vec![(0.0, 1.0), (1.0, 0.0)]);
        // Re-import adds a group beside it (#10640); with `replace` it replaces the group.
        let n = s.presets().gradients.len();
        let r = s.execute("gradient.presets.importGrd", json!({"data": data, "group": "Fire"})).unwrap();
        assert_eq!(r["group"], "Fire (2)");
        assert_eq!(s.presets().gradients.len(), n + 1);
        s.execute("gradient.presets.importGrd", json!({"data": data, "group": "Fire", "replace": true})).unwrap();
        assert_eq!(s.presets().gradients.len(), n + 1);
        assert_eq!(s.presets().gradients.iter().filter(|g| g.name == "Fire").count(), 1);
        for p in [json!({}), json!({"data": "@@"}), json!({"data": photocraft_paint::tile::b64_encode(b"8BGR\0\x03")}), json!({"path": "/nope.grd"})] {
            assert!(s.execute("gradient.presets.importGrd", p.clone()).is_err(), "{p}");
        }
        let only_noise = photocraft_paint::tile::b64_encode(&write(&grads[1..]));
        assert!(s.execute("gradient.presets.importGrd", json!({"data": only_noise})).is_err());
    }

    #[test]
    fn colour_conversions() {
        assert_eq!(hsb_to_rgb([120.0, 1.0, 1.0]), [0.0, 1.0, 0.0]);
        let w = lab_to_rgb([100.0, 0.0, 0.0]);
        assert!(w.iter().all(|v| (v - 1.0).abs() < 0.01), "{w:?}");
        let k = lab_to_rgb([0.0, 0.0, 0.0]);
        assert!(k.iter().all(|v| *v < 0.01), "{k:?}");
    }

    /// A 40×30 16-bit RGBA PNG: transparent, a white opaque band (no paint) and a black 10×6 block
    /// at (5, 8) (full paint).
    fn stamp_png16() -> Vec<u8> {
        let mut px = vec![0u16; 40 * 30 * 4];
        for y in 0..30 {
            for x in 0..40 {
                let i = (y * 40 + x) * 4;
                if (5..15).contains(&x) && (8..14).contains(&y) {
                    px[i + 3] = u16::MAX;
                } else if y >= 20 {
                    px[i..i + 4].copy_from_slice(&[u16::MAX; 4]);
                }
            }
        }
        let img = photocraft_codecs::Image::from_u16(40, 30, photocraft_codecs::ChannelLayout::Rgba, &px).unwrap();
        photocraft_codecs::encode(&img, photocraft_codecs::Format::Png, &Default::default()).unwrap()
    }

    #[test]
    fn imports_an_image_as_a_brush_tip() {
        use photocraft_paint::TipShape;
        let mut s = crate::session();
        let data = photocraft_paint::tile::b64_encode(&stamp_png16());
        let r = s.execute("brush.presets.importImage", json!({"data": data, "fileName": "Stamp.png"})).unwrap();
        assert_eq!(r, json!({"name": "Stamp", "width": 10, "height": 6}), "cropped to the dark block");
        let pr = s.tools.presets.iter().find(|p| p.name == "Stamp").unwrap();
        let TipShape::Sampled(tip) = &*pr.brush.tip else { panic!("sampled tip expected") };
        assert_eq!((tip.width, tip.height), (10, 6));
        assert!((pr.brush.size - 10.0).abs() < 1e-6);
        assert_eq!(s.tools.current_preset.as_deref(), Some("Stamp"), "the imported brush is current");
        assert!(matches!(*s.tools.brush.tip, TipShape::Sampled(_)));
        // A second import keeps the first: a new name, and `select: false` leaves the brush alone.
        let r = s.execute("brush.presets.importImage", json!({"data": data, "fileName": "Stamp.png", "select": false})).unwrap();
        assert_eq!(r["name"], "Stamp 2");
        assert_eq!(s.tools.current_preset.as_deref(), Some("Stamp"));

        // An 8-bit grayscale JPEG from disk: named after the file.
        let px: Vec<u8> = (0..24 * 24).map(|i| if (8..16).contains(&(i % 24)) && (4..20).contains(&(i / 24)) { 0 } else { 255 }).collect();
        let img = photocraft_codecs::Image::from_u8(24, 24, photocraft_codecs::ChannelLayout::Gray, px).unwrap();
        let jpeg = photocraft_codecs::encode(&img, photocraft_codecs::Format::Jpeg, &Default::default()).unwrap();
        let path = std::env::temp_dir().join(format!("pc-brush-tip-{}.jpg", std::process::id()));
        std::fs::write(&path, jpeg).unwrap();
        let r = s.execute("brush.presets.importImage", json!({"path": path.to_string_lossy()}));
        let _ = std::fs::remove_file(&path);
        let r = r.unwrap();
        assert!(r["name"].as_str().unwrap().starts_with("pc-brush-tip-"), "{r}");
        let (w, h) = (r["width"].as_u64().unwrap(), r["height"].as_u64().unwrap());
        assert!((8..=10).contains(&w) && (16..=18).contains(&h), "JPEG ringing aside, the bar: {r}");
    }

    #[test]
    fn importing_an_image_brush_and_selecting_it_keeps_smoothing_and_locked_sections() {
        // The review of photocraft#23118's fix: Smoothing and a locked section stay the tool's too.
        let mut s = crate::session();
        let mut current = (*s.tools.brush).clone();
        current.smoothing.amount = 0.4;
        current.smoothing.pulled_string = true;
        current.texture.enabled = true;
        current.locks.texture = true;
        *s.tools.brush = current.clone();
        let data = photocraft_paint::tile::b64_encode(&stamp_png16());
        let r = s.execute("brush.presets.importImage", json!({"data": data, "fileName": "Stamp.png"})).unwrap();
        let b = &s.tools.brush;
        assert!(matches!(&*b.tip, photocraft_paint::TipShape::Sampled(_)), "the imported tip is the current brush");
        assert_eq!(b.smoothing, current.smoothing, "Smoothing stays the tool's");
        assert_eq!((b.locks.texture, b.texture.enabled), (true, true), "the locked Texture section stays");
        let name = r["name"].as_str().unwrap();
        assert_eq!(b.size, s.tools.presets.iter().find(|p| p.name == name).unwrap().brush.size, "the new tip keeps its own size");
    }

    #[test]
    fn importing_an_image_brush_and_selecting_it_keeps_tool_options() {
        // photocraft#23118: an image import selected at once (the default) changes the tip, not the
        // options bar's Mode, Opacity, Flow and pressure toggles.
        let mut s = crate::session();
        let mut current = (*s.tools.brush).clone();
        current.mode = photocraft_color::BlendMode::Multiply;
        current.opacity = 0.5;
        current.flow = 0.6;
        current.pressure_size = !current.pressure_size;
        *s.tools.brush = current.clone();
        let data = photocraft_paint::tile::b64_encode(&stamp_png16());
        s.execute("brush.presets.importImage", json!({"data": data, "fileName": "Stamp.png"})).unwrap();
        let b = &s.tools.brush;
        assert!(matches!(&*b.tip, photocraft_paint::TipShape::Sampled(_)), "the imported tip is the current brush");
        assert_eq!(
            (b.mode, b.opacity, b.flow, b.pressure_size, b.pressure_opacity),
            (current.mode, current.opacity, current.flow, current.pressure_size, current.pressure_opacity),
            "the options bar keeps its tool settings"
        );
    }

    #[test]
    fn picking_an_image_imported_brush_keeps_tool_options() {
        // photocraft#20095: an image import has no capture boxes, so picking its preset keeps the
        // options bar's Opacity and Flow while the sampled tip applies.
        let mut s = crate::session();
        let data = photocraft_paint::tile::b64_encode(&stamp_png16());
        s.execute("brush.presets.importImage", json!({"data": data, "fileName": "Stamp.png", "select": false})).unwrap();
        let pr = s.tools.presets.iter().find(|p| p.name == "Stamp").unwrap();
        let current = photocraft_paint::BrushSettings { opacity: 0.5, flow: 0.6, ..Default::default() };
        assert!((pr.brush.opacity, pr.brush.flow) != (current.opacity, current.flow), "the sampled brush's own options differ");
        let picked = pr.picked_over(&current);
        assert_eq!((picked.opacity, picked.flow), (0.5, 0.6));
        assert!(matches!(&*picked.tip, photocraft_paint::TipShape::Sampled(_)), "the imported tip still applies");
    }

    #[test]
    fn image_brush_import_fails_cleanly() {
        let mut s = crate::session();
        let white = photocraft_codecs::Image::from_u8(4, 4, photocraft_codecs::ChannelLayout::Gray, vec![255; 16]).unwrap();
        let white = photocraft_paint::tile::b64_encode(&photocraft_codecs::encode(&white, photocraft_codecs::Format::Png, &Default::default()).unwrap());
        let n = s.tools.presets.len();
        for p in [
            json!({}),
            json!({"data": white}),
            json!({"data": "@@"}),
            json!({"data": photocraft_paint::tile::b64_encode(b"not an image")}),
            json!({"data": white, "name": 3}),
            json!({"data": white, "fileName": ""}),
            json!({"path": "/nope/brush.png"}),
        ] {
            assert!(s.execute("brush.presets.importImage", p.clone()).is_err(), "{p}");
        }
        assert_eq!(s.tools.presets.len(), n, "a failed import adds nothing");
    }

    #[test]
    fn preset_file_import_refuses_a_directory() {
        let dir = tempfile::tempdir().unwrap();
        let result = file_bytes_limited(&json!({"path": dir.path().to_string_lossy()}), "t", "f", 16);
        assert!(result.is_err(), "a directory is not imported as a preset file");
        #[cfg(unix)]
        assert!(result.unwrap_err().to_string().contains("not a regular file"));
    }

    #[test]
    fn abr_files_get_a_larger_size_cap() {
        // 1 GiB on 64-bit; 32-bit (wasm) keeps 512 MiB so a big file fails cleanly instead of aborting.
        const WANT: u64 = if cfg!(target_pointer_width = "64") { 1 << 30 } else { 512 << 20 };
        const _: () = assert!(MAX_ABR_FILE_BYTES == WANT && MAX_ABR_FILE_BYTES >= MAX_FILE_BYTES);
        let dir = std::env::temp_dir().join(format!("pc-abr-cap-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("cap.abr");
        std::fs::write(&path, [0u8; 10]).unwrap();
        let p = json!({"path": path.to_string_lossy()});
        assert!(file_bytes_limited(&p, "t", "f", 10).is_ok());
        assert!(file_bytes_limited(&p, "t", "f", 9).is_err(), "a file over the cap is refused before reading");
        // A sparse file between the two caps: refused as a .grd, which is checked before reading.
        let big = dir.join("big.grd");
        std::fs::File::create(&big).unwrap().set_len(MAX_FILE_BYTES + 1).unwrap();
        let err = crate::session().execute("gradient.presets.importGrd", json!({"path": big.to_string_lossy()})).unwrap_err();
        assert!(err.to_string().contains("too large"), "{err}");
        let data = json!({"data": "A".repeat(16)});
        assert!(file_bytes_limited(&data, "t", "f", 12).is_ok());
        assert!(file_bytes_limited(&data, "t", "f", 8).is_err());
        std::fs::remove_dir_all(&dir).ok();
    }

    /// #19829: a refused file says how large it is and how large it may be. The size stays in
    /// bytes: rounded, a file just over the limit would read the same as the limit.
    #[test]
    fn an_oversized_preset_file_error_names_its_size_and_the_limit() {
        let path = std::env::temp_dir().join(format!("pc-preset-limit-{}.asl", std::process::id()));
        std::fs::File::create(&path).unwrap().set_len(3 << 19).unwrap();
        let error = file_bytes_limited(&json!({"path": path.to_string_lossy()}), "t", "f", 1 << 20).unwrap_err().to_string();
        std::fs::remove_file(&path).ok();
        assert!(error.contains(&(3_u64 << 19).to_string()), "{error}");
        assert_eq!(error.matches("1 MiB").count(), 1, "only the limit reads as 1 MiB: {error}");
    }

    #[test]
    fn unique_names() {
        let mut taken = UniqueNames::new(["A", "a 2"]);
        assert_eq!(taken.unique("a"), "a 3");
        assert_eq!(taken.unique("B"), "B");
    }
}
