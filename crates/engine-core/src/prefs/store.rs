use super::{Deserialize, Map, Performance, Preferences, Serialize, Value};

// ------------------------------------------------------------------ store

/// The session's preferences plus a revision counter that moves on every change (frontends
/// persist when it moves).
#[derive(Clone, Debug, Default)]
pub struct PrefsStore {
    values: Preferences,
    rev: u64,
    settings_rev: u64,
    catalog_rev: u64,
    section_revs: std::collections::BTreeMap<String, u64>,
    reset_on_quit: bool,
    /// Where the load turned the settings file's Memory Usage into something else: the file's two
    /// keys, and what they became.
    stored_memory: Option<(MemoryKeys, MemoryKeys)>,
}

/// `performance.memoryUsageMb` and `performance.memoryUsagePercent`.
type MemoryKeys = (u32, Option<u8>);

fn memory_keys(p: &Performance) -> MemoryKeys {
    (p.memory_usage_mb, p.memory_usage_percent)
}

impl PrefsStore {
    /// The session took a settings file whose Memory Usage keys were `stored`.
    pub(crate) fn loaded_memory(&mut self, stored: &Performance) {
        let (stored, loaded) = (memory_keys(stored), memory_keys(&self.values.performance));
        self.stored_memory = (stored != loaded).then_some((stored, loaded));
    }

    /// Gives `saved`, on its way to the settings file, the file's own Memory Usage keys back until
    /// Memory Usage is changed or reset. A limit in MB then stays in the file for an older build, and
    /// this instance's next save doesn't count the conversion as its own change, which would merge its
    /// empty MB key with another instance's percent and drop the limit.
    pub(crate) fn keep_stored_memory(&self, saved: &mut Performance) {
        if let Some((stored, _)) = self.stored_memory {
            (saved.memory_usage_mb, saved.memory_usage_percent) = stored;
        }
    }

    /// Memory Usage was reset: the file takes the session's keys.
    pub(crate) fn forget_stored_memory(&mut self) {
        self.stored_memory = None;
    }

    pub(crate) fn mark_reset_on_quit(&mut self) {
        self.reset_on_quit = true;
    }

    pub(crate) fn take_reset_on_quit(&mut self) -> bool {
        std::mem::take(&mut self.reset_on_quit)
    }

    pub fn get(&self) -> &Preferences {
        &self.values
    }
    /// Change preferences; bumps the revision and the settings revision. What the launch chose
    /// for the run (the undo keys, #14319) stays as it was: only [`PrefsStore::launch`] sets it.
    pub fn edit<R>(&mut self, f: impl FnOnce(&mut Preferences) -> R) -> R {
        self.settings_rev += 1;
        self.remember(f)
    }
    /// Store what the app remembers of its own state between launches (the selected tool, its options, the colours):
    /// bumps the revision, so frontends persist, but not the settings revision, because no view reads these back from
    /// the preferences; they show the state itself.
    pub fn remember<R>(&mut self, f: impl FnOnce(&mut Preferences) -> R) -> R {
        let before = (&self.values.shortcuts, &self.values.alternate_shortcuts, &self.values.toolbar);
        let before = (before.0.clone(), before.1.clone(), before.2.clone());
        // ⌘H Hides PhotoCraft moves View › Extras's default key, so it changes the keymap too.
        let cmd_h_hides_app = self.values.interface.cmd_h_hides_app;
        let sections = self.values.sections.clone();
        self.rev += 1;
        let legacy_undo_keys = self.values.legacy_undo_keys;
        let result = f(&mut self.values);
        self.values.legacy_undo_keys = legacy_undo_keys;
        // Changed once, the keys are the user's choice, also when set back to what the load made.
        if self.stored_memory.is_some_and(|(_, loaded)| memory_keys(&self.values.performance) != loaded) {
            self.stored_memory = None;
        }
        if (&before.0, &before.1, &before.2) != (&self.values.shortcuts, &self.values.alternate_shortcuts, &self.values.toolbar)
            || cmd_h_hides_app != self.values.interface.cmd_h_hides_app
        {
            self.catalog_rev = self.catalog_rev.wrapping_add(1);
        }
        for key in sections.keys().chain(self.values.sections.keys()).collect::<std::collections::BTreeSet<_>>() {
            if sections.get(key) != self.values.sections.get(key) {
                let revision = self.section_revs.entry(key.clone()).or_default();
                *revision = revision.wrapping_add(1);
            }
        }
        result
    }
    /// Revision of catalog-affecting preferences.
    pub fn catalog_rev(&self) -> u64 {
        self.catalog_rev
    }
    /// Revision of a framework preference section.
    pub fn section_rev(&self, key: &str) -> u64 {
        self.section_revs.get(key).copied().unwrap_or_default()
    }
    /// The preferences were loaded at launch: the settings read only then take effect for the
    /// run (Use Legacy Undo Shortcuts picks the undo keys, which the menu catalog shows).
    pub fn launch(&mut self) {
        if self.values.legacy_undo_keys != self.values.use_legacy_undo_shortcuts {
            self.values.legacy_undo_keys = self.values.use_legacy_undo_shortcuts;
            self.catalog_rev = self.catalog_rev.wrapping_add(1);
        }
    }
    pub fn rev(&self) -> u64 {
        self.rev
    }
    /// Revision of the preferences views read: every [`edit`](Self::edit), not what the app [`remember`](Self::remember)s.
    pub fn settings_rev(&self) -> u64 {
        self.settings_rev
    }
}

