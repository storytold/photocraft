//! Organising brush presets (the Brushes panel's drag and drop and context menus): rename, move a
//! preset within or between groups and folders, move, rename and delete whole groups and folders.
//!
//! Groups are the panel's top-level folders ([`BrushPreset::group`]); a group can hold nested
//! folders ([`BrushPreset::folder`], a path inside the group, e.g. the folders of an imported
//! `.abr` file). The group commands take an optional `folder` path to act on a nested folder
//! instead of the whole group, and `moveGroup` can move a group or folder `into` another folder
//! or group, or out to the top level (dragging a folder onto a folder in Photoshop's panel). A
//! folder exists while a preset is in it (or below it).
//!
//! The library order is the panel order: groups appear in order of their first preset, and a
//! group's folders and presets in order of their first preset too. Every
//! change syncs to the preset store ([`crate::preset_store`]), whose index keeps the group order
//! and the order of every preset, built-ins included. A built-in that is renamed or moved to
//! another group becomes the user's preset (built-ins are regenerated with their own group).

use crate::preset_store::PresetStoreExt;
use photocraft_paint::BrushPreset;
use serde_json::{Value, json};

use crate::commands::CommandSpec;
use crate::{EngineError, Result, Session};

fn bad(cmd: &str, msg: impl Into<String>) -> EngineError {
    EngineError::BadParams { cmd: cmd.into(), msg: msg.into() }
}
fn always(_: &Session) -> std::result::Result<(), String> {
    Ok(())
}

/// Longest preset or group name accepted.
pub const MAX_NAME: usize = 255;
/// Deepest folder path accepted inside a group (matches the `.abr` reader's limit).
pub const MAX_FOLDER_DEPTH: usize = craft_psd::abr::MAX_FOLDER_DEPTH;

fn text(p: &Value, k: &str, cmd: &str) -> Result<String> {
    let v = p.get(k).and_then(Value::as_str).map(str::trim).filter(|n| !n.is_empty()).ok_or_else(|| bad(cmd, format!("missing `{k}`")))?;
    if v.chars().count() > MAX_NAME {
        return Err(bad(cmd, format!("`{k}` is longer than {MAX_NAME} characters")));
    }
    Ok(v.to_string())
}

/// A group name param: may be empty (the ungrouped presets), never absurdly long.
fn group_param(p: &Value, k: &str, cmd: &str) -> Result<Option<String>> {
    match p.get(k) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(g)) if g.chars().count() <= MAX_NAME => Ok(Some(g.trim().to_string())),
        Some(_) => Err(bad(cmd, format!("`{k}` must be a group name (string, at most {MAX_NAME} characters)"))),
    }
}

/// A folder path param (`["Outer", "Inner"]`, inside the group): `None` when absent or null.
fn folder_param(p: &Value, cmd: &str) -> Result<Option<Vec<String>>> {
    let err = || bad(cmd, format!("`folder` must be a list of at most {MAX_FOLDER_DEPTH} folder names (non-empty strings of at most {MAX_NAME} characters)"));
    match p.get("folder") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Array(a)) if a.len() <= MAX_FOLDER_DEPTH => a
            .iter()
            .map(|v| v.as_str().map(str::trim).filter(|n| !n.is_empty() && n.chars().count() <= MAX_NAME).map(str::to_string).ok_or_else(err))
            .collect::<Result<Vec<_>>>()
            .map(Some),
        Some(_) => Err(err()),
    }
}

/// Is `x` in folder `f` of group `g`, directly or below it?
fn in_folder(x: &BrushPreset, g: &str, f: &[String]) -> bool {
    x.group == g && x.folder.starts_with(f)
}

/// The subfolders directly inside folder `parent` of group `g`, in panel order.
pub fn subfolder_order(presets: &[BrushPreset], g: &str, parent: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for x in presets.iter().filter(|x| in_folder(x, g, parent)) {
        if let Some(n) = x.folder.get(parent.len())
            && !out.contains(n)
        {
            out.push(n.clone());
        }
    }
    out
}

fn index_of(presets: &[BrushPreset], name: &str) -> Option<usize> {
    nth_index(presets, name, 0)
}

/// Where the `nth` preset called `name` (ignoring ASCII case) is in the library: presets may share a name, and
/// `nth` counts the earlier ones.
pub fn nth_index(presets: &[BrushPreset], name: &str, nth: usize) -> Option<usize> {
    presets.iter().enumerate().filter(|(_, x)| x.name.eq_ignore_ascii_case(name)).nth(nth).map(|(i, _)| i)
}

/// How many presets before preset `i` share its name: the `nth` that [`nth_index`] finds it by.
pub fn occurrence_of(presets: &[BrushPreset], i: usize) -> usize {
    presets.get(i).map_or(0, |p| presets[..i].iter().filter(|x| x.name.eq_ignore_ascii_case(&p.name)).count())
}

