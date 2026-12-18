//! Custom options scripts keep between runs (`app.putCustomOptions` / `getCustomOptions` /
//! `eraseCustomOptions` in a script).
//!
//! A persistent value lives in the preferences and is there in later sessions; one that isn't
//! lasts until the app quits. Values are JSON objects (a script's descriptor, as the script
//! globals write it), bounded in size and count: on the web all preferences are one browser
//! storage item.

use std::collections::BTreeMap;

use serde_json::{Value, json};

use crate::commands::CommandSpec;
use crate::presets::always;
use crate::{EngineError, Result, Session};

/// Most keys kept, persistent and not together.
pub const MAX_KEYS: usize = 256;
/// Longest key, in bytes.
pub const MAX_KEY_BYTES: usize = 1024;
/// Largest value, serialized.
pub const MAX_VALUE_BYTES: usize = 64 << 10;
/// Largest total of the persistent values, serialized.
pub const MAX_PERSISTENT_BYTES: usize = 256 << 10;

/// What the preferences keep for scripts (`scripts` in the preferences file).
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ScriptPrefs {
    /// What scripts keep with `app.putCustomOptions`.
    pub custom_options: CustomOptions,
}

/// The persistent options, in the preferences. Those for this session only live in the
/// session (`Session::script_options`), so rebuilding the preferences can't drop them.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct CustomOptions {
    pub persistent: BTreeMap<String, Value>,
}

impl CustomOptions {
    /// Why the options are past the limits `scripts.customOptions.put` keeps them to, for a
    /// preference set that would put them there.
    pub fn over_limits(&self) -> Option<String> {
        if self.persistent.len() > MAX_KEYS {
            return Some(format!("at most {MAX_KEYS} custom options can be kept"));
        }
        if self.persistent.keys().any(|k| k.is_empty() || k.len() > MAX_KEY_BYTES) {
            return Some(format!("a custom option's key is text of 1 to {MAX_KEY_BYTES} bytes"));
        }
        if self.persistent.values().any(holds_null) {
            return Some("a persistent value can't hold null (the settings file has no null)".into());
        }
        if self.persistent.values().any(|v| !v.is_object() || size(v) > MAX_VALUE_BYTES) {
            return Some(format!("a custom option is an object of at most {} KiB", MAX_VALUE_BYTES >> 10));
        }
        if self.persistent.values().map(size).sum::<usize>() > MAX_PERSISTENT_BYTES {
            return Some(format!("the kept custom options can take at most {} KiB in all", MAX_PERSISTENT_BYTES >> 10));
        }
        None
    }

    /// The options with those past the limits left out (a preferences file edited by hand):
    /// bad keys and values are dropped, then keys in order while they fit.
    fn within_limits(self) -> Self {
        let mut kept = BTreeMap::new();
        let mut total = 0usize;
        for (k, v) in self.persistent {
            let bytes = size(&v);
            if k.is_empty() || k.len() > MAX_KEY_BYTES || !v.is_object() || holds_null(&v) || bytes > MAX_VALUE_BYTES {
                continue;
            }
            if kept.len() >= MAX_KEYS || total + bytes > MAX_PERSISTENT_BYTES {
                break;
            }
            total += bytes;
            kept.insert(k, v);
        }
        CustomOptions { persistent: kept }
    }
}

/// Read the preferences' script settings cut to their limits ([`CustomOptions::within_limits`]).
pub(crate) fn bounded<'de, D: serde::Deserializer<'de>>(d: D) -> std::result::Result<ScriptPrefs, D::Error> {
    use serde::Deserialize;
    ScriptPrefs::deserialize(d).map(|p| ScriptPrefs { custom_options: p.custom_options.within_limits() })
}

/// How many keys `persistent` and this session's options `session` hold together, a key in
/// both counted once: what [`MAX_KEYS`] bounds.
fn distinct(persistent: &BTreeMap<String, Value>, session: &BTreeMap<String, Value>) -> usize {
    persistent.len() + session.keys().filter(|k| !persistent.contains_key(*k)).count()
}

/// How many keys session `s` keeps, persistent and for this session together.
pub(crate) fn key_count(s: &Session) -> usize {
    distinct(&s.prefs().scripts.custom_options.persistent, &s.script_options)
}

/// Why a preference set that left session `s` with more keys than the `before` it had is past
/// [`MAX_KEYS`], counting this session's options with the persistent ones as `put` does.
pub(crate) fn keys_over_limit(s: &Session, before: usize) -> Option<String> {
    let now = key_count(s);
    (now > MAX_KEYS && now > before).then(|| format!("at most {MAX_KEYS} custom options can be kept, this session's included"))
}

