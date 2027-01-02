//! Swatches panel commands (`swatches.*`): add, delete, rename, reorder and group swatches, set
//! the foreground or background colour from one, restore the defaults, and import or export
//! swatch files (`.aco`, `.act`, `.ase`, `.gpl`; export also `.css`).
//!
//! The library is [`PresetState::swatches`](crate::presets::PresetState) (model and colour
//! conversions in [`crate::presets::swatches`]); the file formats are craft-color's
//! (`craft::color_ui::palette`). Swatches are addressed by name (names are kept unique across the
//! library, as for the other presets), optionally narrowed by `group`, or by `index` (position
//! across all groups, in panel order). Like the other preset commands they change the
//! preferences document, not a document's history.

use crate::presets::PresetsExt;
use crate::presets::presets_changed;
use craft::color_ui::palette::{SwatchFormat, SwatchNote, default_swatches, read_swatches, write_swatches};
use serde_json::{Value, json};

use crate::commands::CommandSpec;
use crate::presets::swatches::{
    SwatchColor, SwatchConv, SwatchEntry, SwatchGroup, SwatchKind, SwatchPaint, color_from_param, color_json, hex, kind_id, parse_kind,
};
use crate::presets::{bad, str_param};
use crate::{Result, Session};

/// Most swatches the library holds (imports beyond it are refused).
pub const MAX_SWATCHES: usize = 100_000;
/// Most groups the library holds.
pub const MAX_GROUPS: usize = 10_000;
/// Longest swatch or group name kept (characters).
pub const MAX_NAME: usize = 255;

/// Trim a hand-edited or imported library to the limits (never refuse to start over it).
pub fn cap_library(groups: &mut Vec<SwatchGroup>) {
    groups.truncate(MAX_GROUPS);
    let mut left = MAX_SWATCHES;
    for g in groups.iter_mut() {
        g.entries.truncate(left);
        left -= g.entries.len();
        g.name = clip(&g.name);
        for s in &mut g.entries {
            s.name = clip(&s.name);
        }
    }
}

fn clip(s: &str) -> String {
    s.chars().take(MAX_NAME).collect()
}

fn total(groups: &[SwatchGroup]) -> usize {
    groups.iter().map(|g| g.entries.len()).sum()
}

fn always(_: &Session) -> std::result::Result<(), String> {
    Ok(())
}

fn has_swatches(s: &Session) -> std::result::Result<(), String> {
    if total(&s.presets().swatches) > 0 { Ok(()) } else { Err("the Swatches panel is empty".into()) }
}

fn can_apply(s: &Session) -> std::result::Result<(), String> {
    s.active().ok_or("no document open")?;
    has_swatches(s)
}

fn has_groups(s: &Session) -> std::result::Result<(), String> {
    if s.presets().swatches.is_empty() { Err("there are no swatch groups".into()) } else { Ok(()) }
}

fn name_param(p: &Value, k: &str, cmd: &str) -> Result<Option<String>> {
    match p.get(k) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) if !s.trim().is_empty() => Ok(Some(clip(s.trim()))),
        Some(_) => Err(bad(cmd, format!("`{k}` must be a non-empty string"))),
    }
}

/// Position (group, swatch) of the swatch called `name`, optionally only in `group`.
fn locate_swatch(groups: &[SwatchGroup], name: &str, group: Option<&str>) -> Option<(usize, usize)> {
    crate::presets::find_in(groups.iter().map(|g| (g.name.as_str(), g.entries.iter().map(|e| e.name.as_str()))), name, group)
}

/// `base`, or `base 2`, `base 3`… so swatch names stay unique across all groups.
fn unique_swatch_name(groups: &[SwatchGroup], base: &str) -> String {
    crate::presets::unique_name_by(base, |n| groups.iter().any(|g| g.entries.iter().any(|e| e.name == n)))
}

/// `base`, or `base 1`, `base 2`… so group names stay unique.
fn unique_group(groups: &[SwatchGroup], base: &str) -> String {
    crate::presets::unique_group(base, |n| groups.iter().any(|g| g.name == n))
}

/// The swatch a command names: `"swatch"` (name, narrowed by `"group"`) or `"index"`.
fn locate(s: &Session, p: &Value, cmd: &str) -> Result<(usize, usize)> {
    let groups = &s.presets().swatches;
    if let Some(name) = str_param(p, "swatch") {
        return locate_swatch(groups, name, str_param(p, "group")).ok_or_else(|| bad(cmd, format!("no swatch \"{name}\" (see swatches.list)")));
    }
    if let Some(i) = p.get("index") {
        let i = i.as_u64().ok_or_else(|| bad(cmd, "`index` must be a non-negative integer"))?;
        let mut left = usize::try_from(i).unwrap_or(usize::MAX);
        for (gi, g) in groups.iter().enumerate() {
            if left < g.entries.len() {
                return Ok((gi, left));
            }
            left -= g.entries.len();
        }
        return Err(bad(cmd, format!("no swatch at index {i} (the panel has {})", total(groups))));
    }
    Err(bad(cmd, "give `swatch` (a name) or `index`"))
}

/// Name → position of the first swatch with that name (optionally only in `group`), so commands
/// taking lists of names stay linear on big libraries.
fn index_by_name<'a>(groups: &'a [SwatchGroup], group: Option<&str>) -> std::collections::HashMap<&'a str, (usize, usize)> {
    let mut m = std::collections::HashMap::new();
    for (gi, g) in groups.iter().enumerate().filter(|(_, g)| group.is_none_or(|n| g.name == n)) {
        for (ii, sw) in g.entries.iter().enumerate() {
            m.entry(sw.name.as_str()).or_insert((gi, ii));
        }
    }
    m
}

fn group_of(s: &Session, name: &str, cmd: &str) -> Result<usize> {
    s.presets().swatches.iter().position(|g| g.name == name).ok_or_else(|| bad(cmd, format!("no swatch group \"{name}\"")))
}

/// A swatch's name and kind, and its colour fields when it holds a colour (gradient, pattern and None swatches
/// hold none).
fn swatch_json(conv: &SwatchConv, sw: &SwatchEntry) -> Value {
    let mut v = match sw.color() {
        Some(color) => {
            let mut v = color_json(color);
            v["hex"] = json!(hex(conv.rgb(color)));
            v
        }
        None => json!({}),
    };
    v["name"] = json!(sw.name);
    if sw.kind != SwatchKind::Process {
        v["kind"] = json!(kind_id(sw.kind));
    }
    v
}

// ------------------------------------------------------------------ commands