/// The param `k` telling which of the presets sharing a name is meant; 0, the first, when absent.
pub fn occurrence_param(p: &Value, k: &str, cmd: &str) -> Result<usize> {
    match p.get(k) {
        None | Some(Value::Null) => Ok(0),
        Some(v) => v.as_u64().and_then(|n| usize::try_from(n).ok()).ok_or_else(|| bad(cmd, format!("`{k}` must be a whole number"))),
    }
}

/// The name `given` addresses a preset by: as given when a preset has it, because a preset's name may start or end
/// with a space (an imported or typed one, #28232); any other is trimmed.
fn stored_name<'a>(presets: &[BrushPreset], given: &'a str) -> &'a str {
    if index_of(presets, given).is_some() { given } else { given.trim() }
}

/// The preset the name param `k` and the occurrence param `nth_key` address.
pub fn addressed(s: &Session, p: &Value, k: &str, nth_key: &str, cmd: &str) -> Result<usize> {
    let missing = || bad(cmd, format!("missing `{k}`"));
    let given = p.get(k).and_then(Value::as_str).ok_or_else(missing)?;
    let name = stored_name(&s.tools.presets, given);
    if name.is_empty() {
        return Err(missing());
    }
    let nth = occurrence_param(p, nth_key, cmd)?;
    nth_index(&s.tools.presets, name, nth).ok_or_else(|| {
        bad(cmd, if nth == 0 { format!("no brush preset named `{name}`") } else { format!("no brush preset named `{name}` at {nth_key} {nth}") })
    })
}

/// The tip source of each preset in `refs` (a name and occurrence), which stays with the preset while the library is
/// edited; `None` for a name only one preset has, which finds it by itself.
fn shared_sources(s: &mut Session, refs: &[(String, usize)]) -> Vec<Option<u64>> {
    // The library is indexed once, so many followed presets cost one pass over it each, not one scan per preset.
    let names = NameIndex::new(&s.tools.presets);
    if !refs.iter().any(|(name, _)| names.nth(name, 1).is_some()) {
        return vec![None; refs.len()];
    }
    // Making the library unique keeps its order, so the indices still hold.
    let lib = std::sync::Arc::make_mut(&mut *s.tools.presets);
    refs.iter()
        .map(|(name, nth)| {
            names.nth(name, 1)?;
            lib.get(names.nth(name, *nth)?).map(|p| p.brush.tip.source())
        })
        .collect()
}

/// Where the presets of each name (ignoring ASCII case) are in the library, in order: [`nth_index`] for many lookups.
struct NameIndex(std::collections::HashMap<String, Vec<usize>>);

impl NameIndex {
    fn new(presets: &[BrushPreset]) -> Self {
        let mut at: std::collections::HashMap<String, Vec<usize>> = std::collections::HashMap::new();
        for (i, p) in presets.iter().enumerate() {
            at.entry(p.name.to_ascii_lowercase()).or_default().push(i);
        }
        Self(at)
    }

    /// Where the `nth` preset called `name` is, as [`nth_index`] finds it.
    fn nth(&self, name: &str, nth: usize) -> Option<usize> {
        self.0.get(&name.to_ascii_lowercase())?.get(nth).copied()
    }
}

/// Where the presets with each tip source are in the library, with each one's name and occurrence: [`Self::find`] for
/// many lookups.
struct SourceIndex<'a> {
    presets: &'a [BrushPreset],
    at: std::collections::HashMap<u64, usize>,
    occurrence: Vec<usize>,
}

impl<'a> SourceIndex<'a> {
    fn new(presets: &'a [BrushPreset]) -> Self {
        let mut at = std::collections::HashMap::new();
        let mut seen: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
        let mut occurrence = Vec::with_capacity(presets.len());
        for (i, p) in presets.iter().enumerate() {
            at.entry(p.brush.tip.source()).or_insert(i);
            let count = seen.entry(p.name.to_ascii_lowercase()).or_default();
            occurrence.push(*count);
            *count += 1;
        }
        Self { presets, at, occurrence }
    }

    /// The name and occurrence of the preset whose tip has `source`.
    fn find(&self, source: u64) -> Option<(String, usize)> {
        let i = *self.at.get(&source)?;
        Some((self.presets[i].name.clone(), self.occurrence[i]))
    }
}

/// Has the shell follow each preset whose lower-case name is in `names` through the preset store's merge, not only the
/// ones it noted: the names the store adds or removes. A view may hold a preset's name and occurrence as its selection
/// (the Brushes panel's), and the merge puts the stored presets before the session's own, so a key that nobody followed
/// would name a stored namesake afterwards. The other presets keep their keys. Following them would make
/// [`noted_sources`] copy the built-in list that sessions share.
pub(crate) fn follow_named(s: &mut Session, names: &std::collections::HashSet<String>) {
    if names.is_empty() {
        return;
    }
    let mut followed: std::collections::HashSet<(String, usize)> =
        s.tools.followed_presets.iter().map(|f| (f.noted.0.to_ascii_lowercase(), f.noted.1)).collect();
    let new: Vec<_> = listed_presets(&s.tools.presets)
        .into_iter()
        .filter(|(name, nth)| {
            let name = name.to_ascii_lowercase();
            names.contains(&name) && followed.insert((name, *nth))
        })
        .collect();
    s.tools.followed_presets.extend(new.into_iter().map(|noted| crate::FollowedPreset { now: Some(noted.clone()), noted }));
}

