//! Synchronous engine boundary for asynchronous browser storage. No browser handles cross the
//! engine's `Send` boundary. Byte buffers are shared with the single in-flight transaction.
use photocraft_engine::actions_cmds::ActionsExt;
use photocraft_engine::prefs::SavedPrefsExt;
use photocraft_engine::preset_store::PresetStoreExt;
use photocraft_engine::presets::PresetsExt;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, MutexGuard};

use photocraft_engine::{
    Session,
    actions_cmds::{ActionState, ActionsFile, is_action_key},
    preset_store::{
        self, ACTIONS_FILE, INDEX_FILE, MAX_ACTIONS_BYTES, MAX_GROUP_BYTES, MAX_GROUPS, MAX_INDEX_BYTES, MAX_PATTERN_BYTES, MAX_PATTERNS_BYTES,
        MAX_PRESETS_PER_GROUP, MAX_STORE_BYTES, MAX_TIP_BYTES, MAX_TYPE_STYLES_BYTES, PATTERNS_FILE, PresetBackend, TYPE_STYLES_FILE, group_referenced_tips,
        merge_record_bytes,
    },
};
use serde_json::{Value, json};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ActionKeys(BTreeMap<String, String>, BTreeMap<String, Vec<String>>);

impl ActionKeys {
    pub fn from_preferences(prefs: &photocraft_engine::prefs::Preferences) -> Self {
        Self(
            prefs.shortcuts.iter().filter(|(key, _)| is_action_key(key)).map(|(key, value)| (key.clone(), value.clone())).collect(),
            prefs.alternate_shortcuts.iter().filter(|(key, _)| is_action_key(key)).map(|(key, value)| (key.clone(), value.clone())).collect(),
        )
    }

    pub fn from_legacy(prefs: &Value) -> Self {
        Self(
            action_entries(prefs, "shortcuts").filter_map(|(key, value)| Some((key.clone(), value.as_str()?.into()))).collect(),
            action_entries(prefs, "alternateShortcuts").filter_map(|(key, value)| Some((key.clone(), serde_json::from_value(value.clone()).ok()?))).collect(),
        )
    }

    pub fn encode(&self) -> Result<Vec<u8>, String> {
        serde_json::to_vec(&(&self.0, &self.1)).map_err(|e| e.to_string())
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, String> {
        let (primary, alternate) = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
        let keys = Self(primary, alternate);
        if !keys.0.keys().chain(keys.1.keys()).all(|key| is_action_key(key)) {
            return Err("Invalid browser Action shortcuts".into());
        }
        Ok(keys)
    }

    pub fn overlay(&self, prefs: &mut Value) -> Result<(), String> {
        replace_action_keys(prefs, &json!({"shortcuts": self.0, "alternateShortcuts": self.1}))
    }
}

fn action_entries<'a>(prefs: &'a Value, section: &str) -> impl Iterator<Item = (&'a String, &'a Value)> {
    prefs.get(section).and_then(Value::as_object).into_iter().flatten().filter(|(key, _)| is_action_key(key))
}

/// Keep the pre-migration Action keys in localStorage while ordinary preferences are saved.
pub fn replace_action_keys(prefs: &mut Value, source: &Value) -> Result<(), String> {
    let object = prefs.as_object_mut().ok_or("Invalid browser preferences")?;
    for section in ["shortcuts", "alternateShortcuts"] {
        let bindings = object.entry(section).or_insert_with(|| json!({}));
        let bindings = bindings.as_object_mut().ok_or("Invalid browser shortcut map")?;
        bindings.retain(|key, _| !is_action_key(key));
        bindings.extend(action_entries(source, section).map(|(key, value)| (key.clone(), value.clone())));
    }
    Ok(())
}

pub struct ActionWrite {
    pub base: u64,
    pub revision: u64,
    pub definitions: Option<Arc<[u8]>>,
    pub keys: ActionKeys,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileEntry {
    pub base: u64,
    pub revision: u64,
    pub bytes: Option<Arc<[u8]>>,
}

#[derive(Clone, Debug, Default)]
pub struct RemoteSnapshot {
    pub files: BTreeMap<String, Arc<[u8]>>,
    pub revisions: BTreeMap<String, u64>,
}

pub enum Batch {
    Files(BTreeMap<String, FileEntry>),
    Actions(ActionWrite),
}

#[derive(Debug)]
pub enum WriteError {
    Aborted(String),
    Stale(String),
    Uncertain(String),
    Blocked(String),
}

impl WriteError {
    pub fn message(&self) -> &str {
        match self {
            Self::Aborted(message) | Self::Stale(message) | Self::Uncertain(message) | Self::Blocked(message) => message,
        }
    }
}

impl From<String> for WriteError {
    fn from(message: String) -> Self {
        Self::Aborted(message)
    }
}

pub enum ActionRecovery {
    Reopen,
    Preserve,
}

pub enum SaveWarning {
    Actions(String, Option<ActionRecovery>),
    Presets(String),
}

/// Three sampled images per preset (tip, dual tip, texture), plus group/index/action/pattern/type style records.
pub const MAX_RECORDS: usize = MAX_GROUPS + MAX_PRESETS_PER_GROUP * 3 + 4;
const MAX_STALE_RETRIES: u8 = 4;

#[derive(Default)]
struct State {
    files: BTreeMap<String, Arc<[u8]>>,
    file_revisions: BTreeMap<String, u64>,
    committed_base: BTreeMap<String, Option<Arc<[u8]>>>,
    pending_remote: Option<RemoteSnapshot>,
    stale_retries: u8,
    bytes: u64,
    dirty: BTreeSet<String>,
    writing: bool,
    unavailable: bool,
    actions_unsynced: bool,
    action_quarantine: Option<String>,
    action_error: Option<WriteError>,
    action_revision: u64,
    committed_keys: ActionKeys,
    current_keys: ActionKeys,
    error: Option<String>,
    rejected: BTreeMap<String, String>,
    merge_rejected: BTreeMap<String, String>,
    preserve_tips: bool,
}

#[derive(Clone, Default)]
pub struct Bridge(Arc<Mutex<State>>);

pub fn session(backend: Bridge) -> (Session, Vec<String>) {
    let mut session = Session::new();
    let opened = preset_store::open(Box::new(backend.clone()));
    if opened.store.actions_load_failed() {
        backend.quarantine_actions("Browser Actions definitions could not be loaded".into());
    }
    // An unreadable group may reference any tip, including one shared with a good group.
    // Keep all tips until the damaged library can be recovered; unrelated edits still save.
    backend.state().preserve_tips = !opened.warnings.is_empty();
    let warnings = session.attach_preset_store(opened);
    (session, warnings)
}

/// Check metadata before copying a browser record into Rust memory.
pub fn record_limit(name: &str) -> Result<u64, String> {
    let leaf = name.strip_prefix("tips/").unwrap_or(name);
    if leaf.is_empty() || leaf.len() > 128 || leaf.starts_with('.') || !leaf.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '_' | '-' | '.')) {
        return Err("invalid preset record name".into());
    }
    match name {
        INDEX_FILE => Ok(MAX_INDEX_BYTES),
        ACTIONS_FILE => Ok(MAX_ACTIONS_BYTES),
        PATTERNS_FILE => Ok(MAX_PATTERNS_BYTES),
        TYPE_STYLES_FILE => Ok(MAX_TYPE_STYLES_BYTES),
        _ if name.starts_with("tips/") && leaf.ends_with(".pctip") => Ok(MAX_TIP_BYTES),
        _ if !name.contains('/') && name.ends_with(".pcbrushes") => Ok(MAX_GROUP_BYTES),
        _ if !name.contains('/') && name.starts_with("pattern-") && name.ends_with(".pat") => Ok(MAX_PATTERN_BYTES),
        _ => Err("unknown preset record type".into()),
    }
}

impl Bridge {
    fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn insert(s: &mut State, name: &str, bytes: &[u8]) -> Result<(), String> {
        if bytes.len() as u64 > record_limit(name)? {
            return Err(format!("{name}: preset record too large"));
        }
        let old = s.files.get(name).map_or(0, |b| b.len() as u64);
        let size = s.bytes.saturating_sub(old).saturating_add(bytes.len() as u64);
        if size > MAX_STORE_BYTES || (!s.files.contains_key(name) && s.files.len() >= MAX_RECORDS) {
            return Err("browser preset store is full".into());
        }
        s.files.insert(name.to_string(), Arc::from(bytes));
        s.bytes = size;
        Ok(())
    }

    pub fn load(&self, name: &str, bytes: Vec<u8>) -> Result<(), String> {
        self.load_with_revision(name, 0, Some(bytes))
    }

    pub fn load_with_revision(&self, name: &str, revision: u64, bytes: Option<Vec<u8>>) -> Result<(), String> {
        record_limit(name)?;
        let mut s = self.state();
        if let Some(bytes) = bytes {
            Self::insert(&mut s, name, &bytes)?;
        }
        if name != ACTIONS_FILE {
            s.file_revisions.insert(name.to_string(), revision);
        }
        Ok(())
    }

    pub fn load_action_keys(&self, revision: u64, keys: ActionKeys) {
        let mut s = self.state();
        s.action_revision = revision;
        s.committed_keys = keys.clone();
        s.current_keys = keys;
    }

    pub fn committed_action_keys(&self) -> Option<ActionKeys> {
        let s = self.state();
        (s.action_quarantine.is_none() && s.action_revision != 0).then(|| s.committed_keys.clone())
    }

