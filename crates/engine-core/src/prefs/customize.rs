use std::collections::{BTreeMap, HashSet};
use std::sync::LazyLock;

use craft::keymap::import::kys;
use craft::keymap::import::{PlannedBinding, SkipReason};
use craft::keymap::{ForeignSet, ImportOptions, NoneDefined, Platform, Scope};

use super::cmds::bad;
use super::files::{file_target, read_text_file, rename_path, writable, write_files_atomically};
use super::shortcuts::{
    BindKind, INVALID_MENU_KEY, INVALID_TOOL_KEY, MAX_ALTERNATES, alternate_keys, bindable, bindable_items, conflicts, default_alternates,
    drop_invalid_tool_keys, is_default_key, is_menu_command, is_tool, is_tool_key, menu_key_allowed, normalize_shortcut, reserved_shortcut, tool_key_allowed,
    tool_key_stored,
};
use super::taskspaces::{TASKSPACE_KEYS, TASKSPACES, same_tool, taskspace_key, taskspace_name};
use super::{MenuCustomization, PANEL_ITEM_PREFIX, Preferences, Result, Session, Value, json};
use crate::keymap_defs;

/// The `shortcuts` / `alternateShortcuts` changes a `.kys` import makes to `prefs` (`null` restores
/// a command's defaults), and the reply's `import` report. A key the system reserves is left out
/// and reported as `reserved`, not a failed import.
fn plan_kys(prefs: &Preferences, foreign: &ForeignSet, platform: Platform) -> (serde_json::Map<String, Value>, serde_json::Map<String, Value>, Value) {
    let keymap = keymap_defs::keymap(prefs, platform);
    // A row without a key leaves its command alone, as imports always did here.
    let options = ImportOptions { none_defined: NoneDefined::Keep, ..ImportOptions::default() };
    // A tool's key that is not a letter A-Z is left out, and the reply names it (#14308).
    let mut foreign = foreign.clone();
    let invalid_tool_keys = drop_invalid_tool_keys(&mut foreign, &keymap, &options);
    let foreign = &foreign;
    let plan = craft::keymap::plan(foreign, &keymap, &options);
    let mut applied = keymap.clone();
    let report = plan.apply(&mut applied);
    let (set_before, alternates_before) = keymap_defs::overrides_to_prefs(keymap.overrides());
    let (set_after, alternates_after) = keymap_defs::overrides_to_prefs(applied.overrides());

    let is_tool_row = |item: &str| foreign.entries.iter().any(|e| e.is_tool && e.item() == item);
    let text = |b: &PlannedBinding| normalize_shortcut(&b.binding.text(&Scope::app()));
    let (mut set, mut tools, mut alternate_keys, mut alternates) = (BTreeMap::new(), BTreeMap::new(), BTreeMap::new(), 0usize);
    for planned in &plan.commands {
        let keys: Vec<String> = planned.bindings.iter().filter_map(&text).collect();
        let Some(main) = keys.first().cloned() else { continue };
        let id = planned.command.id.clone();
        if crate::shell_commands::tool_default(&id).is_some() {
            tools.insert(id, main);
        } else {
            alternates += keys.len() - 1;
            alternate_keys.insert(id.clone(), keys[1..].to_vec());
            set.insert(id, main);
        }
    }
    let names = |rows: Vec<&str>, tool: bool| rows.into_iter().filter(|item| is_tool_row(item) == tool).map(str::to_owned).collect::<Vec<_>>();
    let unmatched: Vec<&str> = report.unmatched.iter().map(|u| u.item.as_str()).collect();
    let unreadable: Vec<&str> = report.unreadable.iter().map(|u| u.item.as_str()).collect();
    let reserved: Vec<String> =
        report.skipped.iter().filter(|s| s.reason == SkipReason::Reserved).map(|s| format!("{}: {}", s.command.id, s.shortcut)).collect();
    let import = json!({
        "name": foreign.name,
        "imported": set.len(),
        "set": set,
        "unknown": names(unmatched.clone(), false),
        "unreadable": names(unreadable, false),
        "alternates": alternates,
        "alternateKeys": alternate_keys,
        "toolKeys": foreign.entries.iter().filter(|e| e.is_tool && !e.keys.is_empty()).count(),
        "tools": tools,
        "unknownTools": names(unmatched, true),
        "reserved": reserved,
        "invalidToolKeys": invalid_tool_keys,
    });
    (changes(&set_before, &set_after), changes(&alternates_before, &alternates_after), import)
}