/// The tip sources of the presets set aside for the other tools, then of the ones the shell follows; `None` for one
/// not in the library. [`follow_noted`] finds them again after the preset store's library joined this one.
pub(crate) fn noted_sources(s: &mut Session) -> Vec<Option<u64>> {
    let tools = &s.tools;
    let noted: Vec<Option<(String, usize)>> =
        tools.tool_presets.iter().map(|(_, name, nth)| Some((name.clone(), *nth))).chain(tools.followed_presets.iter().map(|f| f.now.clone())).collect();
    if noted.is_empty() {
        return Vec::new();
    }
    // Cloning the library gives the tips fresh sources, so it is made unique first.
    let lib = std::sync::Arc::make_mut(&mut *s.tools.presets);
    let names = NameIndex::new(lib);
    noted.into_iter().map(|n| n.and_then(|(name, nth)| names.nth(&name, nth)).map(|i| lib[i].brush.tip.source())).collect()
}

/// Point what [`noted_sources`] looked up at where those presets are now, and forget the ones that are gone.
pub(crate) fn follow_noted(s: &mut Session, sources: Vec<Option<u64>>) {
    let located = SourceIndex::new(&s.tools.presets);
    let mut sources = sources.into_iter();
    s.tools.tool_presets.retain_mut(|(_, name, nth)| {
        let Some(source) = sources.next().flatten() else { return true };
        let Some(now) = located.find(source) else { return false };
        (*name, *nth) = now;
        true
    });
    for (followed, source) in s.tools.followed_presets.iter_mut().zip(sources) {
        if let Some(source) = source {
            followed.now = located.find(source);
        }
    }
}

/// A library edit can move, rename, or remove one of several equal names. Each tip's
/// tracked source survives these operations. Capture it after making the library unique
/// because cloning the library gives the cloned tips fresh sources.
///
/// The presets set aside for the other tools ([`crate::ToolState::tool_presets`]) and the ones the shell follows
/// ([`crate::ToolState::followed_presets`]) follow the same way.
pub fn preserve_selection<T>(s: &mut Session, edit: impl FnOnce(&mut Session) -> T) -> T {
    follow_shared_names(s);
    let mut refs: Vec<(String, usize)> = s.tools.tool_presets.iter().map(|(_, name, nth)| (name.clone(), *nth)).collect();
    let tools: Vec<String> = s.tools.tool_presets.iter().map(|(tool, ..)| tool.clone()).collect();
    // The edit can forget a followed preset or add one at the end, so each source keeps its place in the list.
    let places: Vec<usize> = s.tools.followed_presets.iter().enumerate().filter(|(_, f)| f.now.is_some()).map(|(at, _)| at).collect();
    refs.extend(s.tools.followed_presets.iter().filter_map(|f| f.now.clone()));
    let listed = listed_presets(&s.tools.presets);
    let tracked: std::collections::HashSet<(String, usize)> =
        s.tools.followed_presets.iter().filter_map(|f| f.now.as_ref()).map(|(name, nth)| (name.to_ascii_lowercase(), *nth)).collect();
    let sources = shared_sources(s, &refs);
    let result = preserve_current(s, edit);
    let (tool_sources, followed_sources) = sources.split_at(tools.len());
    let located = SourceIndex::new(&s.tools.presets);
    s.tools.tool_presets.retain_mut(|(tool, name, nth)| {
        let Some(source) = tools.iter().zip(tool_sources).find(|(t, _)| *t == tool).and_then(|(_, source)| *source) else { return true };
        let Some(now) = located.find(source) else { return false };
        (*name, *nth) = now;
        true
    });
    for (at, source) in places.into_iter().zip(followed_sources) {
        if let Some((followed, source)) = s.tools.followed_presets.get_mut(at).zip(*source) {
            followed.now = located.find(source);
        }
    }
    forget_unfollowed_removals(s, listed, &tracked);
    result
}

/// Has the shell follow every preset that shares its name with another before an edit. A command that adds a namesake
/// (Define Brush Preset, an import) can run before the shell has read the list again, and an edit then moves the
/// occurrences of the presets with that name: a view's selection of the first of them, which nobody followed, would
/// name the new one afterwards. A name only one preset has needs no following here (`follow_rename` and
/// `forget_unfollowed_removals` cover it), so a library without shared names stays untouched.
fn follow_shared_names(s: &mut Session) {
    let mut count: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for p in s.tools.presets.iter() {
        *count.entry(p.name.to_ascii_lowercase()).or_default() += 1;
    }
    count.retain(|_, n| *n > 1);
    if count.is_empty() {
        return;
    }
    let names: std::collections::HashSet<String> = count.into_keys().collect();
    follow_named(s, &names);
}