    pub fn quarantine_actions(&self, error: String) {
        let mut s = self.state();
        s.action_quarantine.get_or_insert(error);
        s.committed_keys = ActionKeys::default();
        s.current_keys = ActionKeys::default();
    }

    pub fn stage_action_keys(&self, keys: ActionKeys) {
        self.state().current_keys = keys;
    }

    pub fn verify_action_definitions(&self, actions: &ActionState) {
        let mut s = self.state();
        s.actions_unsynced = match s.files.get(ACTIONS_FILE) {
            Some(bytes) => {
                !std::str::from_utf8(bytes).ok().and_then(|text| ActionsFile::from_json(text).ok()).is_some_and(|file| file == actions.list.to_file())
            }
            None => !(actions.list.actions().is_empty() && actions.list.sets().is_empty()),
        };
    }

    pub fn begin(&self) -> Option<Batch> {
        let mut s = self.state();
        if s.writing || s.unavailable || s.pending_remote.is_some() {
            return None;
        }
        // A stale or unconfirmed Action generation must not hold brush and pattern edits.
        if s.error.is_none() && s.dirty.iter().any(|name| name != ACTIONS_FILE) {
            let mut files = BTreeMap::new();
            for name in s.dirty.iter().filter(|name| name.as_str() != ACTIONS_FILE) {
                let base = s.file_revisions.get(name).copied().unwrap_or(0);
                let Some(revision) = base.checked_add(1) else {
                    s.error = Some("Browser preset revision limit reached".into());
                    return None;
                };
                files.insert(name.clone(), FileEntry { base, revision, bytes: s.files.get(name).cloned() });
            }
            s.dirty.retain(|name| name == ACTIONS_FILE);
            s.writing = true;
            return Some(Batch::Files(files));
        }
        // A refused definition write must never be paired with newer bindings and old definitions.
        if s.actions_unsynced
            || s.action_quarantine.is_some()
            || s.action_error.is_some()
            || s.rejected.contains_key(ACTIONS_FILE)
            || (!s.dirty.contains(ACTIONS_FILE) && s.current_keys == s.committed_keys)
        {
            return None;
        }
        let Some(revision) = s.action_revision.checked_add(1) else {
            s.action_error = Some(WriteError::Blocked("Browser Action revision limit reached".into()));
            return None;
        };
        s.dirty.remove(ACTIONS_FILE);
        s.writing = true;
        Some(Batch::Actions(ActionWrite { base: s.action_revision, revision, definitions: s.files.get(ACTIONS_FILE).cloned(), keys: s.current_keys.clone() }))
    }

    pub fn finish(&self, batch: Batch, result: Result<(), WriteError>) {
        let mut s = self.state();
        s.writing = false;
        match (batch, result) {
            (Batch::Files(files), Err(error)) => {
                // Requeue names, never old bytes: edits/deletes made during the write win.
                s.dirty.extend(files.into_keys());
                s.error = Some(error.message().into());
            }
            (Batch::Actions(_), Err(error)) => {
                s.dirty.insert(ACTIONS_FILE.into());
                s.action_error = Some(error);
            }
            (Batch::Actions(actions), Ok(())) => {
                s.action_revision = actions.revision;
                s.committed_keys = actions.keys;
            }
            (Batch::Files(files), Ok(())) => {
                for (name, entry) in files {
                    if entry.bytes.is_none() && name.starts_with("tips/") {
                        s.file_revisions.remove(&name);
                    } else {
                        s.file_revisions.insert(name.clone(), entry.revision);
                    }
                    s.merge_rejected.remove(&name);
                    if !s.dirty.contains(&name) {
                        s.committed_base.remove(&name);
                    } else {
                        s.committed_base.insert(name, entry.bytes);
                    }
                }
                s.stale_retries = 0;
            }
        }
    }

    /// Record a stale IndexedDB conflict on a `Batch::Files` write together with the fresh
    /// snapshot read back from storage. The next frame calls [`reconcile_remote`] to merge
    /// local changes onto the newer revisions and reload the live session.
    pub fn finish_stale_files(&self, batch: Batch, snapshot: Result<RemoteSnapshot, String>, message: String) {
        let mut s = self.state();
        s.writing = false;
        if let Batch::Files(files) = batch {
            s.dirty.extend(files.into_keys());
        }
        if s.stale_retries >= MAX_STALE_RETRIES {
            s.error = Some(message);
            return;
        }
        match snapshot {
            Ok(snap) => {
                s.stale_retries += 1;
                s.pending_remote = Some(snap);
            }
            Err(err) => {
                s.error = Some(err);
            }
        }
    }

    pub fn unavailable(&self, error: String) {
        let mut s = self.state();
        s.unavailable = true;
        s.error = Some(error);
    }

    pub fn retry(&self) {
        let mut s = self.state();
        if !s.unavailable {
            s.error = None;
            s.stale_retries = 0;
            // Requeue merge-rejected keys with their retained bases and revisions so a repaired
            // remote record triggers a normal CAS write/snapshot attempt on retry.
            let keys: Vec<String> = s.merge_rejected.keys().cloned().collect();
            for name in keys {
                if !s.dirty.contains(&name) && s.dirty.len() < MAX_RECORDS {
                    s.dirty.insert(name);
                }
            }
        }
        // An abort has no durable effect. Stale and uncertain writes require a fresh read.
        if matches!(s.action_error.as_ref(), Some(WriteError::Aborted(_))) {
            s.action_error = None;
        }
    }

    pub fn error(&self) -> Option<SaveWarning> {
        let s = self.state();
        s.rejected
            .iter()
            .next()
            .map(
                |(name, error)| {
                    if name == ACTIONS_FILE { SaveWarning::Actions(error.clone(), Some(ActionRecovery::Preserve)) } else { SaveWarning::Presets(error.clone()) }
                },
            )
            .or_else(|| s.merge_rejected.values().next().cloned().map(SaveWarning::Presets))
            .or_else(|| s.error.clone().map(SaveWarning::Presets))
            .or_else(|| {
                s.action_error.as_ref().map(|error| {
                    let recovery = match error {
                        WriteError::Aborted(_) => None,
                        WriteError::Stale(_) | WriteError::Uncertain(_) => Some(ActionRecovery::Reopen),
                        WriteError::Blocked(_) => Some(ActionRecovery::Preserve),
                    };
                    SaveWarning::Actions(error.message().to_owned(), recovery)
                })
            })
            .or_else(|| s.action_quarantine.clone().map(|error| SaveWarning::Actions(error, Some(ActionRecovery::Preserve))))
            .or_else(|| {
                s.actions_unsynced.then(|| SaveWarning::Actions("Browser Actions definitions could not be staged".into(), Some(ActionRecovery::Preserve)))
            })
    }

    pub fn unsaved(&self) -> bool {
        let s = self.state();
        s.writing
            || s.pending_remote.is_some()
            || s.actions_unsynced
            || !s.dirty.is_empty()
            || !s.rejected.is_empty()
            || !s.merge_rejected.is_empty()
            || s.current_keys != s.committed_keys
    }
}