fn list(s: &mut Session, _: &Value) -> Result<Value> {
    let conv = SwatchConv::new(s);
    let groups: Vec<Value> = s
        .presets()
        .swatches
        .iter()
        .map(|g| json!({"name": g.name, "swatches": g.entries.iter().map(|sw| swatch_json(&conv, sw)).collect::<Vec<_>>()}))
        .collect();
    Ok(json!({"groups": groups, "count": total(&s.presets().swatches)}))
}

fn add(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "swatches.add";
    let color = match p.get("color") {
        None | Some(Value::Null) => {
            let f = s.tools.foreground;
            SwatchColor::Rgb([f[0], f[1], f[2]].map(|v| if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 }))
        }
        Some(v) => color_from_param(v).map_err(|e| bad(CMD, e))?,
    };
    let kind = match str_param(p, "kind") {
        None => SwatchKind::Process,
        Some(k) => parse_kind(k).ok_or_else(|| bad(CMD, format!("unknown kind `{k}` (process|global|spot)")))?,
    };
    if total(&s.presets().swatches) >= MAX_SWATCHES {
        return Err(bad(CMD, format!("the Swatches panel is full ({MAX_SWATCHES} swatches)")));
    }
    let group = name_param(p, "group", CMD)?;
    let explicit = name_param(p, "name", CMD)?;
    let groups = &mut s.presets_mut().swatches;
    let name = match explicit {
        Some(n) => unique_swatch_name(groups, &n),
        // Photoshop's default: "Color Swatch 1", "Color Swatch 2"…
        None => {
            let taken = |n: &str| groups.iter().any(|g| g.entries.iter().any(|i| i.name == n));
            (1..).map(|i| format!("Color Swatch {i}")).find(|n| !taken(n)).unwrap_or_default()
        }
    };
    let gi = match group {
        Some(g) => match groups.iter().position(|x| x.name == g) {
            Some(i) => i,
            None => {
                if groups.len() >= MAX_GROUPS {
                    return Err(bad(CMD, "too many swatch groups"));
                }
                groups.push(SwatchGroup { name: g, entries: Vec::new() });
                groups.len() - 1
            }
        },
        None => {
            if groups.is_empty() {
                groups.push(SwatchGroup { name: "Swatches".into(), entries: Vec::new() });
            }
            0
        }
    };
    let entries = &mut groups[gi].entries;
    let at = match p.get("index") {
        None | Some(Value::Null) => entries.len(),
        Some(v) => usize::try_from(v.as_u64().ok_or_else(|| bad(CMD, "`index` must be a non-negative integer"))?).unwrap_or(usize::MAX).min(entries.len()),
    };
    entries.insert(at, SwatchEntry { name: name.clone(), paint: SwatchPaint::Color(color), kind });
    let gname = groups[gi].name.clone();
    presets_changed(s);
    Ok(json!({"name": name, "group": gname, "index": at}))
}

fn delete(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "swatches.delete";
    let mut targets: Vec<(usize, usize)> = match p.get("swatch") {
        Some(Value::Array(a)) => {
            let ix = index_by_name(&s.presets().swatches, str_param(p, "group"));
            let mut v = Vec::with_capacity(a.len().min(MAX_SWATCHES));
            for n in a {
                let name = n.as_str().ok_or_else(|| bad(CMD, "`swatch` names must be strings"))?;
                v.push(*ix.get(name).ok_or_else(|| bad(CMD, format!("no swatch \"{name}\" (see swatches.list)")))?);
            }
            v
        }
        _ => vec![locate(s, p, CMD)?],
    };
    // Remove from the back so earlier positions stay valid; duplicates count once.
    targets.sort_unstable();
    targets.dedup();
    let groups = &mut s.presets_mut().swatches;
    let mut names = Vec::with_capacity(targets.len());
    for (gi, ii) in targets.into_iter().rev() {
        if let Some(g) = groups.get_mut(gi)
            && ii < g.entries.len()
        {
            names.push(g.entries.remove(ii).name);
        }
    }
    names.reverse();
    presets_changed(s);
    Ok(json!({"deleted": names}))
}

fn rename(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "swatches.rename";
    let (gi, ii) = locate(s, p, CMD)?;
    let to = name_param(p, "name", CMD)?.ok_or_else(|| bad(CMD, "missing `name`"))?;
    let groups = &mut s.presets_mut().swatches;
    if groups[gi].entries[ii].name != to && locate_swatch(groups, &to, None).is_some() {
        return Err(bad(CMD, format!("a swatch named \"{to}\" already exists")));
    }
    groups[gi].entries[ii].name = to.clone();
    presets_changed(s);
    Ok(json!({"name": to}))
}

fn move_swatch(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "swatches.move";
    let (gi, ii) = locate(s, p, CMD)?;
    let ti = match name_param(p, "to", CMD)? {
        Some(t) => group_of(s, &t, CMD)?,
        None => gi,
    };
    let at = match p.get("position") {
        None | Some(Value::Null) => None,
        Some(v) => Some(usize::try_from(v.as_u64().ok_or_else(|| bad(CMD, "`position` must be a non-negative integer"))?).unwrap_or(usize::MAX)),
    };
    let groups = &mut s.presets_mut().swatches;
    let item = groups[gi].entries.remove(ii);
    let entries = &mut groups[ti].entries;
    let at = at.unwrap_or(entries.len()).min(entries.len());
    entries.insert(at, item);
    let gname = groups[ti].name.clone();
    presets_changed(s);
    Ok(json!({"group": gname, "position": at}))
}

/// `swatches.moveGroup`: the group to index `to` among the groups (clamped to the list).
fn move_group(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "swatches.moveGroup";
    let g = name_param(p, "group", CMD)?.ok_or_else(|| bad(CMD, "missing `group`"))?;
    let to = p.get("to").and_then(Value::as_u64).ok_or_else(|| bad(CMD, "`to` must be a non-negative integer"))?;
    let from = group_of(s, &g, CMD)?;
    let groups = &mut s.presets_mut().swatches;
    let at = usize::try_from(to).unwrap_or(usize::MAX).min(groups.len() - 1);
    let group = groups.remove(from);
    groups.insert(at, group);
    presets_changed(s);
    Ok(json!({"group": g, "position": at}))
}

