//! Three-way merge helpers for whole-record preset store files (`index.json`, `*.pcbrushes`,
//! `patterns.json`, `actions.json`, `type-styles.json`).
//!
//! Used both by [`super::PresetStore`] when a compare-and-swap against a shared [`super::PresetBackend`]
//! detects a concurrent write, and by the web preset bridge when IndexedDB rejects a stale revision.

use std::collections::{BTreeMap, HashMap, HashSet};

use crate::actions_cmds::ActionsFile;

use super::patterns::{self, Entry as PatternEntry, MAX_PATTERNS};
use super::type_styles::{self, MAX_TYPE_STYLES, StylesFile};
use super::{
    ACTIONS_FILE, GROUP_EXT, GROUP_FORMAT, GroupFile, INDEX_FILE, IndexFile, MAX_ACTIONS_BYTES, MAX_GROUP_BYTES, MAX_GROUP_NAME_BYTES, MAX_PRESETS_PER_GROUP,
    PATTERNS_FILE, StoredPreset, TYPE_STYLES_FILE, TipInfo,
};

/// Three-way merge of `index.json`: preserves built-in deletions, group additions/removals, and
/// ordering edits from both tabs instead of overwriting with a stale snapshot.
pub(super) fn merge_index(base: &IndexFile, local: &IndexFile, remote: &IndexFile) -> IndexFile {
    let base_hidden: HashSet<String> = base.hidden_builtins.iter().map(|s| s.to_ascii_lowercase()).collect();
    let local_hidden: HashSet<String> = local.hidden_builtins.iter().map(|s| s.to_ascii_lowercase()).collect();
    let local_removed_hidden: HashSet<&str> = base_hidden.iter().filter(|s| !local_hidden.contains(s.as_str())).map(String::as_str).collect();

    let mut hidden_builtins = Vec::new();
    let mut seen_hidden = HashSet::new();
    for h in &remote.hidden_builtins {
        let lower = h.to_ascii_lowercase();
        if !local_removed_hidden.contains(lower.as_str()) && seen_hidden.insert(lower) {
            hidden_builtins.push(h.clone());
        }
    }
    for h in &local.hidden_builtins {
        let lower = h.to_ascii_lowercase();
        if !base_hidden.contains(&lower) && seen_hidden.insert(lower) {
            hidden_builtins.push(h.clone());
        }
    }

    let base_groups: HashSet<&str> = base.groups.iter().map(String::as_str).collect();
    let local_groups: HashSet<&str> = local.groups.iter().map(String::as_str).collect();
    let remote_groups: HashSet<&str> = remote.groups.iter().map(String::as_str).collect();
    let local_reordered_groups = local_groups == base_groups && local.groups != base.groups;

    let mut groups = Vec::new();
    let mut seen_groups = HashSet::new();
    if local_reordered_groups {
        for g in &local.groups {
            if remote_groups.contains(g.as_str()) && seen_groups.insert(g.clone()) {
                groups.push(g.clone());
            }
        }
        for g in &remote.groups {
            if !base_groups.contains(g.as_str()) && seen_groups.insert(g.clone()) {
                groups.push(g.clone());
            }
        }
    } else {
        for g in &remote.groups {
            let removed_locally = base_groups.contains(g.as_str()) && !local_groups.contains(g.as_str());
            if !removed_locally && seen_groups.insert(g.clone()) {
                groups.push(g.clone());
            }
        }
        for g in &local.groups {
            if !base_groups.contains(g.as_str()) && seen_groups.insert(g.clone()) {
                groups.push(g.clone());
            }
        }
    }

    let local_order_changed = local.order != base.order || local.entry_order != base.entry_order;
    let remote_order_changed = remote.order != base.order || remote.entry_order != base.entry_order;
    let (order, entry_order) = match (local_order_changed, remote_order_changed) {
        (false, _) => (remote.order.clone(), remote.entry_order.clone()),
        (true, false) => (local.order.clone(), local.entry_order.clone()),
        (true, true) => {
            let base_order: HashSet<String> = base.order.iter().map(|s| s.to_ascii_lowercase()).collect();
            let mut order = local.order.clone();
            let mut seen_order: HashSet<String> = order.iter().map(|s| s.to_ascii_lowercase()).collect();
            for name in &remote.order {
                let lower = name.to_ascii_lowercase();
                if !base_order.contains(&lower) && seen_order.insert(lower) {
                    order.push(name.clone());
                }
            }
            let base_entries: HashSet<&(String, Option<String>)> = base.entry_order.iter().collect();
            let mut entry_order = local.entry_order.clone();
            let mut seen_entries: HashSet<(String, Option<String>)> = entry_order.iter().cloned().collect();
            for entry in &remote.entry_order {
                if !base_entries.contains(entry) && seen_entries.insert(entry.clone()) {
                    entry_order.push(entry.clone());
                }
            }
            (order, entry_order)
        }
    };

    IndexFile { version: 1, groups, hidden_builtins, order, entry_order }
}