/// Every preset of the library by its name and which of that name it is, in library order.
fn listed_presets(presets: &[BrushPreset]) -> Vec<(String, usize)> {
    let mut seen: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    presets
        .iter()
        .map(|p| {
            let count = seen.entry(p.name.to_ascii_lowercase()).or_default();
            *count += 1;
            (p.name.clone(), *count - 1)
        })
        .collect()
}

/// After an edit: a preset whose name no preset has any more, and that the shell did not follow, is reported gone, so
/// that a view's selection of it ends. A preset created later under the same name is another preset, which the
/// selection must not pass to. `listed` is the library before the edit ([`listed_presets`]); `tracked` the presets the
/// shell followed then, by lower-case name and occurrence.
fn forget_unfollowed_removals(s: &mut Session, listed: Vec<(String, usize)>, tracked: &std::collections::HashSet<(String, usize)>) {
    let still: std::collections::HashSet<String> = s.tools.presets.iter().map(|p| p.name.to_ascii_lowercase()).collect();
    // A rename gave the preset an entry of its own.
    let noted: std::collections::HashSet<(String, usize)> = s.tools.followed_presets.iter().map(|f| (f.noted.0.to_ascii_lowercase(), f.noted.1)).collect();
    for (name, nth) in listed {
        let key = (name.to_ascii_lowercase(), nth);
        if still.contains(&key.0) || tracked.contains(&key) || noted.contains(&key) {
            continue;
        }
        s.tools.followed_presets.push(crate::FollowedPreset { noted: (name, nth), now: None });
    }
}

fn preserve_current<T>(s: &mut Session, edit: impl FnOnce(&mut Session) -> T) -> T {
    // A restored selection belongs to the disk library. Edits can only affect the
    // currently loaded rows, even if a factory row happens to have its name.
    if s.tools.pending_preset_entry.is_some() {
        let saved_name = s.tools.current_preset.take();
        let result = edit(s);
        s.tools.current_preset = saved_name;
        return result;
    }
    let Some(name) = s.tools.current_preset.as_deref() else { return edit(s) };
    if s.tools.presets.iter().filter(|p| p.name.eq_ignore_ascii_case(name)).nth(1).is_none() {
        return edit(s);
    }
    let occurrence = s.tools.current_preset_occurrence;
    let saved_entry = s.tools.remembered_preset_entry();
    let source =
        std::sync::Arc::make_mut(&mut *s.tools.presets).iter().filter(|p| p.name.eq_ignore_ascii_case(name)).nth(occurrence).map(|p| p.brush.tip.source());
    let result = edit(s);
    let picked = source.and_then(|id| s.tools.presets.iter().position(|p| p.brush.tip.source() == id));
    let (name, occurrence) = picked.map_or((None, 0), |i| {
        let name = &s.tools.presets[i].name;
        (Some(name.clone()), s.tools.presets[..i].iter().filter(|p| p.name.eq_ignore_ascii_case(name)).count())
    });
    if s.tools.current_preset != name || s.tools.current_preset_occurrence != occurrence {
        s.tools.current_preset = name;
        s.tools.current_preset_occurrence = occurrence;
        s.tools.brush_changed();
    } else if saved_entry != s.tools.remembered_preset_entry() {
        s.tools.brush_changed();
    }
    result
}

/// Groups in panel order (first appearance).
pub fn group_order(presets: &[BrushPreset]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for p in presets {
        if !out.contains(&p.group) {
            out.push(p.group.clone());
        }
    }
    out
}

fn position_in_group(presets: &[BrushPreset], i: usize) -> usize {
    presets.get(i).map_or(0, |pr| presets[..i].iter().filter(|x| x.group == pr.group).count())
}

fn rename(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "brush.presets.rename";
    let i = addressed(s, p, "name", "occurrence", cmd)?;
    let new = text(p, "newName", cmd)?;
    preserve_selection(s, |s| rename_at(s, i, &new, cmd))?;
    Ok(json!({ "name": new }))
}