fn new_group(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "swatches.newGroup";
    if s.presets().swatches.len() >= MAX_GROUPS {
        return Err(bad(CMD, "too many swatch groups"));
    }
    let base = name_param(p, "name", CMD)?.unwrap_or_else(|| "Group".into());
    // Swatches to move into the new group (Photoshop: New Group from the selected swatches).
    let mut moving: Vec<(usize, usize)> = Vec::new();
    if let Some(a) = p.get("swatches") {
        let a = a.as_array().ok_or_else(|| bad(CMD, "`swatches` must be a list of names"))?;
        let ix = index_by_name(&s.presets().swatches, None);
        for n in a {
            let name = n.as_str().ok_or_else(|| bad(CMD, "`swatches` names must be strings"))?;
            moving.push(*ix.get(name).ok_or_else(|| bad(CMD, format!("no swatch \"{name}\"")))?);
        }
    }
    moving.sort_unstable();
    moving.dedup();
    let groups = &mut s.presets_mut().swatches;
    let name = unique_group(groups, &base);
    let mut entries: Vec<SwatchEntry> = Vec::with_capacity(moving.len());
    for (gi, ii) in moving.into_iter().rev() {
        entries.push(groups[gi].entries.remove(ii));
    }
    entries.reverse();
    let n = entries.len();
    groups.push(SwatchGroup { name: name.clone(), entries });
    presets_changed(s);
    Ok(json!({"group": name, "moved": n}))
}

fn rename_group(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "swatches.renameGroup";
    let g = name_param(p, "group", CMD)?.ok_or_else(|| bad(CMD, "missing `group`"))?;
    let to = name_param(p, "name", CMD)?.ok_or_else(|| bad(CMD, "missing `name`"))?;
    let i = group_of(s, &g, CMD)?;
    if g != to && s.presets().swatches.iter().any(|x| x.name == to) {
        return Err(bad(CMD, format!("a group named \"{to}\" already exists")));
    }
    s.presets_mut().swatches[i].name = to.clone();
    presets_changed(s);
    Ok(json!({"group": to}))
}

fn delete_group(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "swatches.deleteGroup";
    let g = name_param(p, "group", CMD)?.ok_or_else(|| bad(CMD, "missing `group`"))?;
    let keep = match p.get("keepSwatches") {
        None | Some(Value::Null) => false,
        Some(v) => v.as_bool().ok_or_else(|| bad(CMD, "`keepSwatches` must be true or false"))?,
    };
    let i = group_of(s, &g, CMD)?;
    let groups = &mut s.presets_mut().swatches;
    if keep && groups.len() < 2 {
        return Err(bad(CMD, "there is no other group to keep the swatches in"));
    }
    let removed = groups.remove(i);
    let n = removed.entries.len();
    if keep {
        // Into the group above (or the new first group), like Photoshop's "Delete Group Only".
        let into = i.saturating_sub(1).min(groups.len().saturating_sub(1));
        if let Some(t) = groups.get_mut(into) {
            t.entries.extend(removed.entries);
        }
    }
    presets_changed(s);
    Ok(json!({"group": g, if keep { "kept" } else { "deleted" }: n}))
}

fn use_swatch(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "swatches.use";
    let (gi, ii) = locate(s, p, CMD)?;
    let target = str_param(p, "target").unwrap_or("foreground");
    let sw = s.presets().swatches[gi].entries[ii].clone();
    let Some(&color) = sw.color() else {
        return Err(bad(CMD, format!("swatch \"{}\" holds no colour", sw.name)));
    };
    let role = match target {
        "foreground" => 0,
        "background" => 1,
        t => return Err(bad(CMD, format!("unknown target `{t}` (foreground|background)"))),
    };
    let rgb = pick(s, role, color);
    Ok(json!({"swatch": sw.name, "target": target, "hex": hex(rgb)}))
}

/// Makes `color` the foreground (`role` 0) or the background colour (1), and returns it in the RGB working space.
pub(crate) fn pick(s: &mut Session, role: usize, color: SwatchColor) -> [f32; 3] {
    let rgb = SwatchConv::new(s).rgb(&color);
    let c = [rgb[0], rgb[1], rgb[2], 1.0];
    if role == 0 {
        s.tools.foreground = c;
    } else {
        s.tools.background = c;
    }
    // A CMYK swatch keeps its inks (as a colour picked in CMYK does, #4196): the Color Picker
    // shows them and a CMYK document is painted with them, not with the sRGB round trip (#7474).
    s.tools.clear_role_cmyk(role);
    // A swatch is a new colour: the HSB the old one was picked as no longer applies, even to the same RGB (#19690).
    if let Some(model) = s.tools.model_roles.get_mut(role) {
        *model = None;
    }
    if let Some(inks) = swatch_inks(color) {
        s.tools.remember_role_cmyk(role, inks);
        s.tools.remember_cmyk(rgb, inks);
    }
    rgb
}

/// The inks of a CMYK swatch, clamped to 0..1; `None` for another colour model or inks that are not finite.
fn swatch_inks(color: SwatchColor) -> Option<[f32; 4]> {
    match color {
        SwatchColor::Cmyk(inks) if inks.iter().all(|v| v.is_finite()) => Some(inks.map(|v| v.clamp(0.0, 1.0))),
        _ => None,
    }
}

fn reset(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "swatches.reset";
    let append = match p.get("append") {
        None | Some(Value::Null) => false,
        Some(v) => v.as_bool().ok_or_else(|| bad(CMD, "`append` must be true or false"))?,
    };
    let mut b = default_swatches();
    if append {
        if total(&s.presets().swatches) + total(&b) > MAX_SWATCHES || s.presets().swatches.len() + b.len() > MAX_GROUPS {
            return Err(bad(CMD, "the Swatches panel is full"));
        }
        for g in &mut b {
            g.name = unique_group(&s.presets().swatches, &g.name);
            for sw in &mut g.entries {
                sw.name = unique_swatch_name(&s.presets().swatches, &sw.name);
            }
            s.presets_mut().swatches.push(g.clone());
        }
    } else {
        s.presets_mut().swatches = b;
    }
    presets_changed(s);
    Ok(json!({"groups": s.presets().swatches.len(), "count": total(&s.presets().swatches)}))
}

// ------------------------------------------------------------------ files

/// Colors in an `.act` color table (what the format holds).
pub const ACT_COLORS: usize = craft_psd::act::COLOR_COUNT;