/// Merge a pending remote snapshot (read after a stale IndexedDB write) with this tab's dirty
/// preset edits, update the bridge's revisions, and reload the live session so both tabs' changes
/// survive. Returns `true` when a pending snapshot was applied.
pub fn reconcile_remote(backend: &Bridge, session: &mut Session) -> bool {
    let snapshot = {
        let mut s = backend.state();
        s.pending_remote.take()
    };
    let Some(snapshot) = snapshot else {
        return false;
    };
    {
        let mut s = backend.state();
        let mut all_names: BTreeSet<String> = BTreeSet::new();
        for name in s.files.keys().chain(s.dirty.iter()).chain(s.committed_base.keys()).chain(snapshot.files.keys()).chain(snapshot.revisions.keys()) {
            if name.as_str() != ACTIONS_FILE {
                all_names.insert(name.clone());
            }
        }

        let mut merged_files: BTreeMap<String, Arc<[u8]>> = BTreeMap::new();
        if let Some(actions_bytes) = s.files.get(ACTIONS_FILE) {
            merged_files.insert(ACTIONS_FILE.to_string(), actions_bytes.clone());
        }
        let mut new_dirty: BTreeSet<String> = BTreeSet::new();
        if s.dirty.contains(ACTIONS_FILE) {
            new_dirty.insert(ACTIONS_FILE.to_string());
        }
        let mut new_committed_base: BTreeMap<String, Option<Arc<[u8]>>> = BTreeMap::new();
        let mut new_revisions = snapshot.revisions.clone();
        let mut new_merge_rejected: BTreeMap<String, String> = BTreeMap::new();
        let mut merge_error: Option<String> = None;
        let mut unreadable_group = false;

        for name in all_names {
            let local_dirty = s.dirty.contains(&name) || s.committed_base.contains_key(&name);
            let old_rev = s.file_revisions.get(&name).copied().unwrap_or(0);
            let remote_rev = snapshot.revisions.get(&name).copied().unwrap_or(0);
            let remote_bytes = snapshot.files.get(&name).cloned();
            let local_bytes = s.files.get(&name).cloned();
            let base_bytes = s.committed_base.get(&name).cloned().unwrap_or_else(|| local_bytes.clone());

            if !local_dirty {
                if let Some(bytes) = remote_bytes {
                    merged_files.insert(name, bytes);
                }
                continue;
            }
            if remote_rev == old_rev && remote_bytes == base_bytes {
                // This key did not change in another tab; keep our local edit or deletion.
                if let Some(bytes) = local_bytes {
                    merged_files.insert(name.clone(), bytes);
                }
                new_dirty.insert(name.clone());
                new_committed_base.insert(name, remote_bytes);
                continue;
            }
            match merge_record_bytes(&name, base_bytes.as_deref(), local_bytes.as_deref(), remote_bytes.as_deref()) {
                Ok(merged) => {
                    if merged.as_deref() == remote_bytes.as_deref() {
                        if let Some(bytes) = remote_bytes {
                            merged_files.insert(name, bytes);
                        }
                    } else {
                        if let Some(bytes) = merged {
                            merged_files.insert(name.clone(), Arc::from(bytes));
                        }
                        new_dirty.insert(name.clone());
                        new_committed_base.insert(name, remote_bytes);
                    }
                }
                Err(err) => {
                    // Never overwrite a corrupt or oversized remote record, and never discard the
                    // user's local edit: keep the local copy in memory, leave its revision at
                    // `old_rev` so IndexedDB will not overwrite the newer remote record, and mark
                    // the record merge-rejected so `unsaved()` stays true until a revision-checked
                    // write or later reconciliation succeeds.
                    if !name.contains('/') && name.ends_with(".pcbrushes") {
                        unreadable_group = true;
                    }
                    if let Some(bytes) = local_bytes {
                        merged_files.insert(name.clone(), bytes);
                    }
                    if old_rev != 0 {
                        new_revisions.insert(name.clone(), old_rev);
                    } else {
                        new_revisions.remove(&name);
                    }
                    new_committed_base.insert(name.clone(), base_bytes);
                    new_merge_rejected.insert(name, err.clone());
                    merge_error.get_or_insert(err);
                }
            }
        }

        // Protect any tip file scheduled for deletion if a remotely merged group still references
        // it, or if any group file is unreadable and could reference any tip.
        let mut referenced_tips: BTreeSet<String> = BTreeSet::new();
        for (name, bytes) in &merged_files {
            if !name.contains('/') && name.ends_with(".pcbrushes") {
                if let Some(hashes) = group_referenced_tips(bytes) {
                    referenced_tips.extend(hashes);
                } else {
                    unreadable_group = true;
                }
            }
        }
        if unreadable_group {
            s.preserve_tips = true;
        }
        let restore_tips: Vec<String> = new_dirty
            .iter()
            .filter(|name| {
                name.starts_with("tips/")
                    && !merged_files.contains_key(*name)
                    && (unreadable_group
                        || name.strip_prefix("tips/").and_then(|leaf| leaf.strip_suffix(".pctip")).is_some_and(|hash| referenced_tips.contains(hash)))
            })
            .cloned()
            .collect();
        for tip_key in restore_tips {
            if let Some(bytes) = snapshot.files.get(&tip_key) {
                merged_files.insert(tip_key.clone(), bytes.clone());
            }
            new_dirty.remove(&tip_key);
            new_committed_base.remove(&tip_key);
        }

        let total_bytes: u64 = merged_files.values().fold(0u64, |acc, b| acc.saturating_add(b.len() as u64));
        if total_bytes > MAX_STORE_BYTES || merged_files.len() > MAX_RECORDS {
            merge_error.get_or_insert_with(|| "browser preset store is full".into());
        } else {
            s.files = merged_files;
            s.bytes = total_bytes;
            s.dirty = new_dirty;
            s.committed_base = new_committed_base;
            s.file_revisions = new_revisions;
            // Replace merge rejections with only the keys that still failed to merge, while
            // preserving staging rejections in `s.rejected` for edits never accepted into `s.files`.
            s.merge_rejected = new_merge_rejected;
        }
        if let Some(err) = merge_error {
            s.error = Some(err);
        }
    }

    let opened = preset_store::open(Box::new(backend.clone()));
    if !opened.warnings.is_empty() {
        backend.state().preserve_tips = true;
    }
    let _ = session.reload_presets_from_backend(opened);
    true
}

impl PresetBackend for Bridge {
    fn list(&self) -> Result<Vec<(String, u64)>, String> {
        Ok(self.state().files.iter().map(|(k, b)| (k.clone(), b.len() as u64)).collect())
    }

    fn read(&self, name: &str, max: u64) -> Result<Vec<u8>, String> {
        let s = self.state();
        let bytes = s.files.get(name).ok_or_else(|| format!("{name}: not found"))?;
        if bytes.len() as u64 > max {
            return Err(format!("{name}: preset record too large"));
        }
        Ok(bytes.to_vec())
    }

    fn write(&self, name: &str, bytes: &[u8]) -> Result<(), String> {
        let mut s = self.state();
        if name == ACTIONS_FILE
            && let Some(error) = s.action_quarantine.clone()
        {
            s.rejected.insert(name.into(), error.clone());
            return Err(error);
        }
        if s.files.get(name).is_some_and(|old| old.as_ref() == bytes) {
            if name == ACTIONS_FILE {
                s.actions_unsynced = false;
            }
            s.rejected.remove(name);
            // Equality with a retained in-memory copy after a merge rejection is not proof of
            // persistence: keep `s.merge_rejected` intact until a revision-checked write or
            // reconciliation succeeds.
            return Ok(());
        }
        if !s.dirty.contains(name) && s.dirty.len() >= MAX_RECORDS {
            let e = "too many pending preset records".to_string();
            s.rejected.insert(name.to_string(), e.clone());
            return Err(e);
        }
        let prev = if name != ACTIONS_FILE && !s.committed_base.contains_key(name) { Some(s.files.get(name).cloned()) } else { None };
        if let Err(e) = Self::insert(&mut s, name, bytes) {
            s.rejected.insert(name.to_string(), e.clone());
            return Err(e);
        }
        if let Some(base) = prev {
            s.committed_base.insert(name.to_string(), base);
        }
        s.dirty.insert(name.to_string());
        if name == ACTIONS_FILE {
            s.actions_unsynced = false;
        }
        // This current replacement resolves only its own omitted edit. Pending transactions
        // still keep unsaved() true; Retry or an older successful batch cannot clear it.
        s.rejected.remove(name);
        Ok(())
    }

    fn compare_and_swap_batch(&self, writes: &[preset_store::CasWrite<'_>]) -> Result<(), preset_store::CasError> {
        let mut s = self.state();
        for w in writes {
            let limit = record_limit(w.name).map_err(preset_store::CasError::Failed)?;
            if w.bytes.len() as u64 > limit {
                let e = format!("{}: preset record too large", w.name);
                s.rejected.insert(w.name.to_string(), e.clone());
                return Err(preset_store::CasError::Failed(e));
            }
            if w.name == ACTIONS_FILE
                && let Some(error) = s.action_quarantine.clone()
            {
                s.rejected.insert(w.name.into(), error.clone());
                return Err(preset_store::CasError::Failed(error));
            }
        }
        let mut stale = false;
        let mut pending: Vec<&preset_store::CasWrite<'_>> = Vec::with_capacity(writes.len());
        let mut already_identical: Vec<&str> = Vec::new();
        for w in writes {
            let current = s.files.get(w.name);
            if current.is_some_and(|b| b.len() as u64 > w.max_read) {
                return Err(preset_store::CasError::Failed(format!("{}: preset record too large", w.name)));
            }
            let current_hash = current.map(|b| preset_store::record_hash(b));
            let already_target = current_hash == Some(preset_store::record_hash(w.bytes));
            if !already_target && current_hash != w.expected {
                stale = true;
            }
            if already_target {
                already_identical.push(w.name);
            } else {
                pending.push(w);
            }
        }
        if stale {
            return Err(preset_store::CasError::Stale(None));
        }
        // Validate capacity limits across all pending writes before mutating state so a rejected
        // companion file (such as a pattern preview) never leaves the primary file staged alone.
        let mut sim_bytes = s.bytes;
        let mut sim_files = s.files.len();
        let mut sim_dirty = s.dirty.len();
        let mut seen_new_files = BTreeSet::new();
        let mut seen_new_dirty = BTreeSet::new();
        let mut prev_sizes: BTreeMap<&str, u64> = BTreeMap::new();
        for w in &pending {
            if !s.dirty.contains(w.name) && seen_new_dirty.insert(w.name) {
                if sim_dirty >= MAX_RECORDS {
                    let e = "too many pending preset records".to_string();
                    s.rejected.insert(w.name.to_string(), e.clone());
                    return Err(preset_store::CasError::Failed(e));
                }
                sim_dirty += 1;
            }
            let old = prev_sizes.get(w.name).copied().unwrap_or_else(|| s.files.get(w.name).map_or(0, |b| b.len() as u64));
            let is_new_file = !s.files.contains_key(w.name) && seen_new_files.insert(w.name);
            let next_bytes = sim_bytes.saturating_sub(old).saturating_add(w.bytes.len() as u64);
            let next_files = sim_files + usize::from(is_new_file);
            if next_bytes > MAX_STORE_BYTES || next_files > MAX_RECORDS {
                let e = "browser preset store is full".to_string();
                s.rejected.insert(w.name.to_string(), e.clone());
                return Err(preset_store::CasError::Failed(e));
            }
            sim_bytes = next_bytes;
            sim_files = next_files;
            prev_sizes.insert(w.name, w.bytes.len() as u64);
        }
        for name in already_identical {
            if name == ACTIONS_FILE {
                s.actions_unsynced = false;
            }
            s.rejected.remove(name);
        }
        for w in pending {
            let prev = if w.name != ACTIONS_FILE && !s.committed_base.contains_key(w.name) { Some(s.files.get(w.name).cloned()) } else { None };
            let old = s.files.get(w.name).map_or(0, |b| b.len() as u64);
            s.files.insert(w.name.to_string(), Arc::from(w.bytes));
            s.bytes = s.bytes.saturating_sub(old).saturating_add(w.bytes.len() as u64);
            if let Some(base) = prev {
                s.committed_base.insert(w.name.to_string(), base);
            }
            s.dirty.insert(w.name.to_string());
            if w.name == ACTIONS_FILE {
                s.actions_unsynced = false;
            }
            s.rejected.remove(w.name);
        }
        Ok(())
    }

    fn remove(&self, name: &str) -> Result<(), String> {
        record_limit(name)?;
        let mut s = self.state();
        if name == ACTIONS_FILE
            && let Some(error) = s.action_quarantine.clone()
        {
            s.rejected.insert(name.into(), error.clone());
            return Err(error);
        }
        if s.preserve_tips && name.starts_with("tips/") {
            s.rejected.remove(name);
            return Ok(());
        }
        if !s.dirty.contains(name) && s.dirty.len() >= MAX_RECORDS {
            let e = "too many pending preset records".to_string();
            s.rejected.insert(name.to_string(), e.clone());
            return Err(e);
        }
        if let Some(bytes) = s.files.remove(name) {
            if name != ACTIONS_FILE && !s.committed_base.contains_key(name) {
                s.committed_base.insert(name.to_string(), Some(bytes.clone()));
            }
            s.bytes = s.bytes.saturating_sub(bytes.len() as u64);
            s.dirty.insert(name.to_string());
        }
        s.rejected.remove(name);
        Ok(())
    }

    // Intentionally inherits `PresetBackend::remove_tips_if_groups_unchanged`'s default `Ok(None)`
    // deferral: `Bridge` holds only this tab's local staging cache and `Batch::Files` checks
    // revisions only for dirty keys, so synchronous tip deletion cannot be atomically coordinated
    // against untouched or newly created `.pcbrushes` group files committed by another tab.
}

#[cfg(test)]
mod tests {
    use super::*;
    use craft_psd::abr::{AbrSample, LegacyBrush, LegacyTip, write_v12};
    use serde_json::json;