/// The platform a call's keys are read and written for: its `platform` (`mac`, `windows` or
/// `linux`, which the UI sends from its runtime's platform, since the build target reads Linux in
/// every browser), else the build target's.
fn platform_of(p: &Value, cmd: &str) -> Result<Platform> {
    match p.get("platform").and_then(Value::as_str) {
        None => Ok(Platform::current()),
        Some("mac") => Ok(Platform::Mac),
        Some("windows") => Ok(Platform::Windows),
        Some("linux") => Ok(Platform::Linux),
        Some(other) => Err(bad(cmd, format!("unknown platform `{other}` (mac|windows|linux)"))),
    }
}

/// The entries of `after` that differ from `before`, and `null` for the ones `after` lacks.
fn changes<V: serde::Serialize + PartialEq>(before: &BTreeMap<String, V>, after: &BTreeMap<String, V>) -> serde_json::Map<String, Value> {
    let mut out = serde_json::Map::new();
    for (id, value) in after {
        if before.get(id) != Some(value) {
            out.insert(id.clone(), json!(value));
        }
    }
    for id in before.keys().filter(|id| !after.contains_key(*id)) {
        out.insert(id.clone(), Value::Null);
    }
    out
}

/// Edit › Keyboard Shortcuts (engine part): list, change and reset application shortcuts.
pub(super) fn keyboard_shortcuts(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "edit.keyboardShortcuts";
    let platform = platform_of(p, cmd)?;
    refuse_menu_keys(p, cmd)?;
    // Every change lands at once, after all of it validated: a bad key leaves the set as it was.
    let mut next = s.prefs().clone();
    // A set loads first, so the call's other changes apply on top of it.
    let mut changed = crate::shortcut_sets::load(&mut next, p).map_err(|e| bad(cmd, e))?;
    if let Some(r) = p.get("reset") {
        match r {
            Value::Bool(true) => {
                next.shortcuts.clear();
                next.alternate_shortcuts.clear();
                changed = true;
            }
            Value::Array(ids) => {
                for id in ids.iter().filter_map(Value::as_str) {
                    next.shortcuts.remove(id);
                    next.alternate_shortcuts.remove(id);
                }
                changed = true;
            }
            _ => {}
        }
    }
    // A Photoshop `.kys` set (`importKys`, its XML text) becomes `set` and `alternates` entries,
    // matched by craft-keymap's `plan` over `keymap_defs::keymap`; a key equal to the command's
    // default restores the default, and keys given in `set` / `alternates` as well win over the
    // file's.
    let imported;
    let mut import = None;
    let p = match p.get("importKys") {
        Some(v) => {
            // The file's text, or {"path": …} to read it.
            let read;
            let xml = match v {
                Value::String(s) => s.as_str(),
                Value::Object(o) => {
                    let path =
                        o.get("path").and_then(Value::as_str).filter(|s| !s.trim().is_empty()).ok_or_else(|| bad(cmd, "`importKys.path` is a .kys file"))?;
                    read = read_text_file(path, kys::MAX_BYTES).map_err(|e| bad(cmd, format!("{path}: {e}")))?;
                    read.as_str()
                }
                _ => return Err(bad(cmd, "`importKys` is the text of a .kys file, or {\"path\": …}")),
            };
            let foreign = kys::read(xml).map_err(|e| bad(cmd, e.to_string()))?;
            let (mut merged, mut alternates, report) = plan_kys(&next, &foreign, platform);
            merged.extend(p.get("set").and_then(Value::as_object).cloned().unwrap_or_default());
            alternates.extend(p.get("alternates").and_then(Value::as_object).cloned().unwrap_or_default());
            import = Some(report);
            let mut with_import = p.clone();
            with_import["set"] = Value::Object(merged);
            with_import["alternates"] = Value::Object(alternates);
            imported = with_import;
            &imported
        }
        None => p,
    };
    let empty = serde_json::Map::new();
    let set = match p.get("set") {
        Some(Value::Object(m)) => m,
        _ => &empty,
    };
    let alts = match p.get("alternates") {
        None | Some(Value::Null) => &empty,
        Some(v) => v.as_object().ok_or_else(|| bad(cmd, "`alternates` maps command ids to lists of shortcuts"))?,
    };
    // A tool given Shift with a letter stores the letter alone (#14308).
    let set: serde_json::Map<String, Value> = set
        .iter()
        .map(|(id, v)| {
            let stored = v.as_str().filter(|_| is_tool_key(id)).and_then(tool_key_stored);
            (id.clone(), stored.map_or_else(|| v.clone(), Value::String))
        })
        .collect();
    // Apply to All Commands (#25170): a key given to a tool goes to the same tool in every workspace, and the keys it
    // takes there from the workspace's other commands are named in the reply.
    let before = next.clone();
    changed |= apply_shortcut_changes(&mut next, p, &set, alts, cmd)?;
    // Apply to All Commands (#25170): the change the call made to a toolbar tool's keys is made to the same tool in every
    // workspace too, and the workspace keys it takes are named in the reply.
    let mut changed_in_use = Vec::new();
    if p.get("applyToAll").and_then(Value::as_bool).unwrap_or(false) {
        let given: Vec<&str> = set.keys().chain(alts.keys()).map(String::as_str).collect();
        let removes = p.get("removeConflicts").and_then(Value::as_bool).unwrap_or(true);
        let (moved, taken) = apply_to_all(&before, &mut next, &given, removes).map_err(|e| bad(cmd, e))?;
        changed |= moved;
        changed_in_use = taken;
    }
    // Then the sets are saved, deleted or switched, from the bindings as they now stand.
    changed |= crate::shortcut_sets::store(&mut next, p).map_err(|e| bad(cmd, e))?;
    // The reply and the exports read the bindings as they will be; they are committed only once
    // the exports are written, so a bad export target changes nothing.
    let prefs = &next;
    let filter = p.get("filter").and_then(Value::as_str).map(str::to_ascii_lowercase);
    let list: Vec<Value> = bindable_items()
        .filter(|c| filter.as_ref().is_none_or(|f| c.0.to_ascii_lowercase().contains(f) || c.1.to_ascii_lowercase().contains(f)))
        .filter(|c| {
            p.get("list").and_then(Value::as_bool).unwrap_or(false)
                || filter.is_some()
                || prefs.shortcuts.contains_key(c.0)
                || prefs.alternate_shortcuts.contains_key(c.0)
        })
        .map(|(id, label, menu, def, kind)| {
            let main = prefs.shortcut(id, def);
            let defaults: Vec<&str> = default_alternates(id).collect();
            let mut v = json!({"id": id, "label": label, "menu": menu, "default": def, "shortcut": main, "alternates": prefs.alternates(id, main)});
            if !defaults.is_empty() {
                v["defaultAlternates"] = json!(defaults);
            }
            match kind {
                BindKind::Hold => v["hold"] = json!(true),
                BindKind::Tool => v["tool"] = json!(true),
                BindKind::Command => {}
            }
            v
        })
        .collect();
    // The keys used inside the workspaces, listed the same way with the workspace and group they are filed under.
    let list_all = p.get("list").and_then(Value::as_bool).unwrap_or(false);
    let list: Vec<Value> = list
        .into_iter()
        .chain(
            TASKSPACE_KEYS
                .iter()
                .filter(|k| filter.as_ref().is_none_or(|f| k.id.to_ascii_lowercase().contains(f) || k.label.to_ascii_lowercase().contains(f)))
                .filter(|k| list_all || filter.is_some() || prefs.shortcuts.contains_key(k.id) || prefs.alternate_shortcuts.contains_key(k.id))
                .map(|k| {
                    let main = prefs.shortcut(k.id, k.defaults.first().copied());
                    json!({"id": k.id, "label": k.label, "taskspace": taskspace_name(k.scope), "section": k.section, "default": k.defaults.first(),
                        "shortcut": main, "alternates": prefs.alternates(k.id, main), "tool": k.is_tool()})
                }),
        )
        .collect();
    let mut bindings: Vec<(&str, String)> = Vec::new();
    for (id, def) in bindable() {
        let main = prefs.shortcut(id, def);
        bindings.extend(main.map(|m| (id, m.to_string())));
        bindings.extend(prefs.alternates(id, main).into_iter().map(|k| (id, k)));
    }
    // Tools sharing a key are a cycling group, not a conflict.
    let conflicts: Vec<Value> = conflicts(bindings.iter().map(|(id, k)| (*id, k.as_str())))
        .into_iter()
        .filter(|(_, ids)| !ids.iter().all(|id| is_tool(id)))
        .map(|(sc, ids)| json!({"shortcut": sc, "commands": ids}))
        .collect();
    // The keys of a workspace clash only with the same workspace's, so each is checked on its own.
    let conflicts = with_taskspace_conflicts(conflicts, prefs);
    let mut out = json!({"overrides": prefs.shortcuts, "alternateOverrides": prefs.alternate_shortcuts, "commands": list, "conflicts": conflicts});
    if !changed_in_use.is_empty() {
        out["changedInUse"] = json!(changed_in_use);
    }
    if let (Some(o), Value::Object(sets)) = (out.as_object_mut(), crate::shortcut_sets::describe(prefs)) {
        o.extend(sets);
    }
    // The bindings as a `.kys` file, or Photoshop's Summarize page: every bindable item (the
    // engine's commands, the shell's commands and the tools).
    let set_name = if prefs.shortcut_set.is_empty() { crate::shortcut_sets::DEFAULTS_NAME } else { prefs.shortcut_set.as_str() };
    // Both targets are resolved and their texts made before anything is written, and a path that
    // can't be written is refused before either file is: a bad export changes nothing.
    let kys_target = file_target(cmd, p.get("exportKys"))?;
    let html_target = file_target(cmd, p.get("summarize"))?;
    let mut files: Vec<(&str, String, String)> = Vec::new();
    if let Some(target) = kys_target {
        let text = kys::write(set_name, &crate::keymap_defs::keymap(prefs, platform));
        match target {
            Some(path) => files.push(("kysPath", path, text)),
            None => out["kys"] = json!(text),
        }
    }
    if let Some(target) = html_target {
        let v = p.get("summarize").cloned().unwrap_or(Value::Null);
        let mac = v.get("mac").and_then(Value::as_bool).unwrap_or(cfg!(target_os = "macos"));
        let mut sections: Vec<crate::shortcut_sets::Section> = Vec::new();
        for crate::shortcut_sets::Bound { label, menu, keys, .. } in crate::shortcut_sets::bound(prefs) {
            match sections.iter_mut().find(|(m, _)| *m == menu) {
                Some((_, rows)) => rows.push((label, keys)),
                None => sections.push((menu, vec![(label, keys)])),
            }
        }
        let html = crate::shortcut_sets::summarize(set_name, &sections, mac);
        match target {
            Some(path) => files.push(("htmlPath", path, html)),
            None => out["html"] = json!(html),
        }
    }
    for (_, path, _) in &files {
        writable(path).map_err(|e| bad(cmd, format!("{path}: {e}")))?;
    }
    let list: Vec<(&str, &str)> = files.iter().map(|(_, path, text)| (path.as_str(), text.as_str())).collect();
    write_files_atomically(&list, &rename_path).map_err(|e| bad(cmd, e))?;
    for (key, path, _) in &files {
        out[*key] = json!(path);
    }
    if changed {
        s.edit_prefs(|p| *p = next);
    }
    if let Some(import) = import {
        out["import"] = import;
    }
    Ok(out)
}