/// A file chosen with the Color Table dialog's Load… as `#rrggbb` colors plus the transparent
/// index, told apart by its extension (`name`'s, any case). Swatches (`.aco`) and RIFF palettes
/// (`.pal`) give their first [`ACT_COLORS`] RGB colors in file order and no transparent index;
/// swatches in other color models are left out, as how they load is not measured. Anything
/// else is read as an `.act` ([`act_table`]). A file without RGB colors is refused.
pub fn color_table_file(name: &str, bytes: &[u8]) -> std::result::Result<(Vec<String>, Option<u64>), String> {
    let ext = std::path::Path::new(name).extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase);
    let colors: Vec<String> = match ext.as_deref() {
        Some("aco") => {
            // Only swatches: an `.ase` or GIMP palette renamed to `.aco` isn't one.
            let format = SwatchFormat::sniff(bytes, "table.aco");
            if format != Some(SwatchFormat::Aco) {
                return Err("not a swatches (.aco) file".into());
            }
            let (groups, _) = read_swatches(bytes, "table.aco").map_err(|e| e.to_string())?;
            let rgb = |e: &SwatchEntry| match e.color() {
                Some(SwatchColor::Rgb(v)) => Some(hex(*v)),
                _ => None,
            };
            groups.iter().flat_map(|g| &g.entries).filter_map(rgb).take(ACT_COLORS).collect()
        }
        Some("pal") => craft::palette::parse_riff_pal(bytes)?.iter().take(ACT_COLORS).map(|[r, g, b]| format!("#{r:02x}{g:02x}{b:02x}")).collect(),
        _ => return act_table(bytes),
    };
    if colors.is_empty() {
        return Err("the file holds no RGB colors".into());
    }
    Ok((colors, None))
}

/// `.act` bytes as `#rrggbb` colors plus the transparent index, for the Color Table dialog.
/// A trailer count of 0 gives one white entry, as Photoshop loads it, never an empty table
/// that `image.mode.colorTable` would refuse.
pub fn act_table(bytes: &[u8]) -> std::result::Result<(Vec<String>, Option<u64>), String> {
    let f = craft_psd::act::parse(bytes).map_err(|e| e.to_string())?;
    let hex = |c: &[u8; 3]| format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2]);
    let mut colors: Vec<String> = f.used().iter().map(hex).collect();
    if colors.is_empty() {
        colors.push(hex(&[255, 255, 255]));
    }
    Ok((colors, f.transparent_index().map(|i| i as u64)))
}

/// Encode colors as `.act` bytes (at most [`ACT_COLORS`]); the transparent index is kept.
///
/// As Photoshop saves a Color Table: the count/transparent trailer follows the 256 colors only
/// when the table is shorter than 256 colors or has a transparent index, so a full table without
/// one is the bare 768-byte palette (#14375). A full table's count is left out here; with a
/// transparent index `craft_psd::act::write` still writes the trailer, with the count 256.
pub fn act_bytes(colors: &[[u8; 3]], transparent: Option<u16>) -> std::result::Result<Vec<u8>, String> {
    let used = colors.len().min(ACT_COLORS);
    let count = (used < ACT_COLORS).then_some(used as u16);
    craft_psd::act::write(colors, count, transparent).map_err(|e| e.to_string())
}

/// The format an id or extension names (`aco`, `.ACT`, …).
fn parse_format(s: &str) -> Option<SwatchFormat> {
    SwatchFormat::from_name(&format!("x.{}", s.trim_start_matches('.')))
}

/// One sentence for a note of a read (`writing` false) or a write of `format`.
fn word_note(note: &SwatchNote, format: SwatchFormat, writing: bool) -> String {
    let ext = format.extension();
    match *note {
        SwatchNote::BookColors(n) if writing => {
            format!("{n} colour-book swatches can't be stored in a .{ext} file and were left out (save as .aco to keep them)")
        }
        SwatchNote::BookColors(n) => {
            format!("{n} swatches use a colour book or colour space PhotoCraft can't show; they are kept (shown gray) and saved back unchanged")
        }
        SwatchNote::Skipped(n) => format!("{n} swatches in an unknown colour model were skipped"),
        SwatchNote::GroupsFlattened => format!(".{ext} files have no groups; the swatches were saved as one list"),
        SwatchNote::ConvertedToRgb(n) => format!("{n} non-RGB swatches were converted to RGB to fit a .{ext} file"),
        SwatchNote::KindsDropped(n) => {
            format!("{n} spot or global swatches were saved as process colours; .{ext} files don't mark them (save as .ase to keep them)")
        }
        SwatchNote::Truncated(n) => format!("only the first {ACT_COLORS} swatches fit in an .act file; {n} were left out"),
        SwatchNote::NamesCut(n) => format!("{n} names were cut to the length the .{ext} format holds"),
        SwatchNote::TransparentKept(n) => format!("color {n} is the table's transparent color; swatches have no transparency so it was kept opaque"),
        // The note list may grow (the enum is non-exhaustive).
        _ => "some data could not be kept".into(),
    }
}

fn import(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "swatches.import";
    let (bytes, stem) = crate::preset_import_cmds::file_bytes(p, CMD, ".aco, .act, .ase or .gpl file")?;
    let mode = str_param(p, "mode").unwrap_or("append");
    let replace = match mode {
        "append" => false,
        "replace" => true,
        m => return Err(bad(CMD, format!("unknown mode `{m}` (append|replace)"))),
    };
    let group = match name_param(p, "group", CMD)? {
        Some(g) => g,
        None if !stem.trim().is_empty() => clip(stem.trim()),
        None => "Imported Swatches".into(),
    };
    // The extension is a hint for the sniffing: an explicit `format`, else the path's extension,
    // else none (`bin`). An `.act` has no signature: without a hint it is told by its length.
    let hint = match str_param(p, "format") {
        Some(f) => {
            let format = parse_format(f).ok_or_else(|| bad(CMD, format!("unknown format `{f}` (aco|act|ase|gpl)")))?;
            if !format.can_read() {
                return Err(bad(CMD, format!(".{} files can be written, not read", format.extension())));
            }
            format.extension().to_string()
        }
        None => str_param(p, "path").and_then(|path| std::path::Path::new(path).extension()).and_then(|e| e.to_str()).unwrap_or("bin").to_string(),
    };
    let format = SwatchFormat::sniff(&bytes, &format!("{group}.{hint}")).ok_or_else(|| bad(CMD, "not an .aco, .act, .ase or .gpl swatch file"))?;
    // The group name is the file stem: craft-color names ungrouped colours after it.
    let (groups, report) = read_swatches(&bytes, &format!("{group}.{}", format.extension())).map_err(|e| bad(CMD, e.to_string()))?;
    let warnings: Vec<String> = report.notes.iter().map(|n| word_note(n, format, false)).collect();
    let base: Vec<SwatchGroup> = if replace { Vec::new() } else { s.presets().swatches.clone() };
    if total(&base) + total(&groups) > MAX_SWATCHES || base.len() + groups.len() > MAX_GROUPS {
        return Err(bad(CMD, format!("too many swatches: the panel holds at most {MAX_SWATCHES} in {MAX_GROUPS} groups")));
    }
    let mut lib = base;
    let count = total(&groups);
    let mut names = Vec::with_capacity(groups.len());
    // Names stay unique across the library (agents address swatches by name).
    let mut next: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    let mut taken: std::collections::HashSet<String> = lib.iter().flat_map(|g| g.entries.iter().map(|i| i.name.clone())).collect();
    // Group names are numbered from 1 as in `unique_group` ("Grays 1"), and the numbering
    // resumes per base name.
    let mut group_next: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    let mut group_taken: std::collections::HashSet<String> = lib.iter().map(|g| g.name.clone()).collect();
    for mut g in groups {
        g.name = clip(&g.name);
        if group_taken.contains(&g.name) {
            let from = group_next.get(&g.name).copied().unwrap_or(1);
            let (i, n) = (from..).map(|i| (i, format!("{} {i}", g.name))).find(|(_, n)| !group_taken.contains(n)).unwrap_or((from, g.name.clone()));
            group_next.insert(g.name.clone(), i + 1);
            g.name = n;
        }
        group_taken.insert(g.name.clone());
        for sw in &mut g.entries {
            sw.name = clip(&sw.name);
            if taken.contains(&sw.name) {
                // Resume numbering per base name, so a file of identical names stays linear.
                let from = next.get(&sw.name).copied().unwrap_or(2);
                let (i, n) = (from..).map(|i| (i, format!("{} {i}", sw.name))).find(|(_, n)| !taken.contains(n)).unwrap_or((from, sw.name.clone()));
                next.insert(sw.name.clone(), i + 1);
                sw.name = n;
            }
            taken.insert(sw.name.clone());
        }
        names.push(g.name.clone());
        lib.push(g);
    }
    s.presets_mut().swatches = lib;
    presets_changed(s);
    Ok(json!({"format": format.extension(), "mode": mode, "groups": names, "count": count, "warnings": warnings}))
}