/// Rename preset `i` (shared by Brush Settings and Edit › Presets › Preset Manager): refuses a
/// name another preset has (case-insensitively; a preset that already shares its name may change the case), makes the preset the user's and keeps the
/// current preset and the other tools' (`ToolState::tool_presets`) pointing at it.
pub(crate) fn rename_at(s: &mut Session, i: usize, new: &str, cmd: &str) -> Result<()> {
    let same_name = s.tools.presets.get(i).is_some_and(|p| p.name.eq_ignore_ascii_case(new));
    if !same_name && index_of(&s.tools.presets, new).is_some() {
        return Err(bad(cmd, format!("a brush preset named `{new}` already exists")));
    }
    let lib = std::sync::Arc::make_mut(&mut *s.tools.presets);
    let pr = lib.get(i).ok_or_else(|| bad(cmd, "no such preset"))?;
    if pr.name != new {
        let unique = nth_index(lib, &pr.name, 1).is_none();
        let pr = &mut lib[i];
        let old = std::mem::replace(&mut pr.name, new.to_string());
        pr.builtin = false;
        if unique {
            s.tools.follow_rename(&old, new);
        }
        s.tools.rename_preset_refs(&old, new);
        let prefs = s.prefs();
        if prefs.recent_brushes.contains(&old) || prefs.pinned_brushes.contains(&old) {
            s.prefs.edit(|p| p.recent_brushes.iter_mut().chain(&mut p.pinned_brushes).filter(|name| **name == old).for_each(|name| new.clone_into(name)));
        }
        s.brush_presets_changed();
    }
    Ok(())
}

fn move_preset(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "brush.presets.move";
    let i = addressed(s, p, "name", "occurrence", cmd)?;
    let before = match p.get("before") {
        None | Some(Value::Null) => None,
        Some(_) => {
            let b = addressed(s, p, "before", "beforeOccurrence", cmd)?;
            if b == i {
                return Err(bad(cmd, "`before` names the preset being moved"));
            }
            Some(b)
        }
    };
    let index = match p.get("index") {
        None | Some(Value::Null) => None,
        Some(v) => Some(v.as_u64().ok_or_else(|| bad(cmd, "`index` must be a non-negative integer"))?),
    };
    let folder = folder_param(p, cmd)?;
    let group = group_param(p, "group", cmd)?;
    let lib = std::sync::Arc::make_mut(&mut *s.tools.presets);
    let (Some(moving), before_pr) = (lib.get(i), before.and_then(|b| lib.get(b))) else {
        return Err(bad(cmd, "no such preset"));
    };
    let target = match (&group, before_pr) {
        (Some(g), _) => g.clone(),
        (None, Some(b)) => b.group.clone(),
        (None, None) => moving.group.clone(),
    };
    // The folder: as given, else `before`'s, else its own when it stays in its group.
    let target_folder = match (folder, before_pr) {
        (Some(f), _) => f,
        (None, Some(b)) => b.folder.clone(),
        (None, None) if moving.group == target => moving.folder.clone(),
        (None, None) => Vec::new(),
    };
    if let Some(b) = before_pr {
        if b.group != target {
            return Err(bad(cmd, format!("`before` is not in group `{target}`")));
        }
        if b.folder != target_folder {
            return Err(bad(cmd, "`before` is not in that folder"));
        }
    }
    // Where `before` is once the moved preset is taken out.
    let before = before.map(|b| if b > i { b - 1 } else { b });
    let mut pr = lib.remove(i);
    if pr.group != target || pr.folder != target_folder {
        pr.group = target.clone();
        pr.folder = target_folder.clone();
        // A built-in moved elsewhere is the user's now (built-ins regenerate in their own group).
        pr.builtin = false;
    }
    let members: Vec<usize> = lib.iter().enumerate().filter(|(_, x)| x.group == target).map(|(k, _)| k).collect();
    // Appended: after the folder's last preset (or the group's, for a new folder).
    let end = lib.iter().rposition(|x| in_folder(x, &target, &target_folder)).or(members.last().copied()).map_or(lib.len(), |k| k + 1);
    let pos = match (before, index) {
        (Some(b), _) => b,
        (None, Some(n)) => match members.get(n.min(usize::MAX as u64) as usize) {
            Some(&k) => k,
            None => members.last().map_or(lib.len(), |k| k + 1),
        },
        (None, None) => end,
    };
    let pos = pos.min(lib.len());
    let name = pr.name.clone();
    lib.insert(pos, pr);
    let (at, occurrence) = (position_in_group(lib, pos), occurrence_of(lib, pos));
    s.brush_presets_changed();
    let mut reply = json!({ "name": name, "group": target, "folder": target_folder, "index": at });
    if occurrence > 0 {
        reply["occurrence"] = json!(occurrence);
    }
    Ok(reply)
}

fn group_block(s: &Session, g: &str, cmd: &str) -> Result<()> {
    if s.tools.presets.iter().any(|x| x.group == g) { Ok(()) } else { Err(bad(cmd, format!("no brush preset group named `{g}`"))) }
}

/// The group and (possibly empty) folder path a group command acts on; both must exist.
fn target_folder(s: &Session, p: &Value, cmd: &str) -> Result<(String, Vec<String>)> {
    let g = group_param(p, "group", cmd)?.ok_or_else(|| bad(cmd, "missing `group`"))?;
    group_block(s, &g, cmd)?;
    let f = folder_param(p, cmd)?.unwrap_or_default();
    if !s.tools.presets.iter().any(|x| in_folder(x, &g, &f)) {
        return Err(bad(cmd, format!("no folder `{}` in brush preset group `{g}`", f.join("/"))));
    }
    Ok((g, f))
}