/// Keep this session's options `session` to the room loaded persistent options `persistent`
/// leave under [`MAX_KEYS`]: the loaded preferences are kept as they are (cut to the limits
/// already), and those of this session's that don't fit beside them go, last keys first. A key
/// in both takes no room of its own.
pub(crate) fn fit_session_options(session: &mut BTreeMap<String, Value>, persistent: &BTreeMap<String, Value>) {
    let mut room = MAX_KEYS.saturating_sub(persistent.len());
    session.retain(|k, _| {
        if persistent.contains_key(k) {
            return true;
        }
        let fits = room > 0;
        room = room.saturating_sub(1);
        fits
    });
}

fn bad(cmd: &str, msg: impl Into<String>) -> EngineError {
    EngineError::BadParams { cmd: cmd.into(), msg: msg.into() }
}

fn key<'a>(cmd: &str, p: &'a Value) -> Result<&'a str> {
    match p.get("key").and_then(Value::as_str) {
        Some(k) if !k.is_empty() && k.len() <= MAX_KEY_BYTES => Ok(k),
        _ => Err(bad(cmd, format!("`key` must be text of 1 to {MAX_KEY_BYTES} bytes"))),
    }
}

fn size(v: &Value) -> usize {
    serde_json::to_vec(v).map_or(usize::MAX, |b| b.len())
}

/// `scripts.customOptions.get`: the value kept under `key`, or null.
fn get(s: &mut Session, p: &Value) -> Result<Value> {
    let k = key("scripts.customOptions.get", p)?;
    Ok(s.script_options.get(k).or_else(|| s.prefs().scripts.custom_options.persistent.get(k)).cloned().unwrap_or(Value::Null))
}

/// Whether `v` holds a null anywhere.
fn holds_null(v: &Value) -> bool {
    match v {
        Value::Null => true,
        Value::Array(items) => items.iter().any(holds_null),
        Value::Object(m) => m.values().any(holds_null),
        _ => false,
    }
}

/// `scripts.customOptions.put`: keep `value` under `key`, replacing what was there.
fn put(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "scripts.customOptions.put";
    let k = key(CMD, p)?.to_owned();
    let value = p.get("value").filter(|v| v.is_object()).cloned().ok_or_else(|| bad(CMD, "`value` must be an object"))?;
    // Not given: kept. Anything but true or false is an error, not taken for true.
    let persistent = match p.get("persistent") {
        None => true,
        Some(Value::Bool(b)) => *b,
        Some(_) => return Err(bad(CMD, "`persistent` must be true or false")),
    };
    let bytes = size(&value);
    if bytes > MAX_VALUE_BYTES {
        return Err(bad(CMD, format!("a value can be at most {} KiB", MAX_VALUE_BYTES >> 10)));
    }
    let o = &s.prefs().scripts.custom_options;
    let known = o.persistent.contains_key(&k) || s.script_options.contains_key(&k);
    if !known && distinct(&o.persistent, &s.script_options) >= MAX_KEYS {
        return Err(bad(CMD, format!("at most {MAX_KEYS} custom options can be kept; erase some first")));
    }
    // The settings file has no null (it is written without them), so a kept value holding one
    // would come back changed in a later session: refused, as a session-only value isn't.
    if persistent && holds_null(&value) {
        return Err(bad(CMD, "a persistent value can't hold null (the settings file has no null); leave the entry out, or keep it for this session only"));
    }
    if persistent {
        let others: usize = o.persistent.iter().filter(|(key, _)| **key != k).map(|(_, v)| size(v)).sum();
        if others + bytes > MAX_PERSISTENT_BYTES {
            return Err(bad(CMD, format!("the kept custom options can take at most {} KiB in all", MAX_PERSISTENT_BYTES >> 10)));
        }
    }
    s.script_options.remove(&k);
    if persistent {
        s.edit_prefs(|pr| {
            pr.scripts.custom_options.persistent.insert(k, value);
        });
    } else {
        if s.prefs().scripts.custom_options.persistent.contains_key(&k) {
            s.edit_prefs(|pr| {
                pr.scripts.custom_options.persistent.remove(&k);
            });
        }
        s.script_options.insert(k, value);
    }
    Ok(Value::Null)
}

/// `scripts.customOptions.erase`: forget `key`.
fn erase(s: &mut Session, p: &Value) -> Result<Value> {
    let k = key("scripts.customOptions.erase", p)?.to_owned();
    let kept = s.prefs().scripts.custom_options.persistent.contains_key(&k);
    if kept {
        s.edit_prefs(|pr| {
            pr.scripts.custom_options.persistent.remove(&k);
        });
    }
    let existed = s.script_options.remove(&k).is_some() || kept;
    Ok(json!({ "erased": existed }))
}