fn keyed_presets(items: &[StoredPreset]) -> Vec<((String, usize), &StoredPreset)> {
    let mut counts: HashMap<String, usize> = HashMap::new();
    items
        .iter()
        .map(|p| {
            let lower = p.name.to_ascii_lowercase();
            let occ = counts.entry(lower.clone()).or_default();
            let key = (lower, *occ);
            *occ += 1;
            (key, p)
        })
        .collect()
}

/// Three-way merge of a `.pcbrushes` group file: preserves additions, edits, and deletions from
/// both tabs and unions the `TipInfo` table for all surviving presets.
pub(super) fn merge_group(base: &GroupFile, local: &GroupFile, remote: &GroupFile) -> GroupFile {
    let base_keyed = keyed_presets(&base.presets);
    let local_keyed = keyed_presets(&local.presets);
    let remote_keyed = keyed_presets(&remote.presets);

    let base_map: HashMap<(String, usize), &StoredPreset> = base_keyed.into_iter().collect();
    let local_map: HashMap<(String, usize), &StoredPreset> = local_keyed.iter().cloned().collect();
    let remote_keys: HashSet<(String, usize)> = remote_keyed.iter().map(|(k, _)| k.clone()).collect();

    let mut merged = Vec::new();
    for (key, remote_p) in &remote_keyed {
        if let Some(base_p) = base_map.get(key) {
            match local_map.get(key) {
                None => {
                    // Deleted locally; honor the deletion.
                }
                Some(local_p) if *local_p != *base_p => merged.push((*local_p).clone()),
                Some(_) => merged.push((*remote_p).clone()),
            }
        } else {
            // Added remotely.
            merged.push((*remote_p).clone());
        }
    }
    for (key, local_p) in &local_keyed {
        if !base_map.contains_key(key) && (!remote_keys.contains(key) || remote.presets.iter().all(|rp| rp != *local_p)) {
            merged.push((*local_p).clone());
        }
    }

    let mut tips: BTreeMap<String, TipInfo> = BTreeMap::new();
    for p in &merged {
        for h in p.tips.hashes() {
            if let Some(info) = local.tips.get(h).or_else(|| remote.tips.get(h)).or_else(|| base.tips.get(h)) {
                tips.insert(h.clone(), info.clone());
            }
        }
    }

    let group = if !local.group.is_empty() {
        local.group.clone()
    } else if !remote.group.is_empty() {
        remote.group.clone()
    } else {
        base.group.clone()
    };

    GroupFile { format: GROUP_FORMAT.into(), version: 1, group, presets: merged, tips, current_names: true }
}

/// Three-way merge of `patterns.json` entries (keyed by unique pattern `id`).
pub(super) fn merge_pattern_entries(base: &[PatternEntry], local: &[PatternEntry], remote: &[PatternEntry]) -> Vec<PatternEntry> {
    let base_map: HashMap<&str, &PatternEntry> = base.iter().map(|e| (e.id.as_str(), e)).collect();
    let local_map: HashMap<&str, &PatternEntry> = local.iter().map(|e| (e.id.as_str(), e)).collect();
    let remote_map: HashMap<&str, &PatternEntry> = remote.iter().map(|e| (e.id.as_str(), e)).collect();

    let base_ids: HashSet<&str> = base_map.keys().copied().collect();
    let local_ids: HashSet<&str> = local_map.keys().copied().collect();
    let local_reordered = local_ids == base_ids && local != base;

    let mut merged = Vec::new();
    let mut seen = HashSet::new();

    if local_reordered {
        for l in local {
            if let Some(r) = remote_map.get(l.id.as_str()) {
                let pick = if base_map.get(l.id.as_str()).is_some_and(|b| *b != l) { l } else { *r };
                if seen.insert(pick.id.clone()) {
                    merged.push(pick.clone());
                }
            }
        }
        for r in remote {
            if !base_map.contains_key(r.id.as_str()) && seen.insert(r.id.clone()) {
                merged.push(r.clone());
            }
        }
        return merged;
    }

    for r in remote {
        if let Some(base_e) = base_map.get(r.id.as_str()) {
            match local_map.get(r.id.as_str()) {
                None => {}
                Some(local_e) if *local_e != *base_e => {
                    if seen.insert(local_e.id.clone()) {
                        merged.push((*local_e).clone());
                    }
                }
                Some(_) if seen.insert(r.id.clone()) => merged.push(r.clone()),
                Some(_) => {}
            }
        } else if seen.insert(r.id.clone()) {
            merged.push(r.clone());
        }
    }
    for l in local {
        if !base_map.contains_key(l.id.as_str()) && seen.insert(l.id.clone()) {
            merged.push(l.clone());
        }
    }
    merged
}