    fn action_batch(batch: &Batch) -> &ActionWrite {
        let Batch::Actions(action) = batch else { panic!("expected an Actions transaction") };
        action
    }

    fn file_batch(batch: &Batch) -> &BTreeMap<String, FileEntry> {
        let Batch::Files(files) = batch else { panic!("expected an ordinary preset transaction") };
        files
    }

    #[test]
    fn action_pair_acknowledges_only_the_completed_snapshot() {
        let bridge = Bridge::default();
        let legacy = ActionKeys::from_legacy(&json!({"shortcuts":{"actions.play:Target":"F6","edit.fill":"F7"}}));
        let replacement = ActionKeys::default();
        bridge.load_action_keys(0, legacy.clone());
        assert!(!bridge.unsaved());
        bridge.write(ACTIONS_FILE, b"new library").unwrap();
        bridge.stage_action_keys(replacement.clone());
        let batch = bridge.begin().unwrap();
        let action = action_batch(&batch);
        assert_eq!((action.base, action.revision), (0, 1));
        assert_eq!(action.definitions.as_deref(), Some(&b"new library"[..]));
        assert_eq!(action.keys, replacement);
        assert!(bridge.unsaved());
        bridge.finish(batch, Err(WriteError::Aborted("transaction failed".into())));
        assert!(bridge.unsaved());
        assert_eq!(bridge.committed_action_keys(), None);
        bridge.retry();
        let batch = bridge.begin().unwrap();
        bridge.write(ACTIONS_FILE, b"newer library").unwrap();
        bridge.stage_action_keys(legacy.clone());
        bridge.finish(batch, Ok(()));
        assert_eq!(bridge.committed_action_keys(), Some(replacement));
        let batch = bridge.begin().unwrap();
        let action = action_batch(&batch);
        assert_eq!((action.base, action.revision), (1, 2));
        assert_eq!(action.definitions.as_deref(), Some(&b"newer library"[..]));
        assert_eq!(action.keys, legacy);
        bridge.finish(batch, Ok(()));
        assert!(!bridge.unsaved());
    }