pub fn specs() -> Vec<CommandSpec> {
    let spec = |id, label, params, run| CommandSpec { id, label, menu: &[], shortcut: None, params, enabled: always, journal: false, run };
    vec![
        spec("scripts.customOptions.get", "Get Script Options", r#"{"key": str} → the object kept under key, or null"#, get),
        spec(
            "scripts.customOptions.put",
            "Keep Script Options",
            r#"{"key": str, "value": object (at most 64 KiB), "persistent": bool=true (false: until the app quits)} → null (at most 256 keys; 256 KiB of persistent values)"#,
            put,
        ),
        spec("scripts.customOptions.erase", "Erase Script Options", r#"{"key": str} → {erased: bool}"#, erase),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prefs::SavedPrefsExt;

    #[test]
    fn options_are_kept_replaced_and_erased() {
        let mut s = crate::session();
        assert_eq!(s.execute("scripts.customOptions.get", json!({"key": "k"})).unwrap(), Value::Null);
        s.execute("scripts.customOptions.put", json!({"key": "k", "value": {"a": 1}, "persistent": true})).unwrap();
        assert_eq!(s.execute("scripts.customOptions.get", json!({"key": "k"})).unwrap(), json!({"a": 1}));
        s.execute("scripts.customOptions.put", json!({"key": "k", "value": {"a": 2}, "persistent": false})).unwrap();
        assert_eq!(s.execute("scripts.customOptions.get", json!({"key": "k"})).unwrap(), json!({"a": 2}));
        assert!(s.prefs().scripts.custom_options.persistent.is_empty(), "moved to the session");
        assert_eq!(s.execute("scripts.customOptions.erase", json!({"key": "k"})).unwrap(), json!({"erased": true}));
        assert_eq!(s.execute("scripts.customOptions.get", json!({"key": "k"})).unwrap(), Value::Null);
    }

    /// The settings file has no null, so a kept value holding one would come back without it:
    /// refused, while the same value for this session only is kept as given.
    #[test]
    fn a_persistent_value_holding_null_is_refused() {
        let mut s = crate::session();
        let value = json!({"a": null, "arr": [null, 1]});
        let err = s.execute("scripts.customOptions.put", json!({"key": "k", "value": value, "persistent": true})).unwrap_err().to_string();
        assert!(err.contains("null"), "{err}");
        assert!(s.prefs().scripts.custom_options.persistent.is_empty());
        s.execute("scripts.customOptions.put", json!({"key": "k", "value": value, "persistent": false})).unwrap();
        assert_eq!(s.execute("scripts.customOptions.get", json!({"key": "k"})).unwrap(), value);
    }

    /// A preference set is held to the same rule as `put`: no null in a persistent value.
    #[test]
    fn a_preference_set_with_null_in_a_persistent_value_is_refused() {
        let mut s = crate::session();
        let err = s.execute("prefs.set", json!({"path": "scripts.customOptions.persistent", "value": {"k": {"arr": [null, 1]}}})).unwrap_err().to_string();
        assert!(err.contains("null"), "{err}");
        // A preferences file holding one loses that value on load and keeps the rest.
        let mut json: Value = serde_json::from_str(&s.prefs_to_json()).unwrap();
        json["scripts"]["customOptions"]["persistent"] = json!({"bad": {"arr": [null, 1]}, "good": {"a": 1}});
        s.load_prefs_json(&json.to_string()).unwrap();
        let kept: Vec<_> = s.prefs().scripts.custom_options.persistent.keys().cloned().collect();
        assert_eq!(kept, ["good"]);
    }

    #[test]
    fn session_options_outlive_a_change_to_the_preferences() {
        let mut s = crate::session();
        s.execute("scripts.customOptions.put", json!({"key": "k", "value": {"a": 1}, "persistent": false})).unwrap();
        s.execute("prefs.set", json!({"path": "unitsAndRulers.rulers", "value": "cm"})).unwrap();
        let json = s.prefs_to_json();
        s.load_prefs_json(&json).unwrap();
        assert_eq!(s.execute("scripts.customOptions.get", json!({"key": "k"})).unwrap(), json!({"a": 1}));
    }

    #[test]
    fn only_persistent_options_are_saved() {
        let mut s = crate::session();
        s.execute("scripts.customOptions.put", json!({"key": "kept", "value": {"a": 1}, "persistent": true})).unwrap();
        s.execute("scripts.customOptions.put", json!({"key": "gone", "value": {"b": 1}, "persistent": false})).unwrap();
        let saved = serde_json::to_value(&s.prefs().scripts).unwrap();
        assert_eq!(saved["customOptions"], json!({"persistent": {"kept": {"a": 1}}}));
    }

    #[test]
    fn options_past_the_limits_are_refused_by_a_preference_set_and_cut_on_load() {
        let mut s = crate::session();
        let big = "x".repeat(MAX_VALUE_BYTES - 100);
        let many: serde_json::Map<String, Value> = (0..=MAX_PERSISTENT_BYTES / MAX_VALUE_BYTES).map(|i| (format!("k{i}"), json!({ "a": big }))).collect();
        let err = s.execute("prefs.set", json!({"path": "scripts.customOptions.persistent", "value": many.clone()})).unwrap_err().to_string();
        assert!(err.contains("KiB in all"), "{err}");
        assert!(s.prefs().scripts.custom_options.persistent.is_empty(), "nothing was set");
        let mut file: Value = serde_json::from_str(&s.prefs_to_json()).unwrap();
        file["scripts"] = json!({"customOptions": {"persistent": many}});
        s.load_prefs_json(&file.to_string()).unwrap();
        let kept = &s.prefs().scripts.custom_options;
        assert!(!kept.persistent.is_empty() && kept.persistent.len() < MAX_PERSISTENT_BYTES / MAX_VALUE_BYTES + 1, "cut to the limit");
        assert_eq!(kept.over_limits(), None);
    }

    /// The key limit counts this session's options with the persistent ones on a preference set
    /// and on load, as `put` does.
    #[test]
    fn the_key_limit_counts_this_sessions_options_on_a_preference_set_and_on_load() {
        let mut s = crate::session();
        for i in 0..MAX_KEYS / 2 {
            s.execute("scripts.customOptions.put", json!({"key": format!("s{i}"), "value": {}, "persistent": false})).unwrap();
        }
        let many: serde_json::Map<String, Value> = (0..MAX_KEYS).map(|i| (format!("p{i}"), json!({}))).collect();
        let err = s.execute("prefs.set", json!({"path": "scripts.customOptions.persistent", "value": many.clone()})).unwrap_err().to_string();
        assert!(err.contains("custom options"), "{err}");
        assert!(s.prefs().scripts.custom_options.persistent.is_empty(), "nothing was set");
        // Loaded, the file keeps its options and this session's give way to stay within the limit.
        let mut file: Value = serde_json::from_str(&s.prefs_to_json()).unwrap();
        file["scripts"] = json!({"customOptions": {"persistent": many}});
        s.load_prefs_json(&file.to_string()).unwrap();
        assert_eq!(s.prefs().scripts.custom_options.persistent.len(), MAX_KEYS, "the file's options are kept");
        assert!(key_count(&s) <= MAX_KEYS, "{}", key_count(&s));
    }

    #[test]
    fn bad_and_oversized_options_are_errors() {
        let mut s = crate::session();
        for p in [
            json!({}),
            json!({"key": ""}),
            json!({"key": "k".repeat(MAX_KEY_BYTES + 1), "value": {}}),
            json!({"key": "k", "value": [1]}),
            json!({"key": "k", "value": "text"}),
            json!({"key": "k", "value": {"a": "x".repeat(MAX_VALUE_BYTES)}}),
            // Not taken for true: a session-only value would otherwise land in the preferences.
            json!({"key": "k", "value": {}, "persistent": "false"}),
            json!({"key": "k", "value": {}, "persistent": 0}),
        ] {
            assert!(s.execute("scripts.customOptions.put", p.clone()).is_err(), "{p}");
        }
        let big = json!({"a": "x".repeat(MAX_VALUE_BYTES - 100)});
        for i in 0..MAX_PERSISTENT_BYTES / MAX_VALUE_BYTES {
            s.execute("scripts.customOptions.put", json!({"key": format!("k{i}"), "value": big})).unwrap();
        }
        assert!(s.execute("scripts.customOptions.put", json!({"key": "more", "value": big})).is_err(), "the persistent total is bounded");
        s.execute("scripts.customOptions.put", json!({"key": "more", "value": big, "persistent": false})).unwrap();
        for i in 0..MAX_KEYS {
            let _ = s.execute("scripts.customOptions.put", json!({"key": format!("n{i}"), "value": {}, "persistent": false}));
        }
        assert_eq!(s.prefs().scripts.custom_options.persistent.len() + s.script_options.len(), MAX_KEYS, "the key count is bounded");
    }
}