fn export(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "swatches.export";
    let path = str_param(p, "path");
    let format = match str_param(p, "format") {
        Some(f) => parse_format(f).ok_or_else(|| bad(CMD, format!("unknown format `{f}` (aco|act|ase|gpl|css)")))?,
        None => path.and_then(SwatchFormat::from_name).unwrap_or(SwatchFormat::Aco),
    };
    let mut groups: Vec<SwatchGroup> = match name_param(p, "group", CMD)? {
        Some(g) => vec![s.presets().swatches[group_of(s, &g, CMD)?].clone()],
        None => s.presets().swatches.clone(),
    };
    // Only some swatches (Photoshop: Export Selected Swatches).
    if let Some(a) = p.get("swatches") {
        let a = a.as_array().ok_or_else(|| bad(CMD, "`swatches` must be a list of names"))?;
        let mut want = std::collections::HashSet::with_capacity(a.len().min(MAX_SWATCHES));
        {
            let ix = index_by_name(&groups, None);
            for n in a {
                let name = n.as_str().ok_or_else(|| bad(CMD, "`swatches` names must be strings"))?;
                if !ix.contains_key(name) {
                    return Err(bad(CMD, format!("no swatch \"{name}\"")));
                }
                want.insert(name.to_string());
            }
        }
        for g in &mut groups {
            g.entries.retain(|sw| want.contains(&sw.name));
        }
        groups.retain(|g| !g.entries.is_empty());
    }
    if total(&groups) == 0 {
        return Err(bad(CMD, "no swatches to export"));
    }
    let (bytes, report) = write_swatches(&groups, format).map_err(|e| bad(CMD, e.to_string()))?;
    // What the report says was left out is not in the file.
    let left_out: usize = report
        .notes
        .iter()
        .map(|n| match n {
            SwatchNote::BookColors(c) | SwatchNote::Truncated(c) => *c,
            _ => 0,
        })
        .sum();
    let count = total(&groups).saturating_sub(left_out);
    let warnings: Vec<String> = report.notes.iter().map(|n| word_note(n, format, true)).collect();
    let mut out = json!({"format": format.extension(), "count": count, "bytes": bytes.len(), "warnings": warnings});
    match path {
        Some(path) => {
            crate::file_cmds::write_file(path, &bytes)?;
            out["path"] = json!(path);
        }
        None => out["data"] = json!(photocraft_paint::tile::b64_encode(&bytes)),
    }
    Ok(out)
}

// ------------------------------------------------------------------ drop on a layer

pub(crate) const APPLY: &str = "swatches.apply";

/// What a swatch dropped on a layer does to it (#32157, measured in the reference application).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SwatchDrop {
    /// A new Solid Color fill layer directly above it, clipped to it or, above the Background and a fully locked layer,
    /// not.
    NewFill { clipped: bool },
    /// The Solid Color fill layer takes the colour.
    Recolor,
    /// The shape is filled with the colour.
    ShapeFill,
    /// The whole type layer takes the colour.
    TypeColor,
}

impl SwatchDrop {
    /// The command that makes the same edit on its own, which the session's authorization hook is asked about.
    fn command(self) -> &'static str {
        match self {
            Self::NewFill { .. } => "layer.newFillLayer.solidColor",
            Self::Recolor => crate::solid_fill_cmds::SET,
            Self::ShapeFill => "shape.edit",
            Self::TypeColor => "type.setStyle",
        }
    }
}

/// What a drop on layer `id` does, `None` where that was not measured: a group, a smart object, an adjustment, a
/// gradient or pattern fill, an artboard, a locked shape, type or fill layer, a pixel layer in a locked group, and one
/// with only some of its own locks. Such a drop changes nothing.
fn drop_effect(doc: &photocraft_doc::Document, id: photocraft_doc::LayerId) -> Option<SwatchDrop> {
    use photocraft_doc::{Fill, LayerContent};
    let locks = doc.effective_locks(id);
    let locked = locks.all || locks.pixels;
    // A new fill layer would go into the group around the layer; into a group with any lock that was not measured.
    let in_locked_group = doc.path_of(id).is_some_and(|path| {
        let around = if path.len() > 1 { doc.locks_at(&path[..path.len() - 1]) } else { photocraft_doc::Locks::default() };
        around.all || around.pixels || around.position || around.transparency || around.artboard
    });
    // Nor was a pixel layer with some of its own locks (the Background's are its traits, and it was measured).
    let partly_locked = !locks.all && !doc.is_background(id) && (locks.pixels || locks.position || locks.transparency);
    match &doc.layer(id)?.content {
        LayerContent::Raster(_) if in_locked_group || partly_locked => None,
        LayerContent::Raster(_) => Some(SwatchDrop::NewFill { clipped: !doc.is_background(id) && !locks.all }),
        // A fill layer has no pixels for Lock Image Pixels to hold, as for its colour in Properties (#27159).
        LayerContent::Fill(Fill::Solid(_)) if !locks.all => Some(SwatchDrop::Recolor),
        LayerContent::Shape(_) if !locked => Some(SwatchDrop::ShapeFill),
        LayerContent::Text(_) if !locked => Some(SwatchDrop::TypeColor),
        _ => None,
    }
}

