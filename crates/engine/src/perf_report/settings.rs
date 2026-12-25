//! The settings, plug-ins and documents a report was made under, without the user's own words.

use photocraft_doc::{Document, Layer, LayerContent};
use serde_json::{Map, Value, json};

use crate::CoreSession;
use crate::prefs::Preferences;

/// What a report says of a text or a structure it does not show.
pub const CHANGED: &str = "(changed)";

/// Texts shown as they are: choices from fixed lists. Any other text may be the user's own.
const CHOICES: &[&str] = &[
    "performance.cacheTileSize",
    "performance.renderingMode",
    "performance.gpuBackend",
    "performance.linuxDisplayServer",
    "cursors.painting",
    "cursors.other",
];

/// The settings of `current` that differ from `defaults`, by dotted path. Numbers and switches keep
/// their value. A text keeps it only where [`CHOICES`] lists its path; every other text, list and
/// structure only says that it changed or how many entries it has, and an entry the user named is
/// only counted, since its key is their word.
pub fn changed(defaults: &Value, current: &Value) -> Map<String, Value> {
    let mut out = Map::new();
    compare("", Some(defaults), current, &mut out);
    out
}

fn compare(path: &str, default: Option<&Value>, current: &Value, out: &mut Map<String, Value>) {
    if default == Some(current) {
        return;
    }
    let shown = match (default, current) {
        (Some(Value::Object(default)), Value::Object(current)) => {
            for (key, value) in current.iter().filter(|(key, _)| default.contains_key(*key)) {
                let path = if path.is_empty() { key.clone() } else { format!("{path}.{key}") };
                compare(&path, default.get(key), value, out);
            }
            let own = current.keys().filter(|key| !default.contains_key(*key)).count();
            if own == 0 {
                return;
            }
            json!(format!("({own} entries)"))
        }
        (_, Value::Null | Value::Bool(_) | Value::Number(_)) => current.clone(),
        (_, Value::String(_)) if CHOICES.contains(&path) => current.clone(),
        (_, Value::Array(items)) => json!(format!("({} entries)", items.len())),
        (_, Value::String(_) | Value::Object(_)) => json!(CHANGED),
    };
    out.insert(path.to_owned(), shown);
}

/// The preferences that differ from a new installation's.
pub fn changed_preferences(prefs: &Preferences) -> Value {
    match (serde_json::to_value(Preferences::default()), serde_json::to_value(prefs)) {
        (Ok(defaults), Ok(current)) => Value::Object(changed(&defaults, &current)),
        (Err(e), _) | (_, Err(e)) => json!({ "error": e.to_string() }),
    }
}

/// The names of the PhotoCraft and graphics variables that change how the app runs. Only names:
/// a value may be a path.
pub fn environment_overrides() -> Vec<String> {
    let mut names: Vec<String> = std::env::vars_os()
        .filter_map(|(name, _)| name.into_string().ok())
        .filter(|name| ["PHOTOCRAFT_", "WGPU_", "RAYON_", "MESA_"].iter().any(|p| name.starts_with(p)))
        .collect();
    names.sort();
    names
}

/// A plug-in's version, unless its author wrote something else in that field.
fn version(text: &str) -> &str {
    let plain = text.starts_with(|c: char| c.is_ascii_digit()) && text.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '+'));
    if plain { text } else { "(other text)" }
}

/// The installed plug-ins: what each is and its size, not who made it or where it lies.
pub fn plugins() -> Value {
    photocraft_plugins::registry::list()
        .iter()
        .map(|p| {
            let m = p.manifest();
            json!({ "id": m.id, "version": version(&m.version), "kind": m.kind, "sizeKb": p.size() >> 10 })
        })
        .collect()
}

/// How many layers of each kind `layers` holds, groups' contents included.
fn count_layers(layers: &[Layer], kinds: &mut Map<String, Value>) {
    for layer in layers {
        let kind = layer.content.kind_name();
        let n = kinds.get(kind).and_then(Value::as_u64).unwrap_or(0);
        kinds.insert(kind.to_owned(), json!(n + 1));
        if let LayerContent::Group(group) = &layer.content {
            count_layers(&group.children, kinds);
        }
    }
}

fn document(doc: &Document) -> Value {
    let mut kinds = Map::new();
    count_layers(&doc.layers, &mut kinds);
    let size = doc.bounds();
    json!({
        "width": size.width(),
        "height": size.height(),
        "mode": format!("{:?}", doc.mode),
        "depth": format!("{:?}", doc.depth),
        "layers": kinds,
    })
}

/// The open documents' shape: sizes, modes and layer counts, never a name.
pub fn documents(session: &CoreSession) -> Value {
    session
        .documents()
        .iter()
        .map(|st| {
            let mut shape = document(&st.doc);
            shape["edits"] = json!(st.revision);
            shape
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Whatever the user typed anywhere in the preferences stays out: every text, list and map
    /// key of a filled-in settings tree is a secret here unless it is a listed choice.
    #[test]
    fn a_setting_shows_no_word_of_the_users() {
        let defaults = json!({
            "performance": {"historyStates": 50, "gpuBackend": "auto", "gpuAdapter": ""},
            "plugIns": {"folder": ""},
            "shortcutSets": {},
            "lastBrush": null,
            "userDictionary": [],
        });
        let current = json!({
            "performance": {"historyStates": 900, "gpuBackend": "vulkan", "gpuAdapter": "SECRET"},
            "plugIns": {"folder": "C:\\SECRET"},
            "shortcutSets": {"SECRET": {"SECRET": "SECRET"}},
            "lastBrush": {"name": "SECRET"},
            "userDictionary": ["SECRET"],
        });
        let out = Value::Object(changed(&defaults, &current));
        assert_eq!(out["performance.historyStates"], 900);
        assert_eq!(out["performance.gpuBackend"], "vulkan");
        assert_eq!(out.as_object().unwrap().len(), 7, "every change is mentioned: {out}");
        assert!(!out.to_string().contains("SECRET"), "{out}");
    }

    #[test]
    fn a_plug_ins_version_is_a_version() {
        assert_eq!(version("1.2.0-beta.3+7"), "1.2.0-beta.3+7");
        for text in ["builds/SECRET/2", "SECRET", "2 by SECRET", ""] {
            assert!(!version(text).contains("SECRET") && version(text) != text, "{text}");
        }
    }

    #[test]
    fn untouched_preferences_list_nothing_and_the_choices_exist() {
        assert_eq!(changed_preferences(&Preferences::default()), json!({}));
        let defaults = serde_json::to_value(Preferences::default()).unwrap();
        for path in CHOICES {
            assert!(defaults.pointer(&format!("/{}", path.replace('.', "/"))).is_some(), "{path} is no setting");
        }
    }
}
