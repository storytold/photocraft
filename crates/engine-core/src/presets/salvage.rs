//! Reads the preset libraries of the settings file, keeping what reads and collecting what doesn't.
//!
//! The next save writes the libraries as the session holds them, so an entry left out here leaves the file. Each
//! library that lost one is reported, as is one this version doesn't know, and the shell keeps a copy of the file before it saves
//! ([`crate::prefs::keep_unreadable`]).

use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};

use crate::prefs::InvalidPref;

/// The lists of presets a library's group can hold (swatch groups call theirs `entries`), and its nested groups.
const ITEMS: [&str; 2] = ["items", "entries"];
const SUBGROUPS: &str = "subgroups";

/// The saved presets being read, and what of them could not be.
pub(super) struct Saved {
    presets: Map<String, Value>,
    invalid: Vec<InvalidPref>,
}

impl Saved {
    pub(super) fn new(presets: Map<String, Value>) -> Self {
        Self { presets, invalid: Vec::new() }
    }

    /// The value at `key` as it stands, null included.
    pub(super) fn raw(&mut self, key: &str) -> Option<Value> {
        self.presets.remove(key)
    }

    pub(super) fn get_mut(&mut self, key: &str) -> Option<&mut Value> {
        self.presets.get_mut(key)
    }

    /// The value at `key`; a missing or null one is none.
    pub(super) fn value(&mut self, key: &str) -> Option<Value> {
        self.raw(key).filter(|v| !v.is_null())
    }

    /// The value at `key` as a whole; one that doesn't read is reported.
    pub(super) fn whole<T: DeserializeOwned>(&mut self, key: &str) -> Option<T> {
        let value = self.value(key)?;
        let read = T::deserialize(&value).ok();
        if read.is_none() {
            self.report(key, value);
        }
        read
    }

    /// The list at `key` without the entries that don't read. An entry that is a group stays, without the presets in
    /// it that don't.
    pub(super) fn list<T: DeserializeOwned>(&mut self, key: &str) -> Option<Vec<T>> {
        let value = self.value(key)?;
        if let Ok(read) = Vec::<T>::deserialize(&value) {
            return Some(read);
        }
        let Value::Array(entries) = value else {
            self.report(key, value);
            return None;
        };
        let mut lost = None;
        let read = entries.into_iter().filter_map(|entry| readable::<T>(entry, &mut lost)).filter_map(|entry| T::deserialize(entry).ok()).collect();
        self.report(key, lost.unwrap_or_default());
        Some(read)
    }

    /// What `load` makes of the value at `key`; reported when that is fewer entries than the file lists, or it isn't a
    /// list.
    pub(super) fn list_with<T>(&mut self, key: &str, load: impl FnOnce(&Value) -> Option<Vec<T>>) -> Option<Vec<T>> {
        let value = self.value(key)?;
        let read = load(&value);
        if value.as_array().is_none_or(|entries| entries.len() > read.as_ref().map_or(0, Vec::len)) {
            self.report(key, value);
        }
        read
    }

    /// Everything that could not be read, with the libraries nothing asked for: a newer version's, which this one
    /// doesn't write back.
    pub(super) fn finish(mut self) -> Vec<InvalidPref> {
        for (key, value) in std::mem::take(&mut self.presets) {
            if !value.is_null() {
                self.report(&key, value);
            }
        }
        self.invalid
    }

    fn report(&mut self, key: &str, value: Value) {
        self.invalid.push(InvalidPref { keys: vec!["presets".into(), key.into()], value });
    }
}

/// `entry` without the presets in it that don't read; none when it doesn't read without any. The first value left out
/// goes to `lost`.
fn readable<T: DeserializeOwned>(mut entry: Value, lost: &mut Option<Value>) -> Option<Value> {
    if T::deserialize(&entry).is_ok() {
        return Some(entry);
    }
    let whole = entry.clone();
    let mut lists = Vec::new();
    if let Some(group) = entry.as_object_mut() {
        for key in ITEMS.into_iter().chain([SUBGROUPS]) {
            match group.insert(key.into(), Value::Array(Vec::new())) {
                Some(Value::Array(presets)) => lists.push((key, presets)),
                Some(other) => {
                    lost.get_or_insert(other);
                }
                // A list this kind of group doesn't have.
                None => {
                    group.remove(key);
                }
            }
        }
    }
    if T::deserialize(&entry).is_err() {
        lost.get_or_insert(whole);
        return None;
    }
    for (key, presets) in lists {
        // Each preset is tried alone in the otherwise empty group, so its type needn't be known here.
        let mut probe = entry.clone();
        for list in ITEMS.into_iter().chain([SUBGROUPS]) {
            if let Some(list) = probe.get_mut(list) {
                *list = Value::Array(Vec::new());
            }
        }
        let mut kept = Vec::with_capacity(presets.len());
        for preset in presets {
            if key == SUBGROUPS {
                kept.extend(readable::<T>(preset, lost));
                continue;
            }
            probe[key] = Value::Array(vec![preset]);
            let read = T::deserialize(&probe).is_ok();
            let Some(preset) = probe[key].as_array_mut().and_then(Vec::pop) else { continue };
            if read {
                kept.push(preset);
            } else {
                lost.get_or_insert(preset);
            }
        }
        entry[key] = Value::Array(kept);
    }
    Some(entry)
}