/// `found` with the clashes inside each workspace added, each naming its workspace. Tools sharing a key are a cycling
/// group there too.
fn with_taskspace_conflicts(mut found: Vec<Value>, prefs: &Preferences) -> Vec<Value> {
    for (scope, name) in TASKSPACES {
        let mut bindings: Vec<(&str, String)> = Vec::new();
        for k in TASKSPACE_KEYS.iter().filter(|k| k.scope == scope) {
            let main = prefs.shortcut(k.id, k.defaults.first().copied());
            bindings.extend(main.map(|m| (k.id, m.to_string())));
            bindings.extend(prefs.alternates(k.id, main).into_iter().map(|key| (k.id, key)));
        }
        let clashes = conflicts(bindings.iter().map(|(id, k)| (*id, k.as_str())));
        for (sc, ids) in clashes.into_iter().filter(|(_, ids)| !ids.iter().all(|id| taskspace_key(id).is_some_and(|k| k.is_tool()))) {
            found.push(json!({"shortcut": sc, "commands": ids, "taskspace": name}));
        }
    }
    found
}

/// A menu command given a key with neither Ctrl nor an F-key is refused with the reference application's message
/// (#14307), unless the key is one of the command's own defaults. The rule reads every key the call itself gives a
/// command: `set`, `alternates`, and the `shortcuts` / `alternateShortcuts` of each set in `sets`. Keys read from a
/// `.kys` file keep today's handling (not measured), and so does `checkMenuKeys: false`, which the Keyboard Shortcuts
/// dialog's OK sends: the dialog checks each key as it is typed, and its imported sets keep today's handling too.
/// A tool given a key other than a letter A-Z (alone or with Shift) is refused the same way (#14308).
fn refuse_menu_keys(p: &Value, cmd: &str) -> Result<()> {
    if !p.get("checkMenuKeys").and_then(Value::as_bool).unwrap_or(true) {
        return Ok(());
    }
    fn entries(v: Option<&Value>) -> impl Iterator<Item = (&String, &Value)> {
        v.and_then(Value::as_object).into_iter().flatten()
    }
    // A main key is one text; further keys are a list (or one text). Other values are left to the later checks.
    fn main<'a>((id, v): (&'a String, &'a Value)) -> Vec<(&'a str, &'a str)> {
        v.as_str().map(|k| (id.as_str(), k)).into_iter().collect()
    }
    fn further<'a>((id, v): (&'a String, &'a Value)) -> Vec<(&'a str, &'a str)> {
        match v {
            Value::String(k) => vec![(id.as_str(), k.as_str())],
            Value::Array(keys) => keys.iter().filter_map(Value::as_str).map(|k| (id.as_str(), k)).collect(),
            _ => Vec::new(),
        }
    }
    let sets: Vec<&Value> = entries(p.get("sets")).map(|(_, set)| set).collect();
    let keys = entries(p.get("set"))
        .flat_map(main)
        .chain(entries(p.get("alternates")).flat_map(further))
        .chain(sets.iter().flat_map(|set| entries(set.get("shortcuts"))).flat_map(main))
        .chain(sets.iter().flat_map(|set| entries(set.get("alternateShortcuts"))).flat_map(further));
    for (id, key) in keys {
        if is_menu_command(id) && !menu_key_allowed(key) && !is_default_key(id, key) {
            let shown = normalize_shortcut(key).unwrap_or_else(|| key.to_owned());
            return Err(bad(cmd, INVALID_MENU_KEY.replace("{key}", &shown)));
        }
        if is_tool_key(id) && !tool_key_allowed(key) {
            let shown = normalize_shortcut(key).unwrap_or_else(|| key.to_owned());
            return Err(bad(cmd, INVALID_TOOL_KEY.replace("{key}", &shown)));
        }
    }
    Ok(())
}