type ActionKey = (String, Option<String>, usize);

fn keyed_actions(items: &[crate::actions_cmds::Action]) -> Vec<(ActionKey, &crate::actions_cmds::Action)> {
    let mut counts: HashMap<(String, Option<String>), usize> = HashMap::new();
    items
        .iter()
        .map(|a| {
            let k = (a.name.clone(), a.set.clone());
            let occ = counts.entry(k.clone()).or_default();
            let key = (k.0, k.1, *occ);
            *occ += 1;
            (key, a)
        })
        .collect()
}

/// Three-way merge of `actions.json`: preserves set and action additions, edits, and deletions
/// across two sessions sharing one backend.
pub(super) fn merge_actions(base: &ActionsFile, local: &ActionsFile, remote: &ActionsFile) -> ActionsFile {
    let base_sets: HashSet<&str> = base.sets.iter().map(String::as_str).collect();
    let local_sets: HashSet<&str> = local.sets.iter().map(String::as_str).collect();

    let mut sets = Vec::new();
    let mut seen_sets = HashSet::new();
    for s in &remote.sets {
        let removed_locally = base_sets.contains(s.as_str()) && !local_sets.contains(s.as_str());
        if !removed_locally && seen_sets.insert(s.clone()) {
            sets.push(s.clone());
        }
    }
    for s in &local.sets {
        if !base_sets.contains(s.as_str()) && seen_sets.insert(s.clone()) {
            sets.push(s.clone());
        }
    }

    let base_keyed = keyed_actions(&base.actions);
    let local_keyed = keyed_actions(&local.actions);
    let remote_keyed = keyed_actions(&remote.actions);

    let base_map: HashMap<ActionKey, &crate::actions_cmds::Action> = base_keyed.into_iter().collect();
    let local_map: HashMap<ActionKey, &crate::actions_cmds::Action> = local_keyed.iter().cloned().collect();
    let remote_keys: HashSet<ActionKey> = remote_keyed.iter().map(|(k, _)| k.clone()).collect();

    let mut actions = Vec::new();
    for (key, remote_a) in &remote_keyed {
        if let Some(base_a) = base_map.get(key) {
            match local_map.get(key) {
                None => {}
                Some(local_a) if *local_a != *base_a => actions.push((*local_a).clone()),
                Some(_) => actions.push((*remote_a).clone()),
            }
        } else {
            actions.push((*remote_a).clone());
        }
    }
    for (key, local_a) in &local_keyed {
        if !base_map.contains_key(key) && (!remote_keys.contains(key) || remote.actions.iter().all(|ra| ra != *local_a)) {
            actions.push((*local_a).clone());
        }
    }

    ActionsFile::new(actions, sets)
}

fn merge_type_styles(base: &StylesFile, local: &StylesFile, remote: &StylesFile) -> StylesFile {
    let mut character = merge_named_styles(&base.character, &local.character, &remote.character, |s| s.name.to_ascii_lowercase());
    let mut next_char_id = character.iter().map(|s| s.id).max().unwrap_or(0);
    let mut used_char_ids = HashSet::new();
    for s in &mut character {
        if !used_char_ids.insert(s.id) {
            next_char_id = next_char_id.saturating_add(1);
            s.id = next_char_id;
            used_char_ids.insert(s.id);
        }
    }

    let mut paragraph = merge_named_styles(&base.paragraph, &local.paragraph, &remote.paragraph, |s| s.name.to_ascii_lowercase());
    let mut next_para_id = paragraph.iter().map(|s| s.id).max().unwrap_or(0);
    let mut used_para_ids = HashSet::new();
    for s in &mut paragraph {
        if !used_para_ids.insert(s.id) {
            next_para_id = next_para_id.saturating_add(1);
            s.id = next_para_id;
            used_para_ids.insert(s.id);
        }
    }

    StylesFile { format: type_styles::FORMAT.into(), version: 1, character, paragraph }
}