/// The document pixel `at` names.
fn drop_point(at: &Value) -> Result<(i32, i32)> {
    let pixel = |coord: &Value| coord.as_i64().and_then(|n| i32::try_from(n).ok());
    match at.as_array().map(Vec::as_slice) {
        Some([x, y]) => pixel(x).zip(pixel(y)),
        _ => None,
    }
    .ok_or_else(|| bad(APPLY, "`at` must be [x, y] in whole document pixels"))
}

/// A drop `swatches.apply` makes: on which layer, what it does there, and the swatch's name and colour.
struct SwatchApply {
    layer: photocraft_doc::LayerId,
    effect: SwatchDrop,
    name: String,
    color: SwatchColor,
}

/// The drop `swatches.apply` with `p` makes; where it changes nothing, why: a point outside the canvas or on no layer,
/// a layer whose drop was not measured, a swatch with no colour, or a drop with a selection, in Quick Mask or with a
/// mask or channel targeted (not measured either).
/// Bad params are errors even then.
fn resolve_apply(s: &Session, p: &Value) -> Result<std::result::Result<SwatchApply, &'static str>> {
    // A `group` that is not a name is a bad param, not an absent one.
    name_param(p, "group", APPLY)?;
    let (gi, ii) = locate(s, p, APPLY)?;
    let st = s.active().ok_or(crate::EngineError::NoDocument)?;
    let doc = &st.doc;
    let given = |key: &str| p.get(key).filter(|v| !v.is_null());
    let target = match (given("layer"), given("at")) {
        (Some(_), Some(_)) => return Err(bad(APPLY, "give either `layer` or `at`, not both")),
        (None, Some(at)) => {
            let (x, y) = drop_point(at)?;
            if doc.bounds().contains(x, y) { crate::presets::gradients::drop_target(doc, x, y) } else { None }
        }
        // A layer by id or name (a recorded row drop names its layer by name), else the active layer.
        // With no layer active and none named, no layer takes the drop.
        (None, None) if st.active_layer.is_none() => None,
        _ => {
            let id = crate::commands::layer_param(s, p)?;
            doc.layer(id).ok_or(crate::EngineError::NoLayer(id))?;
            Some(id)
        }
    };
    let Some(sw) = s.presets().swatches.get(gi).and_then(|g| g.entries.get(ii)) else { return Ok(Err("no such swatch")) };
    let Some(&color) = sw.color() else { return Ok(Err("the swatch has no colour")) };
    if let Some(reason) = drop_blocked(doc, &st.channel_view) {
        return Ok(Err(reason));
    }
    let Some(id) = target else { return Ok(Err("no layer under the point")) };
    let Some(effect) = drop_effect(doc, id) else { return Ok(Err("this layer does not take a swatch (its kind or its locks)")) };
    Ok(Ok(SwatchApply { layer: id, effect, name: sw.name.clone(), color }))
}

/// Why no swatch drop changes anything in `doc` with `view`, if so: a drop with a selection (a floating piece has one
/// too), in Quick Mask or with a mask or one channel targeted was not measured. Multichannel's every-ink target counts
/// as the composite.
fn drop_blocked(doc: &photocraft_doc::Document, view: &crate::channel_cmds::ChannelView) -> Option<&'static str> {
    use crate::channel_cmds::ChannelTarget;
    if doc.selection.is_some() {
        return Some("a selection is active");
    }
    let composite = view.target == ChannelTarget::Composite || (view.all_inks && matches!(view.target, ChannelTarget::Alpha(_)));
    // An alpha channel targeted with the composite, or a layer mask shown on its own, is a channel view too.
    let channel = !composite || view.joint_alpha.is_some() || view.layer_mask.is_some();
    (doc.quick_mask.is_some() || channel).then_some("Quick Mask, a mask or a channel is targeted")
}

/// Whether a colour swatch dropped on layer `id` of `doc` (shown with `view`) changes it: what a row of the Layers panel
/// takes, as `swatches.apply` with that layer would do something.
pub fn layer_takes_swatch(doc: &photocraft_doc::Document, view: &crate::channel_cmds::ChannelView, id: photocraft_doc::LayerId) -> bool {
    drop_blocked(doc, view).is_none() && drop_effect(doc, id).is_some()
}

/// Whether `swatches.apply` with `p` leaves the document alone (or is refused): a floating selection then stays
/// floating.
pub(crate) fn drop_does_nothing(s: &Session, id: &str, p: &Value) -> bool {
    id == APPLY && !matches!(resolve_apply(s, p), Ok(Ok(_)))
}

/// The colour `color` (`rgb` in the RGB working space) as a document in `mode` holds it, with `alpha`: a CMYK swatch
/// keeps its inks in a CMYK document, as `layer.newFillLayer.solidColor` keeps a colour picked in CMYK, and a Gray or
/// Lab swatch its values in a Grayscale or Lab document, instead of a round trip through RGB.
fn doc_color(color: SwatchColor, rgb: [f32; 3], mode: photocraft_color::ColorMode, alpha: f32) -> photocraft_color::Color {
    use photocraft_color::{Color, ColorMode};
    if mode == ColorMode::Cmyk
        && let Some(c) = swatch_inks(color)
    {
        return Color { mode, c, alpha };
    }
    match (color, mode) {
        // A Gray swatch is black ink; a Grayscale document holds the level, white 1.
        (SwatchColor::Gray(k), ColorMode::Grayscale) if k.is_finite() => Color { mode, c: [1.0 - k.clamp(0.0, 1.0), 0.0, 0.0, 0.0], alpha },
        // As `Color::in_mode` encodes Lab.
        (SwatchColor::Lab([l, a, b]), ColorMode::Lab) if [l, a, b].iter().all(|v| v.is_finite()) => {
            Color { mode, c: [(l / 100.0).clamp(0.0, 1.0), ((a + 128.0) / 255.0).clamp(0.0, 1.0), ((b + 128.0) / 255.0).clamp(0.0, 1.0), 0.0], alpha }
        }
        _ => Color::rgba(rgb[0], rgb[1], rgb[2], alpha).in_mode(mode),
    }
}