/// The preferences file format written by [`SavedPrefsExt::prefs_value`](crate::prefs::SavedPrefsExt::prefs_value). 2: Use Shift Key for Tool
/// Switch stored as chosen (before, a stored `false` was the old default; see `load_prefs_json`). 3: Show Font Names
/// in English stored as chosen (before, a stored `true` cannot be told from the old default).
pub const PREFS_VERSION: u64 = 3;

/// A saved preference [`SavedPrefsExt::load_prefs_json`](crate::prefs::SavedPrefsExt::load_prefs_json) couldn't read (a wrong type, an unknown
/// choice) and left at its default.
#[derive(Clone, Debug, PartialEq)]
pub struct InvalidPref {
    /// JSON keys from the top of the preferences file (`["fileHandling", "recentFileCount"]`),
    /// kept apart because keys such as command ids contain dots.
    pub keys: Vec<String>,
    /// The value the file held there.
    pub value: Value,
}

impl InvalidPref {
    /// The dotted path, as `prefs.get` and `prefs.set` take it.
    pub fn path(&self) -> String {
        self.keys.join(".")
    }
}

/// Whole-value readability checks [`read_lenient`] makes per value (each one re-reads everything
/// laid over so far); past it the remaining keys keep their defaults and are reported invalid.
/// A real preferences file holds a few hundred keys.
const LENIENT_CHECKS: usize = 2048;

/// How deep [`read_lenient`] looks for the readable parts of an unreadable value.
const LENIENT_DEPTH: usize = 32;

/// Read `v` as a `T`. When that fails, start from `T::default()` and lay the file's values over
/// it one at a time, keeping each one the whole still reads with and descending into objects
/// that don't, so one bad value resets only itself. The values left out are added to
/// `invalid`, their keys after `prefix`.
pub(super) fn read_lenient<T>(v: Value, prefix: &[&str], invalid: &mut Vec<InvalidPref>) -> T
where
    T: Default + Serialize + for<'de> Deserialize<'de>,
{
    if let Ok(t) = T::deserialize(&v) {
        return t;
    }
    let prefix: Vec<String> = prefix.iter().map(|k| (*k).to_string()).collect();
    let mut acc = serde_json::to_value(T::default()).unwrap_or(Value::Null);
    let checks = std::cell::Cell::new(0usize);
    let fits = |root: &Value| {
        if checks.get() == LENIENT_CHECKS {
            return None;
        }
        checks.set(checks.get() + 1);
        Some(T::deserialize(root).is_ok())
    };
    match v {
        Value::Object(file) if acc.is_object() && fits(&acc) == Some(true) => {
            lay_over(&mut acc, &mut Vec::new(), file, &fits, &prefix, invalid);
            T::deserialize(&acc).unwrap_or_default()
        }
        value => {
            invalid.push(InvalidPref { keys: prefix, value });
            T::default()
        }
    }
}