fn apply_shortcut_changes(
    next: &mut Preferences,
    p: &Value,
    set: &serde_json::Map<String, Value>,
    alts: &serde_json::Map<String, Value>,
    cmd: &str,
) -> Result<bool> {
    if set.is_empty() && alts.is_empty() {
        return Ok(false);
    }
    let allow_unknown = p.get("allowUnknown").and_then(Value::as_bool).unwrap_or(false);
    // Reserved system keys can't be bound, by hand or from a file.
    let reserved = |v: &Value| -> Option<String> {
        let keys = match v {
            Value::String(s) => vec![s.clone()],
            other => alternate_keys(other).unwrap_or_default(),
        };
        keys.into_iter().find(|k| reserved_shortcut(k))
    };
    if let Some((id, k)) = set.iter().chain(alts.iter()).find_map(|(id, v)| reserved(v).map(|k| (id, k))) {
        return Err(bad(cmd, format!("`{k}` (for `{id}`) is reserved by the system and can't be assigned")));
    }
    for (id, v) in set {
        if !bindable().any(|(b, _)| b == id) && taskspace_key(id).is_none() && !allow_unknown {
            return Err(bad(cmd, format!("unknown command `{id}`")));
        }
        next.set(&format!("shortcuts.{id}"), v.clone()).map_err(|e| bad(cmd, e))?;
    }
    for (id, v) in alts {
        if !bindable().any(|(b, _)| b == id) && taskspace_key(id).is_none() && default_alternates(id).next().is_none() && !allow_unknown {
            return Err(bad(cmd, format!("unknown command `{id}`")));
        }
        next.set(&format!("alternateShortcuts.{id}"), v.clone()).map_err(|e| bad(cmd, e))?;
    }
    // Like Photoshop, a shortcut moved to a new command is taken away from the old one,
    // whether the old one held it as its main key or as an alternate (#3665).
    if p.get("removeConflicts").and_then(Value::as_bool).unwrap_or(true) {
        let assigned: Vec<(&str, String)> = set
            .iter()
            .filter_map(|(id, v)| Some((id.as_str(), v.as_str().and_then(normalize_shortcut)?)))
            .chain(alts.iter().flat_map(|(id, v)| alternate_keys(v).unwrap_or_default().into_iter().map(move |k| (id.as_str(), k))))
            .collect();
        for (id, sc) in assigned {
            // A key used inside a workspace is taken only from the same workspace's other commands, and any other key
            // only from the commands outside the workspaces (#25170).
            let workspace = taskspace_key(id);
            let others: Vec<(&str, Option<&str>)> = match workspace {
                Some(k) => {
                    TASKSPACE_KEYS.iter().filter(|o| o.scope == k.scope && !(o.is_tool() && k.is_tool())).map(|o| (o.id, o.defaults.first().copied())).collect()
                }
                None => bindable().collect(),
            };
            for (c, def) in others {
                // Tools may share a key: they cycle with Shift, as Photoshop's groups do.
                if is_tool(id) && is_tool(c) {
                    continue;
                }
                // Never strip a command that this same call is assigning:
                // two entries for one key are a clash inside the call, which
                // the returned conflicts list reports (#719). Stripping
                // each other here unbound both silently.
                if c == id || set.contains_key(c) || alts.contains_key(c) {
                    continue;
                }
                let main = next.shortcut(c, def).map(str::to_string);
                if main.as_deref().and_then(normalize_shortcut).as_deref() == Some(sc.as_str()) {
                    next.shortcuts.insert(c.to_string(), String::new());
                }
                let held = next.alternates(c, main.as_deref());
                if held.contains(&sc) {
                    next.alternate_shortcuts.insert(c.to_string(), held.into_iter().filter(|k| *k != sc).collect());
                }
            }
        }
    }
    Ok(true)
}