/// Refuses a new fill layer in a Bitmap or Indexed Color document, as Layer › New Fill Layer › Solid Color does.
fn refuse_new_fill(s: &Session) -> Result<()> {
    let mode = s.active().ok_or(crate::EngineError::NoDocument)?.doc.mode;
    if matches!(mode, photocraft_color::ColorMode::Bitmap | photocraft_color::ColorMode::Indexed) {
        return Err(crate::EngineError::Disabled(APPLY.into(), "a new fill layer is not available in Bitmap or Indexed Color mode".into()));
    }
    Ok(())
}

/// Whether drop `d` gives a Solid Color fill layer or a shape the colour it already has, which is no edit (as the
/// Solid Color set command makes none): the opacity is kept, so it is compared at the same alpha.
fn gives_same_color(s: &Session, d: &SwatchApply, rgb: [f32; 3]) -> bool {
    use photocraft_doc::{Fill, LayerContent};
    let Some(st) = s.active() else { return false };
    let old = match (d.effect, st.doc.layer(d.layer).map(|l| &l.content)) {
        (SwatchDrop::Recolor, Some(LayerContent::Fill(Fill::Solid(old)))) => old,
        (SwatchDrop::ShapeFill, Some(LayerContent::Shape(shape))) => match &shape.fill {
            Some(Fill::Solid(old)) => old,
            _ => return false,
        },
        _ => return false,
    };
    doc_color(d.color, rgb, st.doc.mode, old.alpha) == *old
}

/// Makes the edit of drop `d` as one History state with the measured name; gives the layer it leaves active.
fn apply_drop(s: &mut Session, d: &SwatchApply, rgb: [f32; 3]) -> Result<photocraft_doc::LayerId> {
    use photocraft_doc::{Fill, Layer, LayerContent};
    let (id, color) = (d.layer, d.color);
    match d.effect {
        SwatchDrop::NewFill { clipped } => {
            refuse_new_fill(s)?;
            let default_mask = crate::commands::layer_panel_option(s, "useDefaultMasksOnFillLayers", true);
            s.edit("New Color Fill Layer", |doc, active| {
                let fill = Fill::Solid(doc_color(color, rgb, doc.mode, 1.0));
                let mut layer = Layer::new(doc.next_numbered_layer_name("Color Fill"), LayerContent::Fill(fill));
                // There is no selection here, so the mask is the default one of a new fill layer, as from the menu.
                crate::commands::mask_new_layer(doc, &mut layer, &json!({}), APPLY, default_mask)?;
                layer.clipped = clipped;
                let anchor = if clipped { id } else { crate::presets::gradients::unclipped_drop_anchor(doc, id, &layer) };
                let new = crate::layer_place::insert_new(doc, Some(anchor), layer, crate::layer_place::Place::Above);
                if let Some(layer) = doc.layer_mut(new) {
                    layer.clipped = clipped;
                }
                *active = Some(new);
                Ok(new)
            })
        }
        SwatchDrop::Recolor => s.edit("Modify Color Fill Layer", |doc, active| {
            let mode = doc.mode;
            let layer = doc.layer_mut(id).ok_or(crate::EngineError::NoLayer(id))?;
            let LayerContent::Fill(Fill::Solid(old)) = layer.content else { return Err(bad(APPLY, "the layer is not a Solid Color fill layer")) };
            // The fill keeps its opacity, as a colour picked in its Properties does.
            layer.content = LayerContent::Fill(Fill::Solid(doc_color(color, rgb, mode, old.alpha)));
            *active = Some(id);
            Ok(id)
        }),
        SwatchDrop::ShapeFill => s.edit("Set Shape Layer Fill", |doc, active| {
            let Some(LayerContent::Shape(mut shape)) = doc.layer(id).map(|l| l.content.clone()) else { return Err(crate::EngineError::NoLayer(id)) };
            let alpha = match &shape.fill {
                Some(Fill::Solid(old)) => old.alpha,
                _ => 1.0,
            };
            shape.fill = Some(Fill::Solid(doc_color(color, rgb, doc.mode, alpha)));
            crate::vector_cmds::refresh_shape(doc, &mut shape);
            doc.layer_mut(id).ok_or(crate::EngineError::NoLayer(id))?.content = LayerContent::Shape(shape);
            *active = Some(id);
            Ok(id)
        }),
        SwatchDrop::TypeColor => {
            // The type command's own History state, "Set Character Style".
            crate::presets::call(s, "type.setStyle", json!({"layer": id.0, "color": hex(rgb)}))?;
            Ok(id)
        }
    }
}

fn apply(s: &mut Session, p: &Value) -> Result<Value> {
    let d = match resolve_apply(s, p)? {
        Ok(d) => d,
        Err(reason) => return Ok(json!({"layer": null, "reason": reason})),
    };
    // A new fill layer is refused in Bitmap and Indexed Color documents, before the hook is asked about an edit that
    // cannot happen.
    if matches!(d.effect, SwatchDrop::NewFill { .. }) {
        refuse_new_fill(s)?;
    }
    let rgb = SwatchConv::new(s).rgb(&d.color);
    // The colour the layer already has makes no edit, no History state and no question to the hook; the layer still
    // becomes the active one and the colour the foreground colour.
    if gives_same_color(s, &d, rgb) {
        s.select_layer(d.layer)?;
        pick(s, 0, d.color);
        return Ok(json!({"layer": d.layer.0, "swatch": d.name, "hex": hex(rgb)}));
    }
    // The drop answers to the session's authorization hook like the command that makes the same edit; the type drop
    // runs that command, which asks the hook itself.
    if d.effect != SwatchDrop::TypeColor
        && let Some(gate) = s.authorize
    {
        gate(d.effect.command(), &json!({"layer": d.layer.0, "color": hex(rgb)}))?;
    }
    let before = s.active().ok_or(crate::EngineError::NoDocument)?.doc.clone();
    let layer = apply_drop(s, &d, rgb)?;
    // The target becomes the only selected layer, as a click on its row makes it.
    s.select_layer(layer)?;
    // The History state the drop recorded targets that layer, so Redo makes it the only selected one again, not the
    // layers that were selected with it. A drop that made no edit recorded no state, and leaves History alone.
    let st = s.active_mut().ok_or(crate::EngineError::NoDocument)?;
    if !std::sync::Arc::ptr_eq(&st.doc, &before) {
        st.history.set_current_layers(st.layer_target());
    }
    // The dropped colour becomes the foreground colour.
    pick(s, 0, d.color);
    Ok(json!({"layer": layer.0, "swatch": d.name, "hex": hex(rgb)}))
}