/// Move folder `f` (non-empty) of group `g` among its sibling folders, as a block.
fn move_folder(s: &mut Session, p: &Value, g: String, f: Vec<String>, cmd: &str) -> Result<Value> {
    let Some((leaf, parent)) = f.split_last() else { return Err(bad(cmd, "missing `folder`")) };
    let siblings = subfolder_order(&s.tools.presets, &g, parent);
    let before = match p.get("before") {
        None | Some(Value::Null) => None,
        Some(Value::String(b)) if b == leaf => return Err(bad(cmd, "`before` names the folder being moved")),
        Some(Value::String(b)) if siblings.contains(b) => Some(b.clone()),
        Some(_) => return Err(bad(cmd, "`before` must name a folder next to the one being moved")),
    };
    let index = match p.get("index") {
        None | Some(Value::Null) => None,
        Some(v) => Some(v.as_u64().ok_or_else(|| bad(cmd, "`index` must be a non-negative integer"))?),
    };
    let lib = std::sync::Arc::unwrap_or_clone(std::mem::take(&mut s.tools.presets));
    // Where the block sits among the other presets (its place when nothing else is in the parent).
    let start = lib.iter().position(|x| in_folder(x, &g, &f)).unwrap_or(0);
    let (block, mut rest): (Vec<BrushPreset>, Vec<BrushPreset>) = lib.into_iter().partition(|x| in_folder(x, &g, &f));
    let sibling = |name: &str| -> Vec<String> { parent.iter().cloned().chain(std::iter::once(name.to_string())).collect() };
    let first = |name: &str, rest: &[BrushPreset]| rest.iter().position(|x| in_folder(x, &g, &sibling(name))).unwrap_or(rest.len());
    let others: Vec<&String> = siblings.iter().filter(|n| *n != leaf).collect();
    let parent_end = |rest: &[BrushPreset]| rest.iter().rposition(|x| in_folder(x, &g, parent)).map_or(start, |k| k + 1);
    let pos = match (&before, index) {
        (Some(b), _) => first(b, &rest),
        (None, Some(n)) => match others.get(n.min(usize::MAX as u64) as usize) {
            Some(name) => first(name, &rest),
            None => parent_end(&rest),
        },
        (None, None) => parent_end(&rest),
    };
    let tail = rest.split_off(pos.min(rest.len()));
    rest.extend(block);
    rest.extend(tail);
    *s.tools.presets = std::sync::Arc::new(rest);
    s.brush_presets_changed();
    let at = subfolder_order(&s.tools.presets, &g, parent).iter().position(|x| x == leaf).unwrap_or(0);
    Ok(json!({ "group": g, "folder": f, "index": at }))
}

/// Where `into` puts a folder: `Some(None)` = the top level (it becomes a group), `Some(Some((group,
/// folder)))` = inside that folder of that group (`[]`: directly in the group). `None` without `into`.
type Dest = Option<(String, Vec<String>)>;

fn into_param(s: &Session, p: &Value, cmd: &str) -> Result<Option<Dest>> {
    let into = match p.get("into") {
        None | Some(Value::Null) => return Ok(None),
        Some(v) => v,
    };
    let fields = into.as_object().ok_or_else(|| bad(cmd, "`into` must be an object {group?, folder?}"))?;
    if let Some(key) = fields.keys().find(|key| !matches!(key.as_str(), "group" | "folder")) {
        return Err(bad(cmd, format!("unknown parameter `into.{key}` (expected: group, folder)")));
    }
    let Some(g) = group_param(into, "group", cmd)? else {
        if folder_param(into, cmd)?.is_some_and(|f| !f.is_empty()) {
            return Err(bad(cmd, "`into.folder` needs `into.group`"));
        }
        return Ok(Some(None));
    };
    group_block(s, &g, cmd)?;
    let f = folder_param(into, cmd)?.unwrap_or_default();
    if !s.tools.presets.iter().any(|x| in_folder(x, &g, &f)) {
        return Err(bad(cmd, format!("no folder `{}` in brush preset group `{g}`", f.join("/"))));
    }
    Ok(Some(Some((g, f))))
}