/// A command's main key and further keys in effect, in our notation.
fn keys_in_effect(prefs: &Preferences, id: &str, default: Option<&str>) -> (Option<String>, Vec<String>) {
    let main = prefs.shortcut(id, default);
    (main.and_then(normalize_shortcut), prefs.alternates(id, main))
}

/// Apply to All Commands (#25170), as the dialog applies it, after the call's own changes are in `next`: the keys the
/// call gave a toolbar tool go to the same tool in every workspace, and the keys it took from the tool leave it. The
/// workspace tool keeps its other keys and their places (a key added to a tool without a main key becomes its main
/// key), and a workspace command the call gives keys itself (`given`) is left as the call set it. With `removes`, an
/// added key is taken from the workspace's other commands. Returns whether anything changed, and the workspace commands
/// that lost a key ("Taskspaces > Select and Mask > Black & White"). `Err` when a workspace tool would get more further
/// keys than [`MAX_ALTERNATES`].
fn apply_to_all(before: &Preferences, next: &mut Preferences, given: &[&str], removes: bool) -> std::result::Result<(bool, Vec<String>), String> {
    let mut changed = false;
    let mut taken = Vec::new();
    for &(id, label, default) in crate::shell_commands::TOOLS.iter().filter(|t| given.contains(&t.0)) {
        let all = |(main, further): (Option<String>, Vec<String>)| main.into_iter().chain(further).collect::<Vec<_>>();
        let (was, now) = (all(keys_in_effect(before, id, default)), all(keys_in_effect(next, id, default)));
        let added: Vec<String> = now.iter().filter(|k| !was.contains(k)).cloned().collect();
        let removed: Vec<String> = was.iter().filter(|k| !now.contains(k)).cloned().collect();
        if added.is_empty() && removed.is_empty() {
            continue;
        }
        for twin in same_tool(label).filter(|t| !given.contains(&t.id)) {
            let (mut main, mut further) = keys_in_effect(next, twin.id, twin.defaults.first().copied());
            main = main.filter(|k| !removed.contains(k));
            further.retain(|k| !removed.contains(k));
            for key in &added {
                if main.as_ref() == Some(key) || further.contains(key) {
                    continue;
                }
                match main {
                    None => main = Some(key.clone()),
                    Some(_) => further.push(key.clone()),
                }
            }
            next.shortcuts.insert(twin.id.to_owned(), main.unwrap_or_default());
            // The same limit as a call that gives the keys itself; the call is refused whole, so nothing is stored.
            if further.len() > MAX_ALTERNATES {
                return Err(format!("`applyToAll` would give `{}` more than {MAX_ALTERNATES} further shortcuts", twin.id));
            }
            next.alternate_shortcuts.insert(twin.id.to_owned(), further);
            changed = true;
            if !removes {
                continue;
            }
            for other in TASKSPACE_KEYS.iter().filter(|o| o.scope == twin.scope && !o.is_tool() && !given.contains(&o.id)) {
                let (main, mut further) = keys_in_effect(next, other.id, other.defaults.first().copied());
                let lost_main = main.as_ref().is_some_and(|k| added.contains(k));
                let count = further.len();
                further.retain(|k| !added.contains(k));
                if !lost_main && further.len() == count {
                    continue;
                }
                next.shortcuts.insert(other.id.to_owned(), if lost_main { String::new() } else { main.unwrap_or_default() });
                next.alternate_shortcuts.insert(other.id.to_owned(), further);
                if !taken.contains(&other.place()) {
                    taken.push(other.place());
                }
            }
        }
    }
    Ok((changed, taken))
}