/// Swatches panel command specs.
pub fn specs() -> Vec<CommandSpec> {
    const COLOR: &str = r##""#rrggbb"|{"model":"rgb|hsb|cmyk|lab|gray","values":[rgb 0..255 | hue°,s%,b% | c%,m%,y%,k% | L,a,b | k%]}"##;
    let leak = |s: String| -> &'static str { Box::leak(s.into_boxed_str()) };
    let target = r##""swatch":name (or "index":n across all groups),"group":name? (narrows the name lookup)"##;
    vec![
        CommandSpec {
            id: "swatches.list",
            label: "Swatches",
            menu: &[],
            shortcut: None,
            params: r##"{} → {groups:[{name,swatches:[{name,model,values,hex,kind?}]}],count}. values are in Color Picker units; hex is the colour in the RGB working space."##,
            enabled: always,
            run: list,
            journal: false,
        },
        CommandSpec {
            id: "swatches.add",
            label: "New Swatch…",
            menu: &[],
            shortcut: None,
            params: leak(format!(
                r##"{{"color":{COLOR}?=foreground,"name":str?="Color Swatch N","group":name?=first (created when missing),"index":n?=end,"kind":"process|global|spot"="process"}} → {{name,group,index}}"##
            )),
            enabled: always,
            run: add,
            journal: true,
        },
        CommandSpec {
            id: "swatches.delete",
            label: "Delete Swatch",
            menu: &[],
            shortcut: None,
            params: r##"{"swatch":name|[names]? or "index":n? (across all groups),"group":name? (narrows the name lookup)} → {deleted:[names]}"##,
            enabled: has_swatches,
            run: delete,
            journal: true,
        },
        CommandSpec {
            id: "swatches.rename",
            label: "Rename Swatch…",
            menu: &[],
            shortcut: None,
            params: leak(format!(r##"{{{target},"name":str}} → {{name}}"##)),
            enabled: has_swatches,
            run: rename,
            journal: true,
        },
        CommandSpec {
            id: "swatches.move",
            label: "Move Swatch",
            menu: &[],
            shortcut: None,
            params: leak(format!(r##"{{{target},"to":group?=its own group,"position":n?=end}} → {{group,position}}"##)),
            enabled: has_swatches,
            run: move_swatch,
            journal: true,
        },
        CommandSpec {
            id: "swatches.moveGroup",
            label: "Move Swatch Group",
            menu: &[],
            shortcut: None,
            params: r##"{"group":name,"to":n (index among the groups, clamped to the list)} → {group,position}"##,
            enabled: has_groups,
            run: move_group,
            journal: true,
        },
        CommandSpec {
            id: "swatches.newGroup",
            label: "New Swatch Group…",
            menu: &[],
            shortcut: None,
            params: r##"{"name":str="Group" (made unique),"swatches":[names]? (moved into the new group)} → {group,moved}"##,
            enabled: always,
            run: new_group,
            journal: true,
        },
        CommandSpec {
            id: "swatches.renameGroup",
            label: "Rename Swatch Group…",
            menu: &[],
            shortcut: None,
            params: r##"{"group":name,"name":str} → {group}"##,
            enabled: has_groups,
            run: rename_group,
            journal: true,
        },
        CommandSpec {
            id: "swatches.deleteGroup",
            label: "Delete Swatch Group",
            menu: &[],
            shortcut: None,
            params: r##"{"group":name,"keepSwatches":bool=false (move its swatches into the group above)} → {group,deleted|kept}"##,
            enabled: has_groups,
            run: delete_group,
            journal: true,
        },
        CommandSpec {
            id: "swatches.use",
            label: "Use Swatch",
            menu: &[],
            shortcut: None,
            params: r##"{"swatch":name? or "index":n? (across all groups),"group":name? (narrows the name lookup),"target":"foreground|background"="foreground"} → {swatch,target,hex}. CMYK, Lab and gray swatches are converted to the RGB working space with colour management."##,
            enabled: has_swatches,
            run: use_swatch,
            journal: true,
        },
        CommandSpec {
            id: APPLY,
            label: "Apply Swatch",
            menu: &[],
            shortcut: None,
            params: r##"{"swatch":name? or "index":n? (across all groups),"group":name? (narrows the name lookup),"at":[x,y]? (a document pixel: the layer under it, as a swatch dropped on the canvas) or "layer":id|name? (that layer, as a swatch dropped on its row in the Layers panel; with neither, the active layer)} → {layer,swatch,hex}. As in the reference application: a pixel layer gets a new Solid Color fill layer "Color Fill N" right above it, clipped to it (not above the Background or a fully locked layer; above the Background it goes below the other layers); a Solid Color fill layer, a shape's fill and a type layer's text take the colour. The edit is one History state; that layer becomes active and the colour also becomes the foreground colour. {layer:null,reason} and no change outside the canvas, on no layer or another kind of layer, on a locked shape, type or fill layer, a pixel layer in a locked group or with some of its own locks, with no layer active and none named, with a selection, in Quick Mask or with a mask or channel targeted, or for a swatch without a colour. An error where a new fill layer would be made in Bitmap or Indexed Color mode."##,
            enabled: can_apply,
            run: apply,
            journal: true,
        },
        CommandSpec {
            id: "swatches.reset",
            label: "Reset Swatches",
            menu: &[],
            shortcut: None,
            params: r##"{"append":bool=false (add the defaults instead of replacing the library)} → {groups,count}"##,
            enabled: always,
            run: reset,
            journal: true,
        },
        CommandSpec {
            id: "swatches.import",
            label: "Import Swatches…",
            menu: &[],
            shortcut: None,
            params: r##"{"path":".aco, .act, .ase or .gpl file"?,"data":base64 bytes?,"format":"aco|act|ase|gpl"? (detected; an .act by its .act path or its 768/772-byte length),"mode":"append|replace"="append","group":str?=file name (the group for ungrouped colours)} → {format,mode,groups,count,warnings}"##,
            enabled: always,
            run: import,
            journal: true,
        },
        CommandSpec {
            id: "swatches.export",
            label: "Export Swatches…",
            menu: &[],
            shortcut: None,
            params: r##"{"format":"aco|act|ase|gpl|css"?=from path, else aco,"path":file? (else the bytes come back as base64 `data`),"group":name? (only that group),"swatches":[names]? (only these)} → {format,count,bytes,warnings,path|data}"##,
            enabled: has_swatches,
            run: export,
            journal: true,
        },
    ]
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod drop_target_tests;

#[cfg(test)]
mod act_save_format_tests;

#[cfg(test)]
mod act_zero_count_tests;

#[cfg(test)]
mod color_table_load_formats_tests;