/// One section of a preferences file (`performance`, …) read as [`SavedPrefsExt::load_prefs_json`](crate::prefs::SavedPrefsExt::load_prefs_json)
/// reads it: a value of the wrong type keeps its default and the rest still loads (#6611).
/// Startup reads the graphics settings with it before a session exists.
pub fn read_section<T>(v: Value) -> T
where
    T: Default + Serialize + for<'de> Deserialize<'de>,
{
    read_lenient(v, &[], &mut Vec::new())
}

/// [`read_lenient`]'s walk: lay `file` over the object at `at` inside `root`, key by key, so that
/// `root` always reads (`fits`).
fn lay_over(
    root: &mut Value,
    at: &mut Vec<String>,
    file: Map<String, Value>,
    fits: &dyn Fn(&Value) -> Option<bool>,
    prefix: &[String],
    invalid: &mut Vec<InvalidPref>,
) {
    for (k, fv) in file {
        let Some(obj) = object_at(root, at) else { return };
        let old = obj.insert(k.clone(), fv.clone());
        let readable = fits(root);
        if readable == Some(true) {
            continue;
        }
        // Back to the default. An object keeps its parts that read, and so does a new map entry
        // (a shortcut set, a workspace) when it reads from an empty object.
        let Some(obj) = object_at(root, at) else { return };
        let mut descend = readable == Some(false) && fv.is_object() && at.len() < LENIENT_DEPTH && matches!(old, None | Some(Value::Object(_)));
        let inserted_empty = descend && old.is_none();
        match old {
            Some(o) => obj.insert(k.clone(), o),
            None if descend => obj.insert(k.clone(), Value::Object(Map::new())),
            None => obj.remove(&k),
        };
        at.push(k);
        if inserted_empty && fits(root) != Some(true) {
            descend = false;
            if let Some((key, parent)) = at.split_last()
                && let Some(obj) = object_at(root, parent)
            {
                obj.remove(key);
            }
        }
        match fv {
            Value::Object(m) if descend => lay_over(root, at, m, fits, prefix, invalid),
            value => invalid.push(InvalidPref { keys: prefix.iter().chain(at.iter()).cloned().collect(), value }),
        }
        at.pop();
    }
}

/// The JSON object at `path` inside `root`.
fn object_at<'a>(root: &'a mut Value, path: &[String]) -> Option<&'a mut Map<String, Value>> {
    path.iter().try_fold(root, |cur, k| cur.get_mut(k.as_str()))?.as_object_mut()
}

#[cfg(test)]
mod revision_tests {
    use super::PrefsStore;
    use serde_json::json;

    #[test]
    fn unrelated_preference_edits_do_not_invalidate_the_catalog() {
        let mut prefs = PrefsStore::default();
        let before = prefs.catalog_rev();
        prefs.edit(|p| p.selected_tool = json!("brush"));
        assert_eq!(prefs.catalog_rev(), before);
        prefs.edit(|p| {
            p.shortcuts.insert("example".into(), "A".into());
        });
        assert_eq!(prefs.catalog_rev(), before.wrapping_add(1));
    }

    #[test]
    fn section_revisions_change_independently() {
        let mut prefs = PrefsStore::default();
        prefs.edit(|p| {
            p.sections.insert("one".into(), json!({"value": 1}));
        });
        let one = prefs.section_rev("one");
        let two = prefs.section_rev("two");
        prefs.edit(|p| {
            p.sections.insert("two".into(), json!({"value": 2}));
        });
        assert_eq!(prefs.section_rev("one"), one);
        assert_eq!(prefs.section_rev("two"), two.wrapping_add(1));
        prefs.edit(|p| {
            p.sections.remove("one");
        });
        assert_eq!(prefs.section_rev("one"), one.wrapping_add(1));
    }
}