/// Move folder `f` of group `g` (the whole group when `f` is empty) into `dest`, keeping its
/// content and the order of its presets: Photoshop's drag of a folder onto another folder. It
/// lands at the end of the destination, or before the sibling folder (group at the top level)
/// named by `before`.
fn move_into(s: &mut Session, p: &Value, g: String, f: Vec<String>, dest: Dest, cmd: &str) -> Result<Value> {
    if p.get("index").is_some_and(|v| !v.is_null()) {
        return Err(bad(cmd, "`index` can't be combined with `into` (use `before`)"));
    }
    let leaf = match f.last() {
        Some(l) => l.clone(),
        None if g.is_empty() => return Err(bad(cmd, "the ungrouped presets are not a folder that can be moved")),
        None => g.clone(),
    };
    let moving = |x: &BrushPreset| in_folder(x, &g, &f);
    let rest_of = |x: &BrushPreset| x.folder.get(f.len()..).unwrap_or_default().to_vec();
    let before = match p.get("before") {
        None | Some(Value::Null) => None,
        Some(Value::String(b)) => Some(b.trim().to_string()),
        Some(_) => return Err(bad(cmd, "`before` must be a folder name")),
    };
    // The destination's own folders and groups, without the one being moved.
    let others: Vec<BrushPreset> = s.tools.presets.iter().filter(|x| !moving(x)).cloned().collect();
    let (new_group, new_prefix, siblings) = match &dest {
        None => {
            if f.is_empty() {
                return Err(bad(cmd, "`into`: the group is already at the top level"));
            }
            (leaf.clone(), Vec::new(), group_order(&others))
        }
        Some((dg, df)) => {
            if *dg == g && df.starts_with(&f) {
                return Err(bad(cmd, "`into` names the folder being moved or one of its own folders"));
            }
            let mut prefix = df.clone();
            prefix.push(leaf.clone());
            (dg.clone(), prefix, subfolder_order(&others, dg, df))
        }
    };
    if siblings.contains(&leaf) {
        return Err(bad(cmd, format!("a folder named `{leaf}` already exists there")));
    }
    if let Some(b) = &before
        && !siblings.contains(b)
    {
        return Err(bad(cmd, format!("`before`: no folder named `{b}` there")));
    }
    let deepest = s.tools.presets.iter().filter(|x| moving(x)).map(|x| new_prefix.len() + rest_of(x).len()).max().unwrap_or(0);
    if deepest > MAX_FOLDER_DEPTH {
        return Err(bad(cmd, format!("folders can be nested at most {MAX_FOLDER_DEPTH} deep")));
    }
    let lib = std::sync::Arc::unwrap_or_clone(std::mem::take(&mut s.tools.presets));
    let (mut block, mut rest): (Vec<BrushPreset>, Vec<BrushPreset>) = lib.into_iter().partition(|x| in_folder(x, &g, &f));
    for x in &mut block {
        let tail = rest_of(x);
        x.group.clone_from(&new_group);
        x.folder = new_prefix.iter().cloned().chain(tail).collect();
        x.builtin = false;
    }
    let pos = match (&dest, &before) {
        (None, Some(b)) => rest.iter().position(|x| x.group == *b),
        (None, None) => None,
        (Some((dg, df)), Some(b)) => {
            let sib: Vec<String> = df.iter().cloned().chain(std::iter::once(b.clone())).collect();
            rest.iter().position(|x| in_folder(x, dg, &sib))
        }
        (Some((dg, df)), None) => rest.iter().rposition(|x| in_folder(x, dg, df)).map(|k| k + 1),
    };
    let tail = rest.split_off(pos.unwrap_or(rest.len()).min(rest.len()));
    rest.extend(block);
    rest.extend(tail);
    *s.tools.presets = std::sync::Arc::new(rest);
    s.brush_presets_changed();
    let folder = new_prefix.get(..new_prefix.len().saturating_sub(1)).unwrap_or_default();
    let at = match &dest {
        None => group_order(&s.tools.presets).iter().position(|x| *x == new_group),
        Some(_) => subfolder_order(&s.tools.presets, &new_group, folder).iter().position(|x| *x == leaf),
    };
    Ok(json!({ "group": new_group, "folder": new_prefix, "index": at.unwrap_or(0) }))
}

fn move_group(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "brush.presets.moveGroup";
    let (g, f) = target_folder(s, p, cmd)?;
    if let Some(dest) = into_param(s, p, cmd)? {
        return move_into(s, p, g, f, dest, cmd);
    }
    if !f.is_empty() {
        return move_folder(s, p, g, f, cmd);
    }
    let before = group_param(p, "before", cmd)?;
    if let Some(b) = &before {
        group_block(s, b, cmd)?;
        if *b == g {
            return Err(bad(cmd, "`before` names the group being moved"));
        }
    }
    let index = match p.get("index") {
        None | Some(Value::Null) => None,
        Some(v) => Some(v.as_u64().ok_or_else(|| bad(cmd, "`index` must be a non-negative integer"))?),
    };
    let lib = std::sync::Arc::unwrap_or_clone(std::mem::take(&mut s.tools.presets));
    let (block, mut rest): (Vec<BrushPreset>, Vec<BrushPreset>) = lib.into_iter().partition(|x| x.group == g);
    let order = group_order(&rest);
    let first = |name: &str, rest: &[BrushPreset]| rest.iter().position(|x| x.group == name).unwrap_or(rest.len());
    let pos = match (&before, index) {
        (Some(b), _) => first(b, &rest),
        (None, Some(n)) => order.get(n.min(usize::MAX as u64) as usize).map_or(rest.len(), |name| first(name, &rest)),
        (None, None) => rest.len(),
    };
    let tail = rest.split_off(pos.min(rest.len()));
    rest.extend(block);
    rest.extend(tail);
    *s.tools.presets = std::sync::Arc::new(rest);
    s.brush_presets_changed();
    let at = group_order(&s.tools.presets).iter().position(|x| *x == g).unwrap_or(0);
    Ok(json!({ "group": g, "index": at }))
}