/// Edit › Menus colour ids, in the reference application's order (#14336): none, then the eleven
/// colours. Stored lower-case, as preferences saved with the first eight still are.
pub const MENU_COLORS: [&str; 12] = ["none", "red", "orange", "yellow", "green", "seafoam", "blue", "indigo", "magenta", "fuchsia", "violet", "gray"];

/// The ids of the menu catalog's rows (`crates/ui-egui/src/menu_catalog.rs`): the menu bar's items,
/// live or not yet implemented, as the Menus tab lists them. The catalog belongs to the shell, a
/// layer above, so its text is read here rather than its table; a row whose id is a constant (no
/// quoted string) is a registered command, or one of [`STATE_ROWS`].
fn catalog_ids() -> &'static HashSet<&'static str> {
    static IDS: LazyLock<HashSet<&'static str>> = LazyLock::new(|| {
        include_str!("../../../ui-egui/src/menu_catalog.rs")
            .lines()
            .map(str::trim)
            .filter(|line| line.starts_with("(&[") && line.ends_with("\"),"))
            .filter_map(|line| line.strip_suffix("\"),")?.rsplit_once('"').map(|(_, id)| id))
            .filter(|id| *id != "---")
            .collect()
    });
    &IDS
}

/// Menu rows the shell adds with ids no table places in the menus: File › Open Recent's Clear Recent
/// File List, the measurement scale's Default, and Step Forward / Step Backward in Edit while legacy
/// undo shortcuts are on.
const STATE_ROWS: [&str; 4] = ["file.clearRecent", "image.analysis.setMeasurementScale.default", "history.stepForward", "history.stepBackward"];