fn merge_named_styles<T: Clone + PartialEq>(base: &[T], local: &[T], remote: &[T], key: impl Fn(&T) -> String) -> Vec<T> {
    let base_map: HashMap<String, &T> = base.iter().map(|s| (key(s), s)).collect();
    let local_map: HashMap<String, &T> = local.iter().map(|s| (key(s), s)).collect();
    let mut merged = Vec::new();
    let mut seen = HashSet::new();
    for r in remote {
        let k = key(r);
        if let Some(b) = base_map.get(&k) {
            match local_map.get(&k) {
                None => {}
                Some(l) if *l != *b => {
                    if seen.insert(k) {
                        merged.push((*l).clone());
                    }
                }
                Some(_) if seen.insert(k) => merged.push(r.clone()),
                Some(_) => {}
            }
        } else if seen.insert(k) {
            merged.push(r.clone());
        }
    }
    for l in local {
        let k = key(l);
        if !base_map.contains_key(&k) && seen.insert(k) {
            merged.push(l.clone());
        }
    }
    merged
}

pub(super) fn parse_group_file(bytes: &[u8]) -> Result<GroupFile, String> {
    let g = serde_json::from_slice::<GroupFile>(bytes).map_err(|e| e.to_string())?;
    if g.format != GROUP_FORMAT {
        Err(format!("unknown format `{}`", g.format))
    } else if g.version != 1 {
        Err(format!("unsupported version {}", g.version))
    } else if g.group.len() > MAX_GROUP_NAME_BYTES {
        Err(format!("group name of {} bytes (limit {MAX_GROUP_NAME_BYTES})", g.group.len()))
    } else if g.presets.len() > MAX_PRESETS_PER_GROUP {
        Err(format!("{} presets (limit {MAX_PRESETS_PER_GROUP})", g.presets.len()))
    } else {
        Ok(g)
    }
}

fn empty_group_file() -> GroupFile {
    GroupFile { format: GROUP_FORMAT.into(), version: 1, group: String::new(), presets: Vec::new(), tips: BTreeMap::new(), current_names: true }
}