fn rename_group(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "brush.presets.renameGroup";
    let (g, f) = target_folder(s, p, cmd)?;
    let new = text(p, "newName", cmd)?;
    if let Some((leaf, parent)) = f.split_last() {
        if new != *leaf {
            if subfolder_order(&s.tools.presets, &g, parent).contains(&new) {
                return Err(bad(cmd, format!("a folder named `{new}` already exists there")));
            }
            let depth = parent.len();
            for x in std::sync::Arc::make_mut(&mut *s.tools.presets).iter_mut().filter(|x| in_folder(x, &g, &f)) {
                if let Some(n) = x.folder.get_mut(depth) {
                    n.clone_from(&new);
                }
                x.builtin = false;
            }
            s.brush_presets_changed();
        }
        let mut renamed = parent.to_vec();
        renamed.push(new);
        return Ok(json!({ "group": g, "folder": renamed }));
    }
    if new != g && s.tools.presets.iter().any(|x| x.group == new) {
        return Err(bad(cmd, format!("a group named `{new}` already exists")));
    }
    if new != g {
        for x in std::sync::Arc::make_mut(&mut *s.tools.presets).iter_mut().filter(|x| x.group == g) {
            x.group = new.clone();
            x.builtin = false;
        }
        s.brush_presets_changed();
    }
    Ok(json!({ "group": new }))
}

fn delete_group(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "brush.presets.deleteGroup";
    let (g, f) = target_folder(s, p, cmd)?;
    let before = s.tools.presets.len();
    std::sync::Arc::make_mut(&mut *s.tools.presets).retain(|x| !in_folder(x, &g, &f));
    s.tools.forget_missing_presets();
    s.brush_presets_changed();
    Ok(json!({ "deleted": before - s.tools.presets.len(), "count": s.tools.presets.len() }))
}

macro_rules! spec {
    ($id:literal, $label:literal, $params:literal, $run:expr) => {
        CommandSpec { id: $id, label: $label, menu: &[], shortcut: None, params: $params, enabled: always, run: $run, journal: true }
    };
}

/// Brush preset organisation specs.
pub fn specs() -> Vec<CommandSpec> {
    vec![
        spec!(
            "brush.presets.rename",
            "Rename Brush",
            r##"{"name":string,"occurrence":n?=0 (which of the presets named `name`, 0 the first),"newName":string} → {name}"##,
            rename
        ),
        spec!(
            "brush.presets.move",
            "Move Brush",
            r##"{"name":string,"occurrence":n?=0 (which of the presets named `name`, 0 the first),"group":string?=its group ("" = ungrouped),"folder":[name]? (nested folder names in the group, outermost first; [] = the group itself)=before's folder, else its own if it stays in its group, else [],"before":name? (preset to land before, in that folder, taking precedence over index),"beforeOccurrence":n?=0 (which of the presets named `before`),"index":n? (position in the group)=end of the folder} → {name, occurrence? (a later preset of a shared name), group, folder, index}"##,
            |s, p| preserve_selection(s, |s| move_preset(s, p))
        ),
        spec!(
            "brush.presets.moveGroup",
            "Move Brush Group",
            r##"{"group":string,"folder":[name]? (move this nested folder instead),"into":{"group":string?,"folder":[name]?}? (move it inside that folder of that group, [] = directly in the group; no group = out to the top level as a group of its own; the folder keeps its content),"before":group? (or sibling folder name, in its new place with `into`; takes precedence over index without `into`),"index":n? (group or sibling folder position, without `into`)=end} → {group, folder?, index}"##,
            |s, p| preserve_selection(s, |s| move_group(s, p))
        ),
        spec!(
            "brush.presets.renameGroup",
            "Rename Brush Group",
            r##"{"group":string,"folder":[name]? (rename this nested folder instead),"newName":string} → {group, folder?}"##,
            |s, p| preserve_selection(s, |s| rename_group(s, p))
        ),
        spec!(
            "brush.presets.deleteGroup",
            "Delete Brush Group",
            r##"{"group":string,"folder":[name]? (delete this nested folder instead)} → {deleted, count}"##,
            |s, p| preserve_selection(s, |s| delete_group(s, p))
        ),
    ]
}

#[cfg(test)]
mod tests;