/// Whether `id` is a menu row the shell makes from what the user has. Recent files and open
/// documents are numbered by position (`file.openRecent.0`, `window.document.2`); saved workspaces,
/// saved pixel aspect ratios and plug-in filters carry a name or id, which may be any text. The
/// factory pixel aspect ratios are catalog rows.
fn is_state_row(id: &str) -> bool {
    let numbered = |prefix: &str| id.strip_prefix(prefix).is_some_and(|i| i.parse::<usize>().is_ok_and(|n| n.to_string() == i));
    let named = |prefix: &str| id.strip_prefix(prefix).is_some_and(|name| !name.is_empty());
    numbered("file.openRecent.")
        || numbered("window.document.")
        || named("window.workspace.")
        || named("view.pixelAspectRatio.saved.")
        || named("plugin.filter.")
}

/// Whether `id` is a row the Menus tab lists: a submenu or panel menu item id (checked above), or a
/// plain id of the catalog, of a command or shell command placed in the menus, or of a row the shell
/// adds ([`STATE_ROWS`], [`is_state_row`]).
fn is_menu_row(id: &str) -> bool {
    id.starts_with(PANEL_ITEM_PREFIX)
        || id.contains('>')
        || catalog_ids().contains(id)
        || crate::registry::find(id).is_some_and(|c| !c.menu.is_empty())
        || crate::shell_commands::SHELL_COMMANDS.iter().any(|c| c.0 == id && !c.2.is_empty())
        || STATE_ROWS.contains(&id)
        || is_state_row(id)
}