    #[test]
    fn authoritative_action_keys_clear_stale_legacy_values_only() {
        let legacy = json!({
            "shortcuts":{"actions.play:Target":"F6", "edit.fill":"F7"},
            "alternateShortcuts":{"actions.play:Target":["F3"], "edit.fill":["F8"]},
            "shortcutSets":{"Mine":{"shortcuts":{"edit.fill":"F5"}}},
        });
        let mut prefs = legacy.clone();
        let cleared = ActionKeys::decode(&ActionKeys::default().encode().unwrap()).unwrap();
        assert!(ActionKeys::decode(br#"[{"edit.fill":"F6"},{}]"#).is_err());
        cleared.overlay(&mut prefs).unwrap();
        assert_eq!(prefs["shortcuts"], json!({"edit.fill":"F7"}));
        assert_eq!(prefs["alternateShortcuts"], json!({"edit.fill":["F8"]}));
        assert_eq!(prefs["shortcutSets"], legacy["shortcutSets"]);
        replace_action_keys(&mut prefs, &legacy).unwrap();
        assert_eq!(prefs, legacy);

        let mut session = Session::new();
        session.load_prefs_json(&legacy.to_string()).unwrap();
        let bridge = Bridge::default();
        bridge.stage_action_keys(ActionKeys::from_preferences(session.prefs()));
        let batch = bridge.begin().unwrap();
        assert_eq!(action_batch(&batch).keys, ActionKeys::from_legacy(&legacy));
        bridge.finish(batch, Ok(()));
    }

    #[test]
    fn unmatched_definitions_cannot_commit_new_keys() {
        let bridge = Bridge::default();
        let mut actions = ActionState::default();
        actions.list.push(photocraft_engine::actions_cmds::Action::new("New action", Vec::new())).unwrap();
        bridge.verify_action_definitions(&actions);
        bridge.stage_action_keys(ActionKeys::from_legacy(&json!({"shortcuts":{"actions.play:New action":"F6"}})));
        bridge.write("index.json", b"unrelated").unwrap();
        let batch = bridge.begin().unwrap();
        assert!(file_batch(&batch).contains_key("index.json"));
        bridge.finish(batch, Ok(()));
        assert!(bridge.unsaved());
        assert!(bridge.begin().is_none());
    }

    #[test]
    fn stale_or_uncertain_actions_do_not_block_ordinary_presets() {
        for error in [WriteError::Stale("stale".into()), WriteError::Uncertain("unknown commit".into())] {
            let reason = error.message().to_owned();
            let bridge = Bridge::default();
            bridge.load_action_keys(5, ActionKeys::default());
            bridge.write(ACTIONS_FILE, b"local actions").unwrap();
            bridge.write(INDEX_FILE, b"ordinary index").unwrap();
            let batch = bridge.begin().unwrap();
            assert_eq!(file_batch(&batch).len(), 1);
            bridge.finish(batch, Ok(()));
            let batch = bridge.begin().unwrap();
            assert_eq!(action_batch(&batch).base, 5);
            bridge.write(INDEX_FILE, b"new brush index").unwrap();
            bridge.write(PATTERNS_FILE, b"new patterns").unwrap();
            bridge.finish(batch, Err(error));
            bridge.retry();
            let batch = bridge.begin().unwrap();
            assert_eq!(file_batch(&batch)[INDEX_FILE].bytes.as_deref(), Some(&b"new brush index"[..]));
            assert_eq!(file_batch(&batch)[PATTERNS_FILE].bytes.as_deref(), Some(&b"new patterns"[..]));
            bridge.finish(batch, Ok(()));
            assert!(bridge.unsaved(), "the Action intent is still pending");
            assert!(bridge.begin().is_none(), "retry must wait for a fresh Action generation");
            assert!(matches!(bridge.error(), Some(SaveWarning::Actions(message, Some(ActionRecovery::Reopen))) if message == reason));
        }
    }

    #[test]
    fn exhausted_action_revisions_warn_to_preserve_actions_without_promising_a_reopen_fix() {
        let bridge = Bridge::default();
        bridge.load_action_keys(u64::MAX, ActionKeys::default());
        bridge.write(ACTIONS_FILE, b"local actions").unwrap();
        assert!(bridge.begin().is_none());
        assert!(matches!(bridge.error(), Some(SaveWarning::Actions(_, Some(ActionRecovery::Preserve)))));
        bridge.retry();
        assert!(bridge.begin().is_none());
    }

    #[test]
    fn malformed_paired_definitions_quarantine_only_actions() {
        let bridge = Bridge::default();
        let (mut seed, _) = session(bridge.clone());
        import(&mut seed);
        bridge.finish(bridge.begin().unwrap(), Ok(()));
        let malformed = b"damaged Action definitions";
        bridge.load(ACTIONS_FILE, malformed.to_vec()).unwrap();
        let keys = ActionKeys::from_legacy(&json!({"shortcuts":{"actions.play:Target":"F6"}}));
        bridge.load_action_keys(2, keys.clone());
        let (session, warnings) = session(bridge.clone());
        assert!(!warnings.is_empty());
        assert!(session.actions().list.actions().is_empty());
        assert!(session.tools.presets.iter().any(|preset| preset.name == "Browser seam brush"));
        assert_eq!(bridge.committed_action_keys(), None);
        assert_eq!(bridge.read(ACTIONS_FILE, 1024).unwrap(), malformed);
        assert!(bridge.write(ACTIONS_FILE, b"would overwrite damaged data").is_err());
        assert!(matches!(bridge.error(), Some(SaveWarning::Actions(_, Some(ActionRecovery::Preserve)))));
        assert!(bridge.remove(ACTIONS_FILE).is_err());
        bridge.stage_action_keys(keys);
        bridge.write(INDEX_FILE, b"unrelated index").unwrap();
        let batch = bridge.begin().unwrap();
        assert_eq!(file_batch(&batch)[INDEX_FILE].bytes.as_deref(), Some(&b"unrelated index"[..]));
        bridge.finish(batch, Ok(()));
        assert!(bridge.begin().is_none());
    }

    fn import(s: &mut Session) {
        let abr = write_v12(
            2,
            &[LegacyBrush {
                name: "Browser seam brush".into(),
                spacing: 25,
                anti_alias: true,
                tip: LegacyTip::Sampled(AbrSample { id: String::new(), width: 6, height: 4, depth: 8, data: vec![255; 24] }),
            }],
            false,
        )
        .unwrap();
        s.execute("brush.presets.importAbr", json!({"data": photocraft_paint::tile::b64_encode(&abr), "group": "Browser samples"})).unwrap();
    }

    #[test]
    fn browser_session_reloads_imported_tip_settings_group_and_order() {
        let backend = Bridge::default();
        let (mut first, _) = session(backend.clone());
        import(&mut first);
        let (second, warnings) = session(backend);
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(first.tools.presets, second.tools.presets);
    }
    #[test]
    fn pending_writes_coalesce_and_only_one_transaction_runs() {
        let b = Bridge::default();
        b.write("index.json", b"one").unwrap();
        b.write("index.json", b"two").unwrap();
        let batch = b.begin().unwrap();
        assert_eq!(file_batch(&batch).get("index.json").unwrap().bytes.as_deref(), Some(&b"two"[..]));
        b.remove("index.json").unwrap();
        assert!(b.begin().is_none());
        assert!(b.unsaved());
        b.finish(batch, Ok(()));
        let batch = b.begin().unwrap();
        assert!(file_batch(&batch).get("index.json").unwrap().bytes.is_none());
        b.finish(batch, Ok(()));
        assert!(!b.unsaved());
    }

    #[test]
    fn failed_transaction_retains_latest_writes_until_explicit_retry() {
        let b = Bridge::default();
        b.write("index.json", b"old").unwrap();
        let batch = b.begin().unwrap();
        b.write("index.json", b"new").unwrap();
        b.finish(batch, Err(WriteError::Aborted("QuotaExceededError".into())));
        assert!(b.unsaved());
        assert!(matches!(b.error(), Some(SaveWarning::Presets(message)) if message == "QuotaExceededError"));
        assert!(b.begin().is_none());
        b.retry();
        let batch = b.begin().unwrap();
        assert_eq!(file_batch(&batch).get("index.json").unwrap().bytes.as_deref(), Some(&b"new"[..]));
        b.finish(batch, Ok(()));
        assert!(!b.unsaved());
        assert!(b.error().is_none());
    }

    #[test]
    fn browser_deletion_and_reordering_survive_reload() {
        let b = Bridge::default();
        let (mut s, _) = session(b.clone());
        import(&mut s);
        let deleted = s.tools.presets[0].name.clone();
        s.execute("brush.presets.delete", json!({"name": deleted})).unwrap();
        s.execute("brush.presets.moveGroup", json!({"group":"Browser samples", "index":0})).unwrap();
        let persisted = b.begin().unwrap();
        let restored = Bridge::default();
        for (key, value) in file_batch(&persisted) {
            if let Some(bytes) = &value.bytes {
                restored.load_with_revision(key, value.revision, Some(bytes.to_vec())).unwrap();
            }
        }
        b.finish(persisted, Ok(()));
        let (loaded, warnings) = session(restored);
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(s.tools.presets, loaded.tools.presets);
        s.execute("brush.presets.delete", json!({"name":"Browser seam brush"})).unwrap();
        let (loaded, _) = session(b);
        assert_eq!(s.tools.presets, loaded.tools.presets);
    }

    #[test]
    fn corrupt_record_is_skipped_with_warning_and_kept_for_recovery() {
        let b = Bridge::default();
        b.load("bad.pcbrushes", b"corrupt".to_vec()).unwrap();
        let (s, warnings) = session(b.clone());
        assert_eq!(s.tools.presets, Session::new().tools.presets);
        assert!(warnings.iter().any(|w| w.contains("bad.pcbrushes")));
        assert_eq!(b.read("bad.pcbrushes", 100).unwrap(), b"corrupt");
    }

    #[test]
    fn rejects_invalid_and_oversized_records_before_copying() {
        assert!(record_limit("../index.json").is_err());
        assert!(record_limit("unknown.bin").is_err());
        assert_eq!(record_limit("index.json").unwrap(), MAX_INDEX_BYTES);
        assert_eq!(record_limit("tips/a.pctip").unwrap(), MAX_TIP_BYTES);
        assert_eq!(record_limit(TYPE_STYLES_FILE).unwrap(), MAX_TYPE_STYLES_BYTES);
        let b = Bridge::default();
        b.load("index.json", b"initial".to_vec()).unwrap();
        assert!(!b.unsaved(), "hydration is not a user edit");
        assert!(b.read("index.json", 2).is_err());
        assert!(b.write("index.json", &vec![0; MAX_INDEX_BYTES as usize + 1]).is_err());
        assert!(b.error().is_some());
        b.retry();
        assert!(b.error().is_some(), "staging errors cannot be cleared by retrying older writes");
        assert_eq!(b.read("index.json", 100).unwrap(), b"initial");
    }

    #[test]
    fn accepted_replacement_resolves_only_its_own_staging_rejection() {
        let b = Bridge::default();
        b.load("index.json", b"initial".to_vec()).unwrap();
        let oversized = vec![0; MAX_INDEX_BYTES as usize + 1];
        assert!(b.write("index.json", &oversized).is_err());
        b.retry();
        assert!(b.error().is_some(), "retrying older bytes cannot save the rejected edit");
        b.write("index.json", b"repaired").unwrap();
        assert!(b.unsaved(), "accepted replacement still needs its transaction");
        b.finish(b.begin().unwrap(), Ok(()));
        assert!(b.error().is_none());
        assert!(!b.unsaved());
        assert_eq!(b.read("index.json", 100).unwrap(), b"repaired");

        assert!(b.write("index.json", &oversized).is_err());
        assert!(b.write("other.pcbrushes", &vec![0; MAX_GROUP_BYTES as usize + 1]).is_err());
        b.write("index.json", b"repaired").unwrap();
        assert!(b.error().is_some(), "an unchanged accepted record cannot clear another record's rejection");
        assert!(b.unsaved());
        b.remove("other.pcbrushes").unwrap();
        assert!(b.error().is_none());
        assert!(!b.unsaved(), "discarding the rejected absent record resolves its pending edit");
    }

    #[test]
    fn older_successful_transaction_does_not_resolve_an_omitted_edit() {
        let b = Bridge::default();
        b.write("index.json", b"older").unwrap();
        let older = b.begin().unwrap();
        assert!(b.write("index.json", &vec![0; MAX_INDEX_BYTES as usize + 1]).is_err());
        b.finish(older, Ok(()));
        assert!(b.error().is_some());
        assert!(b.unsaved());
        b.write("index.json", b"older").unwrap();
        assert!(b.error().is_none(), "explicitly restoring the already saved bytes resolves the omitted edit");
        assert!(!b.unsaved());
    }

    #[test]
    fn denied_storage_keeps_imports_in_memory_and_marks_them_unsaved() {
        let b = Bridge::default();
        b.unavailable("SecurityError".into());
        let (mut s, _) = session(b.clone());
        assert!(!b.unsaved(), "nothing is lost before the first change, so the web shell shows no banner");
        import(&mut s);
        assert!(s.tools.presets.iter().any(|p| p.name == "Browser seam brush"));
        assert!(b.unsaved());
        assert!(matches!(b.error(), Some(SaveWarning::Presets(message)) if message == "SecurityError"));
        assert!(b.begin().is_none());
    }
    #[test]
    fn corrupt_group_and_shared_tip_survive_unrelated_save_delete_and_reload() {
        let b = Bridge::default();
        let (mut s, _) = session(b.clone());
        import(&mut s);
        let tip = b.list().unwrap().into_iter().find(|(n, _)| n.starts_with("tips/")).unwrap().0;
        b.load("damaged.pcbrushes", b"recoverable broken group".to_vec()).unwrap();
        let (mut s, warnings) = session(b.clone());
        assert!(!warnings.is_empty());
        s.execute("brush.presets.save", json!({"name":"Unrelated brush"})).unwrap();
        s.execute("brush.presets.delete", json!({"name":"Browser seam brush"})).unwrap();
        assert_eq!(b.read("damaged.pcbrushes", 100).unwrap(), b"recoverable broken group");
        assert!(b.read(&tip, MAX_TIP_BYTES).is_ok());
        let (reloaded, warnings) = session(b.clone());
        assert!(!warnings.is_empty());
        assert!(reloaded.tools.presets.iter().any(|p| p.name == "Unrelated brush"));
        assert!(!reloaded.tools.presets.iter().any(|p| p.name == "Browser seam brush"));
        assert_eq!(b.read("damaged.pcbrushes", 100).unwrap(), b"recoverable broken group");
        assert!(b.read(&tip, MAX_TIP_BYTES).is_ok());
    }
    #[test]
    fn indexed_brush_store_coexists_with_imported_gradient_preferences() {
        use craft_psd::grd::{GrdColor, GrdGradient, GrdStop, write};
        let b = Bridge::default();
        let (mut s, _) = session(b.clone());
        import(&mut s);
        let data = write(&[GrdGradient {
            name: "Browser gradient".into(),
            noise: false,
            stops: vec![
                GrdStop { location: 0.0, midpoint: 0.5, color: GrdColor::Foreground },
                GrdStop { location: 1.0, midpoint: 0.5, color: GrdColor::Rgb([1.0, 0.0, 0.0]) },
            ],
            opacity: vec![(0.0, 1.0, 0.5), (1.0, 0.5, 0.5)],
        }]);
        s.execute("gradient.presets.importGrd", json!({"data":photocraft_paint::tile::b64_encode(&data),"group":"Browser gradients"})).unwrap();
        let prefs = s.prefs_to_json();
        let (mut loaded, _) = session(b);
        loaded.load_prefs_json(&prefs).unwrap();
        assert_eq!(loaded.tools.presets, s.tools.presets);
        assert_eq!(loaded.presets().gradients, s.presets().gradients);
        assert!(loaded.presets().gradients.iter().any(|g| g.name == "Browser gradients"));
    }

    type MockRecord = (u64, Option<Arc<[u8]>>);

    #[derive(Default)]
    struct MockIdb {
        records: BTreeMap<String, MockRecord>,
    }

    impl MockIdb {
        fn hydrate(&self) -> (Bridge, Session) {
            let bridge = Bridge::default();
            for (name, (rev, bytes)) in &self.records {
                bridge.load_with_revision(name, *rev, bytes.as_deref().map(Vec::from)).unwrap();
            }
            let (s, warnings) = session(bridge.clone());
            assert!(warnings.is_empty(), "{warnings:?}");
            (bridge, s)
        }

        fn snapshot(&self) -> RemoteSnapshot {
            let mut files = BTreeMap::new();
            let mut revisions = BTreeMap::new();
            for (name, (rev, bytes)) in &self.records {
                revisions.insert(name.clone(), *rev);
                if let Some(b) = bytes {
                    files.insert(name.clone(), b.clone());
                }
            }
            RemoteSnapshot { files, revisions }
        }

        fn commit(&mut self, batch: &Batch) -> Result<(), WriteError> {
            let Batch::Files(entries) = batch else {
                return Err(WriteError::Aborted("expected files batch".into()));
            };
            for (name, entry) in entries {
                let current_rev = self.records.get(name).map_or(0, |(rev, _)| *rev);
                if current_rev != entry.base {
                    return Err(WriteError::Stale("Presets changed in another tab.".into()));
                }
            }
            for (name, entry) in entries {
                if entry.bytes.is_none() && name.starts_with("tips/") {
                    self.records.remove(name);
                } else {
                    self.records.insert(name.clone(), (entry.revision, entry.bytes.clone()));
                }
            }
            Ok(())
        }

        fn flush(&mut self, bridge: &Bridge, s: &mut Session) -> usize {
            let mut conflicts = 0;
            for _ in 0..8 {
                reconcile_remote(bridge, s);
                let Some(batch) = bridge.begin() else {
                    break;
                };
                match self.commit(&batch) {
                    Ok(()) => bridge.finish(batch, Ok(())),
                    Err(WriteError::Stale(msg)) => {
                        conflicts += 1;
                        let snap = self.snapshot();
                        bridge.finish_stale_files(batch, Ok(snap), msg);
                    }
                    Err(err) => {
                        bridge.finish(batch, Err(err));
                        break;
                    }
                }
            }
            conflicts
        }
    }

    fn define_test_pattern(s: &mut Session, name: &str, color: &str) {
        s.execute("file.new", json!({"width": 8, "height": 8, "background": "transparent"})).unwrap();
        s.execute("edit.fill", json!({"color": color})).unwrap();
        s.execute("edit.definePattern", json!({"name": name})).unwrap();
    }

    #[test]
    fn two_tabs_sharing_indexed_store_merge_brush_deletions_and_additions() {
        let mut idb = MockIdb::default();
        let (seed_bridge, mut seed) = idb.hydrate();
        import(&mut seed);
        seed.execute("brush.presets.save", json!({"name": "Seed brush"})).unwrap();
        assert_eq!(idb.flush(&seed_bridge, &mut seed), 0);

        // Open two tabs from the same IndexedDB state.
        let (bridge_a, mut tab_a) = idb.hydrate();
        let (bridge_b, mut tab_b) = idb.hydrate();

        let builtin_a = tab_a.tools.presets.iter().find(|p| p.builtin).unwrap().name.clone();
        let builtin_b = tab_b.tools.presets.iter().filter(|p| p.builtin).nth(1).unwrap().name.clone();

        // Tab A deletes a built-in brush and "Seed brush", and adds "Tab A brush".
        tab_a.execute("brush.presets.delete", json!({"name": builtin_a})).unwrap();
        tab_a.execute("brush.presets.delete", json!({"name": "Seed brush"})).unwrap();
        tab_a.execute("brush.presets.save", json!({"name": "Tab A brush"})).unwrap();
        assert_eq!(idb.flush(&bridge_a, &mut tab_a), 0);

        // Tab B (stale!) deletes a different built-in brush and adds "Tab B brush" to the same group.
        tab_b.execute("brush.presets.delete", json!({"name": builtin_b})).unwrap();
        tab_b.execute("brush.presets.save", json!({"name": "Tab B brush"})).unwrap();
        let conflicts = idb.flush(&bridge_b, &mut tab_b);
        assert!(conflicts >= 1, "stale tab B write must be detected by revision CAS");
        assert!(!bridge_b.unsaved());
        assert!(bridge_b.error().is_none());

        // Both Tab B's live session and a freshly reopened tab must retain BOTH tabs' edits.
        let (_, tab_c) = idb.hydrate();
        for s in [&tab_b, &tab_c] {
            assert!(!s.tools.presets.iter().any(|p| p.name == builtin_a), "Tab A's deleted built-in must not come back");
            assert!(!s.tools.presets.iter().any(|p| p.name == builtin_b), "Tab B's deleted built-in must stay deleted");
            assert!(!s.tools.presets.iter().any(|p| p.name == "Seed brush"), "Tab A's deleted preset must not come back");
            assert!(s.tools.presets.iter().any(|p| p.name == "Browser seam brush"));
            assert!(s.tools.presets.iter().any(|p| p.name == "Tab A brush"), "Tab A's added preset must survive");
            assert!(s.tools.presets.iter().any(|p| p.name == "Tab B brush"), "Tab B's added preset must be saved");
        }
    }

    #[test]
    fn two_tabs_sharing_indexed_store_merge_pattern_deletions_and_additions() {
        let mut idb = MockIdb::default();
        let (seed_bridge, mut seed) = idb.hydrate();
        define_test_pattern(&mut seed, "Alpha", "#101010");
        define_test_pattern(&mut seed, "Beta", "#202020");
        assert_eq!(idb.flush(&seed_bridge, &mut seed), 0);

        let (bridge_a, mut tab_a) = idb.hydrate();
        let (bridge_b, mut tab_b) = idb.hydrate();

        // Tab A deletes "Alpha" and defines "Gamma".
        tab_a.execute("pattern.delete", json!({"pattern": "Alpha"})).unwrap();
        define_test_pattern(&mut tab_a, "Gamma", "#303030");
        assert_eq!(idb.flush(&bridge_a, &mut tab_a), 0);

        // Tab B (stale!) defines "Delta".
        define_test_pattern(&mut tab_b, "Delta", "#404040");
        let conflicts = idb.flush(&bridge_b, &mut tab_b);
        assert!(conflicts >= 1, "stale patterns.json write must be detected by revision CAS");
        assert!(!bridge_b.unsaved());
        assert!(bridge_b.error().is_none());

        let (_, tab_c) = idb.hydrate();
        for s in [&tab_b, &tab_c] {
            let names: Vec<&str> = s.patterns.items.iter().map(|p| p.name.as_str()).collect();
            assert!(!names.contains(&"Alpha"), "Tab A's deleted pattern must not come back: {names:?}");
            assert!(names.contains(&"Beta"), "{names:?}");
            assert!(names.contains(&"Gamma"), "Tab A's added pattern must survive: {names:?}");
            assert!(names.contains(&"Delta"), "Tab B's added pattern must be saved: {names:?}");
        }
    }

    #[test]
    fn stale_conflict_against_corrupt_remote_record_does_not_overwrite_it() {
        let mut idb = MockIdb::default();
        let (bridge, mut tab) = idb.hydrate();
        // Remote storage holds a newer, corrupt patterns.json.
        let corrupt: Arc<[u8]> = Arc::from(&b"{corrupt"[..]);
        idb.records.insert(PATTERNS_FILE.into(), (2, Some(corrupt.clone())));

        define_test_pattern(&mut tab, "Local", "#505050");
        let batch = bridge.begin().unwrap();
        let err = idb.commit(&batch).unwrap_err();
        assert!(matches!(err, WriteError::Stale(_)));
        bridge.finish_stale_files(batch, Ok(idb.snapshot()), err.message().into());
        assert!(reconcile_remote(&bridge, &mut tab));
        assert!(matches!(bridge.error(), Some(SaveWarning::Presets(_))));
        assert!(bridge.unsaved(), "local edit must remain unsaved when remote record is corrupt");
        assert!(tab.patterns.items.iter().any(|p| p.name == "Local"), "local pattern edit must not be discarded");
        assert_eq!(idb.records[PATTERNS_FILE].1.as_ref(), Some(&corrupt), "corrupt remote record must never be overwritten");
        // Retrying clears transient `error`, but rejected local edit must stay unsaved and reported.
        bridge.retry();
        assert!(bridge.unsaved(), "rejected corrupt-remote edit must stay unsaved after retry");
        assert!(matches!(bridge.error(), Some(SaveWarning::Presets(_))));
    }

    #[test]
    fn unreadable_group_during_reconcile_cancels_tip_deletions_and_preserves_tips() {
        let mut idb = MockIdb::default();
        let tip = "tips/feedface.pctip";
        let tip_bytes: Arc<[u8]> = Arc::from(&b"tip bytes"[..]);
        idb.records.insert(tip.into(), (1, Some(tip_bytes.clone())));

        let (bridge, mut tab) = idb.hydrate();
        assert!(!bridge.state().preserve_tips);
        // Another tab corrupts a group file and updates index.json to force a stale conflict.
        idb.records.insert("other.pcbrushes".into(), (1, Some(Arc::from(&b"{not valid json"[..]))));
        idb.records.insert(INDEX_FILE.into(), (2, Some(Arc::from(&b"{\"version\":1}"[..]))));

        bridge.write(INDEX_FILE, b"{\"version\":1,\"groups\":[]}").unwrap();
        bridge.remove(tip).unwrap();
        let batch = bridge.begin().unwrap();
        let err = idb.commit(&batch).unwrap_err();
        assert!(matches!(err, WriteError::Stale(_)));
        bridge.finish_stale_files(batch, Ok(idb.snapshot()), err.message().into());

        assert!(reconcile_remote(&bridge, &mut tab));
        assert!(bridge.read(tip, MAX_TIP_BYTES).is_ok(), "pending tip deletion must be cancelled when any group is unreadable");
        assert!(bridge.state().preserve_tips, "preserve_tips must be enabled when any group is unreadable");
        // Subsequent tip removals must be ignored while preserve_tips is active.
        bridge.remove(tip).unwrap();
        assert!(bridge.read(tip, MAX_TIP_BYTES).is_ok(), "preserve_tips must block subsequent tip deletions");
    }

    #[test]
    fn deleted_tip_can_be_recreated_without_spurious_stale_conflict() {
        let mut idb = MockIdb::default();
        let (bridge, mut tab) = idb.hydrate();
        let tip = "tips/deadbeef.pctip";
        bridge.write(tip, b"tip bytes").unwrap();
        assert_eq!(idb.flush(&bridge, &mut tab), 0);
        assert!(idb.records.contains_key(tip));

        // Deleting a tip removes its key from IndexedDB (no tombstone), so its revision resets to 0.
        bridge.remove(tip).unwrap();
        assert_eq!(idb.flush(&bridge, &mut tab), 0);
        assert!(!idb.records.contains_key(tip));

        // Recreating the same content-addressed tip must send base 0 and commit with zero conflicts.
        bridge.write(tip, b"tip bytes").unwrap();
        let batch = bridge.begin().unwrap();
        assert_eq!(file_batch(&batch)[tip].base, 0);
        assert!(idb.commit(&batch).is_ok());
        bridge.finish(batch, Ok(()));
        assert!(!bridge.unsaved());
        assert!(bridge.error().is_none());
    }

    #[test]
    fn two_tabs_sharing_indexed_store_merge_type_styles() {
        use photocraft_doc::TextStyles;
        use photocraft_doc::text_styles::{CharacterStyleDef, ParagraphStyleDef};

        let make_styles = |name: &str| TextStyles {
            character: vec![CharacterStyleDef { id: 1, name: name.into(), attrs: json!({"size_pt": 18.0}).as_object().unwrap().clone() }],
            paragraph: vec![ParagraphStyleDef {
                id: 1,
                name: name.into(),
                para_attrs: json!({"align": "Left"}).as_object().unwrap().clone(),
                char_attrs: json!({"size_pt": 18.0}).as_object().unwrap().clone(),
            }],
            ..Default::default()
        };

        let mut idb = MockIdb::default();
        let (seed_bridge, mut seed) = idb.hydrate();
        seed.preset_store().unwrap().write_type_styles(&make_styles("Base")).unwrap();
        assert_eq!(idb.flush(&seed_bridge, &mut seed), 0);

        let (bridge_a, mut tab_a) = idb.hydrate();
        let (bridge_b, mut tab_b) = idb.hydrate();

        let mut styles_a = tab_a.preset_store().unwrap().read_type_styles().unwrap();
        styles_a.character.push(make_styles("From A").character.remove(0));
        tab_a.preset_store().unwrap().write_type_styles(&styles_a).unwrap();
        assert_eq!(idb.flush(&bridge_a, &mut tab_a), 0);

        let mut styles_b = tab_b.preset_store().unwrap().read_type_styles().unwrap();
        styles_b.character.push(make_styles("From B").character.remove(0));
        tab_b.preset_store().unwrap().write_type_styles(&styles_b).unwrap();
        let conflicts = idb.flush(&bridge_b, &mut tab_b);
        assert!(conflicts >= 1, "stale type-styles.json write must be detected by revision CAS");
        assert!(!bridge_b.unsaved());
        assert!(bridge_b.error().is_none());

        let (_, tab_c) = idb.hydrate();
        let merged = tab_c.preset_store().unwrap().read_type_styles().unwrap();
        let names: Vec<&str> = merged.character.iter().map(|s| s.name.as_str()).collect();
        assert!(names.contains(&"Base"), "{names:?}");
        assert!(names.contains(&"From A"), "Tab A's type style must survive: {names:?}");
        assert!(names.contains(&"From B"), "Tab B's type style must be saved: {names:?}");
    }

    #[test]
    fn identical_write_keeps_merge_rejection_and_reconcile_clears_it_preserving_staging_rejections() {
        let mut idb = MockIdb::default();
        let (bridge, mut tab) = idb.hydrate();
        let corrupt: Arc<[u8]> = Arc::from(&b"{corrupt"[..]);
        idb.records.insert(PATTERNS_FILE.into(), (2, Some(corrupt)));

        define_test_pattern(&mut tab, "Local", "#505050");
        let batch = bridge.begin().unwrap();
        let err = idb.commit(&batch).unwrap_err();
        assert!(matches!(err, WriteError::Stale(_)));
        bridge.finish_stale_files(batch, Ok(idb.snapshot()), err.message().into());
        assert!(reconcile_remote(&bridge, &mut tab));
        assert!(bridge.unsaved());
        assert!(matches!(bridge.error(), Some(SaveWarning::Presets(_))));

        // Finding 1: rewriting identical bytes to the retained unpersisted copy must NOT clear
        // the merge rejection or mark the store saved.
        let retained = bridge.read(PATTERNS_FILE, MAX_PATTERNS_BYTES).unwrap();
        bridge.write(PATTERNS_FILE, &retained).unwrap();
        bridge.retry();
        assert!(bridge.unsaved(), "identical write to merge-rejected record must stay unsaved");
        assert!(matches!(bridge.error(), Some(SaveWarning::Presets(_))));

        // Stage an unrelated oversized write so `s.rejected` holds a staging rejection.
        let oversized = vec![b'x'; MAX_TYPE_STYLES_BYTES as usize + 1];
        assert!(bridge.write(TYPE_STYLES_FILE, &oversized).is_err());

        // Finding 2: repair the remote `patterns.json` and trigger reconciliation; the resolved
        // merge rejection must clear while the unrelated staging rejection stays preserved.
        let valid_remote: Arc<[u8]> = Arc::from(&b"{\"version\":1,\"patterns\":[]}"[..]);
        idb.records.insert(PATTERNS_FILE.into(), (3, Some(valid_remote)));
        idb.records.insert(INDEX_FILE.into(), (2, Some(Arc::from(&b"{\"version\":1}"[..]))));
        bridge.write(INDEX_FILE, b"{\"version\":1,\"groups\":[]}").unwrap();
        let batch = bridge.begin().unwrap();
        let err = idb.commit(&batch).unwrap_err();
        assert!(matches!(err, WriteError::Stale(_)));
        bridge.finish_stale_files(batch, Ok(idb.snapshot()), err.message().into());
        assert!(reconcile_remote(&bridge, &mut tab));

        assert!(bridge.state().merge_rejected.is_empty(), "resolved merge rejection must be cleared after clean reconciliation");
        assert!(bridge.state().rejected.contains_key(TYPE_STYLES_FILE), "unrelated staging rejection must be preserved across reconciliation");
        assert!(bridge.unsaved(), "staging rejection and merged dirty edits must still keep unsaved() true");

        // Flush the cleanly merged edits and resolve the staging rejection -> fully saved.
        bridge.retry();
        assert_eq!(idb.flush(&bridge, &mut tab), 0);
        bridge.remove(TYPE_STYLES_FILE).unwrap();
        assert_eq!(idb.flush(&bridge, &mut tab), 0);
        assert!(!bridge.unsaved(), "store should be clean once merge and staging rejections are resolved");
        assert!(bridge.error().is_none());
    }

    #[test]
    fn mutable_pattern_conflict_rejects_local_replacement_without_overwriting_remote() {
        let mut idb = MockIdb::default();
        let (seed_bridge, mut seed) = idb.hydrate();
        define_test_pattern(&mut seed, "Shared", "#101010");
        let pat_id = seed.patterns.items.iter().find(|p| p.name == "Shared").unwrap().id.clone();
        assert_eq!(idb.flush(&seed_bridge, &mut seed), 0);

        let pat_key = idb.records.keys().find(|k| k.starts_with("pattern-") && k.ends_with(".pat")).unwrap().clone();
        let (bridge_a, mut tab_a) = idb.hydrate();
        let (bridge_b, mut tab_b) = idb.hydrate();

        // Helper to replace the existing pattern's pixels with the same ID.
        let replace_pixels = |s: &mut Session, color: &str| {
            s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
            s.execute("edit.fill", json!({"color": color})).unwrap();
            s.execute("edit.definePattern", json!({"name": "tmp"})).unwrap();
            let mut p = s.patterns.items.pop().unwrap();
            p.id = pat_id.clone();
            p.name = "Shared".into();
            let idx = s.patterns.items.iter().position(|x| x.id == pat_id).unwrap();
            s.patterns.items[idx] = p;
            s.patterns.stored.remove(&pat_id);
            s.patterns.pixels_rev = s.patterns.pixels_rev.wrapping_add(1);
            s.sync_preset_store();
        };

        // Tab A replaces the shared pattern's pixels and flushes to IndexedDB (rev 2).
        replace_pixels(&mut tab_a, "#ff0000");
        assert_eq!(idb.flush(&bridge_a, &mut tab_a), 0);
        let (remote_rev, remote_bytes) = idb.records[&pat_key].clone();
        assert_eq!(remote_rev, 2);

        // Tab B (stale at rev 1) replaces the same pattern with different pixels.
        replace_pixels(&mut tab_b, "#00ff00");
        let local_bytes = bridge_b.read(&pat_key, MAX_PATTERN_BYTES).unwrap();
        let batch = bridge_b.begin().unwrap();
        let err = idb.commit(&batch).unwrap_err();
        assert!(matches!(err, WriteError::Stale(_)));
        bridge_b.finish_stale_files(batch, Ok(idb.snapshot()), err.message().into());
        assert!(reconcile_remote(&bridge_b, &mut tab_b));

        // Conflicting replacement must be merge-rejected: remote asset preserved in IndexedDB,
        // local pixels retained in memory, and base revision NOT advanced to remote_rev.
        assert!(bridge_b.state().merge_rejected.contains_key(&pat_key), "conflicting pattern asset must be merge-rejected");
        assert!(bridge_b.unsaved());
        assert!(matches!(bridge_b.error(), Some(SaveWarning::Presets(_))));
        assert_eq!(bridge_b.state().file_revisions.get(&pat_key).copied(), Some(1), "revision must stay at old_rev, not adopt remote_rev");
        assert_eq!(bridge_b.read(&pat_key, MAX_PATTERN_BYTES).unwrap(), local_bytes, "local pixels must be retained in memory");
        assert_eq!(idb.records[&pat_key].1, remote_bytes, "remote pattern asset in IndexedDB must not be overwritten");

        // Even after Retry, committing must still fail stale against rev 2 instead of overwriting Tab A.
        bridge_b.retry();
        let retry_batch = bridge_b.begin().expect("retry must requeue merge-rejected pattern key");
        assert_eq!(file_batch(&retry_batch)[&pat_key].base, 1);
        assert!(matches!(idb.commit(&retry_batch), Err(WriteError::Stale(_))));
        assert_eq!(idb.records[&pat_key].1, remote_bytes, "retry must still preserve remote pattern asset");
    }

    #[test]
    fn retry_requeues_merge_rejected_keys_so_repaired_remote_record_commits() {
        let mut idb = MockIdb::default();
        let (bridge, mut tab) = idb.hydrate();
        let corrupt: Arc<[u8]> = Arc::from(&b"{corrupt"[..]);
        idb.records.insert(PATTERNS_FILE.into(), (2, Some(corrupt)));

        define_test_pattern(&mut tab, "Local", "#505050");
        let batch = bridge.begin().unwrap();
        let err = idb.commit(&batch).unwrap_err();
        assert!(matches!(err, WriteError::Stale(_)));
        bridge.finish_stale_files(batch, Ok(idb.snapshot()), err.message().into());
        assert!(reconcile_remote(&bridge, &mut tab));
        assert!(bridge.state().merge_rejected.contains_key(PATTERNS_FILE));
        // Flush any non-rejected dirty keys (the new pattern asset) so only the merge-rejected
        // record remains unpersisted and `dirty` becomes empty.
        bridge.state().error = None;
        let asset_batch = bridge.begin().unwrap();
        assert!(!file_batch(&asset_batch).contains_key(PATTERNS_FILE));
        idb.commit(&asset_batch).unwrap();
        bridge.finish(asset_batch, Ok(()));
        assert!(bridge.state().dirty.is_empty(), "dirty set is empty while patterns.json is merge-rejected");
        assert!(bridge.unsaved());

        // Repair the corrupt remote record in IndexedDB, then call Retry.
        idb.records.insert(PATTERNS_FILE.into(), (3, Some(Arc::from(&b"{\"version\":1,\"patterns\":[]}"[..]))));
        bridge.retry();
        assert!(bridge.state().dirty.contains(PATTERNS_FILE), "retry must requeue merge-rejected key into dirty");
        assert!(idb.flush(&bridge, &mut tab) >= 1, "retry must trigger stale snapshot reconciliation against repaired remote");
        assert!(bridge.state().merge_rejected.is_empty(), "merge rejection must clear after reconciling repaired remote");
        assert!(!bridge.unsaved());
        assert!(bridge.error().is_none());

        let (_, reopened) = idb.hydrate();
        assert!(reopened.patterns.items.iter().any(|p| p.name == "Local"), "local pattern must be persisted after retry");
    }

    #[test]
    fn compare_and_swap_batch_rejects_atomically_without_staging_primary() {
        let bridge = Bridge::default();
        // Fill the store to MAX_RECORDS - 1 so adding `full` alone would fit, while adding
        // `full` + `preview` exceeds MAX_RECORDS.
        for i in 0..(MAX_RECORDS - 1) {
            bridge.load(&format!("filler-{i}.pcbrushes"), vec![0xABu8; 8]).unwrap();
        }
        let full = vec![1u8; 64];
        let preview = vec![2u8; 64];
        let writes = [
            preset_store::CasWrite { name: "pattern-0001.pat", expected: None, max_read: MAX_PATTERN_BYTES, bytes: &full },
            preset_store::CasWrite { name: "pattern-0001.preview.pat", expected: None, max_read: MAX_PATTERN_BYTES, bytes: &preview },
        ];
        assert!(matches!(bridge.compare_and_swap_batch(&writes), Err(preset_store::CasError::Failed(_))));
        assert!(bridge.read("pattern-0001.pat", MAX_PATTERN_BYTES).is_err(), "primary file must NOT be staged when companion exceeds store capacity");
        assert!(bridge.read("pattern-0001.preview.pat", MAX_PATTERN_BYTES).is_err(), "preview file must NOT be staged");
        assert!(bridge.begin().is_none(), "no partial batch may be flushed to IndexedDB after atomic rejection");

        // Also reject a batch whose target record exceeds its per-record limit (e.g. index.json).
        let fresh = Bridge::default();
        let oversized_index = vec![b' '; (MAX_INDEX_BYTES + 1) as usize];
        let oversized = [preset_store::CasWrite { name: INDEX_FILE, expected: None, max_read: MAX_INDEX_BYTES, bytes: &oversized_index }];
        assert!(matches!(fresh.compare_and_swap_batch(&oversized), Err(preset_store::CasError::Failed(_))));
        assert!(fresh.read(INDEX_FILE, MAX_INDEX_BYTES).is_err(), "oversized target must not be staged");
    }

    #[test]
    fn two_tabs_defer_tip_deletion_when_other_tab_adds_reference_in_known_group() {
        let make_abr = |name: &str, fill: u8| {
            let abr = write_v12(
                2,
                &[LegacyBrush {
                    name: name.into(),
                    spacing: 25,
                    anti_alias: true,
                    tip: LegacyTip::Sampled(AbrSample { id: String::new(), width: 6, height: 4, depth: 8, data: vec![fill; 24] }),
                }],
                false,
            )
            .unwrap();
            photocraft_paint::tile::b64_encode(&abr)
        };

        let mut idb = MockIdb::default();
        let (seed_bridge, mut seed) = idb.hydrate();
        seed.execute("brush.presets.importAbr", json!({"data": make_abr("InA", 200), "group": "GroupA"})).unwrap();
        seed.execute("brush.presets.importAbr", json!({"data": make_abr("Other", 50), "group": "GroupB"})).unwrap();
        assert_eq!(idb.flush(&seed_bridge, &mut seed), 0);

        let shared_tips: Vec<String> = idb.records.keys().filter(|k| k.starts_with("tips/")).cloned().collect();
        assert!(!shared_tips.is_empty());

        let (bridge_a, mut tab_a) = idb.hydrate();
        let (bridge_b, mut tab_b) = idb.hydrate();

        // Tab B adds a preset referencing the same sampled tip into known group GroupB and flushes.
        tab_b.execute("brush.presets.importAbr", json!({"data": make_abr("UsesShared", 200), "group": "GroupB"})).unwrap();
        assert_eq!(idb.flush(&bridge_b, &mut tab_b), 0);

        // Tab A (stale on GroupB) deletes InA from GroupA and flushes.
        tab_a.execute("brush.presets.delete", json!({"name": "InA"})).unwrap();
        let _ = idb.flush(&bridge_a, &mut tab_a);

        // All tip files must still exist in IndexedDB and GroupB's preset must load with zero warnings.
        for tip_key in &shared_tips {
            assert!(
                idb.records.get(tip_key).and_then(|(_, bytes)| bytes.as_ref()).is_some(),
                "tip {tip_key} must not be deleted while another tab may reference it"
            );
        }
        let (_, tab_c) = idb.hydrate();
        assert!(tab_c.tools.presets.iter().any(|p| p.name == "UsesShared"), "GroupB preset referencing shared tip must load cleanly");
    }
}