/// Three-way merge a whole-record preset file given its last-committed `base` bytes, this tab's
/// `local` bytes, and the newer `remote` bytes from storage.
///
/// Returns `Ok(Some(bytes))` for the merged record, `Ok(None)` when the merged record is empty and
/// should be removed (for example a group with no remaining presets), or `Err` when `remote` is
/// unreadable/corrupt or the merged record exceeds store limits (so storage is never overwritten).
pub fn merge_record_bytes(name: &str, base: Option<&[u8]>, local: Option<&[u8]>, remote: Option<&[u8]>) -> Result<Option<Vec<u8>>, String> {
    if name == INDEX_FILE {
        let base_ix = match base {
            Some(b) => serde_json::from_slice::<IndexFile>(b).unwrap_or_default(),
            None => IndexFile::default(),
        };
        let local_ix = match local {
            Some(b) => serde_json::from_slice::<IndexFile>(b).map_err(|e| format!("{INDEX_FILE}: {e}"))?,
            None => IndexFile::default(),
        };
        let remote_ix = match remote {
            Some(b) => serde_json::from_slice::<IndexFile>(b).map_err(|e| format!("{INDEX_FILE}: {e}"))?,
            None => IndexFile::default(),
        };
        let merged = merge_index(&base_ix, &local_ix, &remote_ix);
        return merged.encode().map(Some);
    }

    if name == PATTERNS_FILE {
        let base_entries = match base {
            Some(b) => patterns::parse_index(b).unwrap_or_default(),
            None => Vec::new(),
        };
        let local_entries = match local {
            Some(b) => patterns::parse_index(b)?,
            None => Vec::new(),
        };
        let remote_entries = match remote {
            Some(b) => patterns::parse_index(b)?,
            None => Vec::new(),
        };
        let merged = merge_pattern_entries(&base_entries, &local_entries, &remote_entries);
        if merged.len() > MAX_PATTERNS {
            return Err("patterns: index count limit exceeded".into());
        }
        return patterns::encode_index(&merged).map(Some);
    }

    if name == ACTIONS_FILE {
        let parse = |b: &[u8]| -> Result<ActionsFile, String> {
            let text = std::str::from_utf8(b).map_err(|e| format!("{ACTIONS_FILE}: {e}"))?;
            ActionsFile::from_json(text).map_err(|e| format!("{ACTIONS_FILE}: {e}"))
        };
        let empty = || ActionsFile::new(Vec::new(), Vec::new());
        let base_file = match base {
            Some(b) => parse(b).unwrap_or_else(|_| empty()),
            None => empty(),
        };
        let local_file = match local {
            Some(b) => parse(b)?,
            None => empty(),
        };
        let remote_file = match remote {
            Some(b) => parse(b)?,
            None => empty(),
        };
        let merged = merge_actions(&base_file, &local_file, &remote_file);
        let bytes = merged.to_json().map_err(|e| e.to_string())?.into_bytes();
        if bytes.len() as u64 > MAX_ACTIONS_BYTES {
            return Err(format!("actions: the action list is too large to save ({} MB limit)", MAX_ACTIONS_BYTES >> 20));
        }
        return Ok(Some(bytes));
    }

    if name == TYPE_STYLES_FILE {
        let empty = StylesFile { format: type_styles::FORMAT.into(), version: 1, character: Vec::new(), paragraph: Vec::new() };
        let base_file = match base {
            Some(b) => type_styles::parse_file(b).unwrap_or_else(|_| empty.clone()),
            None => empty.clone(),
        };
        let local_file = match local {
            Some(b) => type_styles::parse_file(b)?,
            None => empty.clone(),
        };
        let remote_file = match remote {
            Some(b) => type_styles::parse_file(b)?,
            None => empty,
        };
        let merged = merge_type_styles(&base_file, &local_file, &remote_file);
        if merged.character.len().max(merged.paragraph.len()) > MAX_TYPE_STYLES {
            return Err(format!("{TYPE_STYLES_FILE}: style limit ({MAX_TYPE_STYLES}) exceeded"));
        }
        return type_styles::encode_file(&merged).map(Some);
    }

    if !name.contains('/') && name.ends_with(&format!(".{GROUP_EXT}")) {
        let base_g = match base {
            Some(b) => parse_group_file(b).unwrap_or_else(|_| empty_group_file()),
            None => empty_group_file(),
        };
        let local_g = match local {
            Some(b) => parse_group_file(b)?,
            None => empty_group_file(),
        };
        let remote_g = match remote {
            Some(b) => parse_group_file(b)?,
            None => empty_group_file(),
        };
        let merged = merge_group(&base_g, &local_g, &remote_g);
        if merged.presets.is_empty() {
            return Ok(None);
        }
        if merged.presets.len() > MAX_PRESETS_PER_GROUP {
            return Err(format!("{} presets (limit {MAX_PRESETS_PER_GROUP})", merged.presets.len()));
        }
        let bytes = serde_json::to_vec(&merged).map_err(|e| e.to_string())?;
        if bytes.len() as u64 > MAX_GROUP_BYTES {
            return Err(format!("the group is too large to save ({} MB limit)", MAX_GROUP_BYTES >> 20));
        }
        return Ok(Some(bytes));
    }

    // Content-addressed / per-item binary assets (tips/*.pctip, pattern-*.pat):
    // prefer keeping data over deleting an asset another tab may still reference.
    Ok(local.or(remote).map(Vec::from))
}

/// Extract all tip and preview hashes referenced by a `.pcbrushes` group file.
/// Returns `None` if the bytes are not a valid group file.
pub fn group_referenced_tips(bytes: &[u8]) -> Option<HashSet<String>> {
    let g = parse_group_file(bytes).ok()?;
    let mut hashes = HashSet::new();
    for p in &g.presets {
        for h in p.tips.hashes() {
            hashes.insert(h.clone());
            if let Some(info) = g.tips.get(h) {
                hashes.insert(info.preview.clone());
            }
        }
    }
    Some(hashes)
}