/// Edit › Menus: hide/show items and give them colours, and the named menu sets around them
/// (`crate::menu_sets`: load one, save the menus as one, delete one, switch the one in use).
pub(super) fn menus(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "edit.menus";
    let ids = |k: &str| -> Vec<String> {
        p.get(k).and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_default()
    };
    if let Some(m) = p.get("color").and_then(Value::as_object) {
        for v in m.values() {
            if let Some(c) = v.as_str().filter(|c| !MENU_COLORS.contains(c)) {
                return Err(bad(cmd, format!("unknown colour `{c}` ({})", MENU_COLORS.join("|"))));
            }
        }
    }
    let (hide, show) = (ids("hide"), ids("show"));
    // A submenu id is the submenu's titles joined by " > " (#14338); one with an empty title cannot
    // name a submenu, and storing it would hide nothing.
    let colored = p.get("color").and_then(Value::as_object).map(|m| m.keys().cloned().collect::<Vec<_>>()).unwrap_or_default();
    // A panel flyout item is `panel:<panel>/<command>` (#14447); its command key may hold any text.
    let mut named = hide.iter().chain(&show).chain(&colored);
    if let Some(id) = named.clone().find(|id| id.starts_with(PANEL_ITEM_PREFIX) && MenuCustomization::panel_item(id).is_none()) {
        return Err(bad(cmd, format!("`{id}` is not a panel menu item id (\"panel:<panel>/<command>\")")));
    }
    if let Some(id) = named.find(|id| !id.starts_with(PANEL_ITEM_PREFIX) && id.contains('>') && MenuCustomization::submenu_path(id).is_none()) {
        return Err(bad(cmd, format!("`{id}` is not a submenu id (\"Menu > Submenu\")")));
    }
    if let Some(id) = hide.iter().find(|id| !MenuCustomization::hideable(id)) {
        return Err(bad(cmd, format!("`{id}` can't be hidden")));
    }
    // Only an item the Menus tab lists takes a colour (#25067); "none" stays allowed for any id, so
    // an entry stored before this check can still be cleared.
    if let Some(m) = p.get("color").and_then(Value::as_object)
        && let Some(id) = m.iter().find(|(id, v)| v.as_str().is_some_and(|c| c != "none") && !is_menu_row(id)).map(|(id, _)| id)
    {
        return Err(bad(cmd, format!("`{id}` is not a menu item, so it can't take a colour")));
    }
    // Every change lands at once, after all of it has been validated: a bad set name leaves the
    // menus and the saved sets as they were.
    let mut next = s.prefs().clone();
    // A set loads first, so the call's own hide / show / colour changes apply on top of it.
    crate::menu_sets::load(&mut next, p).map_err(|e| bad(cmd, e))?;
    if p.get("reset").and_then(Value::as_bool) == Some(true) {
        next.menus = MenuCustomization::default();
    }
    for id in hide {
        if !next.menus.hidden.contains(&id) {
            next.menus.hidden.push(id);
        }
    }
    next.menus.hidden.retain(|h| !show.contains(h));
    if let Some(m) = p.get("color").and_then(Value::as_object) {
        for (id, v) in m {
            match v.as_str() {
                Some(c) if c != "none" => {
                    next.menus.colors.insert(id.clone(), c.to_string());
                }
                _ => {
                    next.menus.colors.remove(id);
                }
            }
        }
    }
    // Then the sets are saved, deleted or switched, from the menus as they now stand.
    crate::menu_sets::store(&mut next, p).map_err(|e| bad(cmd, e))?;
    s.edit_prefs(|pr| *pr = next);
    let prefs = s.prefs();
    let mut out = serde_json::to_value(&prefs.menus).unwrap_or_default();
    if let (Some(o), Value::Object(sets)) = (out.as_object_mut(), crate::menu_sets::describe(prefs)) {
        o.extend(sets);
    }
    Ok(out)
}

#[cfg(test)]
#[path = "edit_menus_color_params_tests.rs"]
mod edit_menus_color_params_tests;
