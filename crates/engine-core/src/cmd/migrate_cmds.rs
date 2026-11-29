//! Edit › Presets › Migrate Presets. Photoshop imports presets from a previous version; we merge a
//! presets file (another install's preferences, or an exported preset library) into the current
//! library, appending groups the library doesn't already have (by name). Headless and scriptable.

use crate::presets::PresetsExt;
use crate::presets::presets_changed;
use serde_json::{Value, json};

use crate::presets::shapes::{CUSTOM_GROUP, ShapePreset};
use crate::presets::{Group, PresetState};
use crate::{EngineError, Result, Session};

/// The incoming groups whose name neither the library nor an earlier incoming group has.
fn new_groups<T>(cur: &[Group<T>], incoming: Vec<Group<T>>) -> Vec<Group<T>> {
    let mut fresh: Vec<Group<T>> = Vec::new();
    for g in incoming {
        if !cur.iter().chain(&fresh).any(|e| e.name == g.name) {
            fresh.push(g);
        }
    }
    fresh
}

/// [`new_groups`] for shapes. "Custom Shapes" names the Define Custom Shape results, so an incoming group of that name
/// gets a numbered name that neither the library nor another incoming group has; it is skipped only when a group of
/// such a name already holds the same shapes (an earlier migration of the same file).
fn new_shape_groups(cur: &[Group<ShapePreset>], incoming: Vec<Group<ShapePreset>>) -> Vec<Group<ShapePreset>> {
    let (reserved, plain): (Vec<_>, Vec<_>) = incoming.into_iter().partition(|g| g.name == CUSTOM_GROUP);
    let mut fresh = new_groups(cur, plain);
    for mut g in reserved {
        // "Custom Shapes" or "Custom Shapes N": the names this gives such a group.
        let numbered = |n: &str| {
            n == CUSTOM_GROUP
                || n.strip_prefix(CUSTOM_GROUP).and_then(|r| r.strip_prefix(' ')).is_some_and(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()))
        };
        if cur.iter().chain(&fresh).any(|e| numbered(&e.name) && e.items == g.items) {
            continue;
        }
        g.name = crate::presets::unique_group(CUSTOM_GROUP, |n| n == CUSTOM_GROUP || cur.iter().chain(&fresh).any(|e| e.name == n));
        fresh.push(g);
    }
    fresh
}

/// Deserialize `v[key]` into `Vec<Group<T>>`, defaulting to empty.
fn groups<T: serde::de::DeserializeOwned>(v: &Value, key: &str) -> Vec<Group<T>> {
    v.get(key).cloned().and_then(|g| serde_json::from_value(g).ok()).unwrap_or_default()
}

fn migrate(s: &mut Session, p: &Value) -> Result<Value> {
    let path = p
        .get("path")
        .and_then(Value::as_str)
        .ok_or_else(|| EngineError::BadParams { cmd: "edit.presets.migratePresets".into(), msg: "need `path` to a presets or preferences file".into() })?;
    let text = std::fs::read_to_string(path).map_err(|e| EngineError::Other(format!("read `{path}`: {e}")))?;
    let root: Value = serde_json::from_str(&text).map_err(|e| EngineError::Other(format!("`{path}` is not JSON: {e}")))?;
    // Accept a full preferences file (has a `presets` section) or a bare presets object.
    let v = root.get("presets").cloned().unwrap_or(root);

    // Work out what is new against the library as it is, and write the presets only when something
    // is added: a write through `&mut` moves their revision, and every view that shows them runs again.
    let ps: &PresetState = s.presets();
    let gradients = new_groups(&ps.gradients, groups(&v, "gradients"));
    let styles = new_groups(&ps.styles, groups(&v, "styles"));
    let shapes = new_shape_groups(&ps.shapes, groups(&v, "shapes"));
    let pattern_groups = new_groups(&ps.pattern_groups, groups(&v, "pattern_groups"));
    // Tool presets are a flat list, matched by name. Read them like the launch loader does (entry by
    // entry, checked names), and keep the library within its cap, so what we import survives a restart.
    let mut tool_presets = Vec::new();
    if let Some(arr) = v.get("tool_presets").cloned() {
        let room = crate::presets::tools::MAX_PRESETS.saturating_sub(ps.tool_presets.len());
        for t in crate::presets::tools::load(arr) {
            if tool_presets.len() >= room {
                break;
            }
            if !ps.tool_presets.iter().chain(&tool_presets).any(|e| e.name == t.name) {
                tool_presets.push(t);
            }
        }
    }
    let (g, st, sh, pt, tp) = (gradients.len(), styles.len(), shapes.len(), pattern_groups.len(), tool_presets.len());
    let total = g + st + sh + pt + tp;
    if total > 0 {
        let ps: &mut PresetState = s.presets_mut();
        ps.gradients.extend(gradients);
        ps.styles.extend(styles);
        ps.shapes.extend(shapes);
        ps.pattern_groups.extend(pattern_groups);
        ps.tool_presets.extend(tool_presets);
        presets_changed(s);
    }
    let mut counts = serde_json::Map::new();
    counts.insert("gradients".into(), json!(g));
    counts.insert("styles".into(), json!(st));
    counts.insert("shapes".into(), json!(sh));
    counts.insert("patternGroups".into(), json!(pt));
    counts.insert("toolPresets".into(), json!(tp));
    Ok(json!({"migrated": total, "added": counts}))
}

pub fn specs() -> Vec<crate::commands::CommandSpec> {
    vec![crate::commands::CommandSpec {
        id: "edit.presets.migratePresets",
        label: "Migrate Presets",
        menu: &["Edit", "Presets"],
        shortcut: None,
        params: r#"{path} → {migrated, added:{gradients,styles,shapes,patternGroups,toolPresets}}: merge a presets/preferences file into the library (appends groups by name)"#,
        enabled: |_s| Ok(()),
        journal: false,
        run: |s, p| migrate(s, p),
    }]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prefs::SavedPrefsExt;
    use crate::presets::PresetsExt;

    #[test]
    fn merges_new_groups_only() {
        let mut s = crate::session();
        let before = s.presets().gradients.len();
        let existing = s.presets().gradients[0].name.clone();
        // A presets file with one new gradient group and one that already exists.
        let file = std::env::temp_dir().join(format!("pc-migrate-{}.json", std::process::id()));
        let data = json!({
            "presets": {
                "gradients": [
                    {"name": "My Imported Set", "items": []},
                    {"name": existing, "items": []},
                ]
            }
        });
        std::fs::write(&file, serde_json::to_string(&data).unwrap()).unwrap();
        let prefs_rev = s.prefs.rev();
        let presets_rev = s.presets().revision();
        let r = s.execute("edit.presets.migratePresets", json!({"path": file.to_string_lossy()})).unwrap();
        assert_eq!(r["added"]["gradients"], 1, "only the new group is added");
        assert_eq!(s.presets().gradients.len(), before + 1);
        assert!(s.presets().gradients.iter().any(|g| g.name == "My Imported Set"));
        assert_eq!(s.prefs.rev(), prefs_rev + 1, "migration marks preferences dirty");
        assert_ne!(s.presets().revision(), presets_rev);
        // Idempotent: migrating again adds nothing.
        let prefs_rev = s.prefs.rev();
        let presets_rev = s.presets().revision();
        let saved = s.prefs_to_json();
        let r2 = s.execute("edit.presets.migratePresets", json!({"path": file.to_string_lossy()})).unwrap();
        assert_eq!(r2["migrated"], 0);
        assert_eq!(s.prefs.rev(), prefs_rev, "duplicate groups do not dirty preferences");
        assert_eq!(s.presets().revision(), presets_rev);
        assert_eq!(s.prefs_to_json(), saved);
        let _ = std::fs::remove_file(file);
    }

    #[test]
    fn each_migrated_preset_kind_marks_preferences_dirty_and_survives_reload() {
        let file = std::env::temp_dir().join(format!("pc-migrate-persist-{}.json", std::process::id()));
        for (key, incoming) in [
            ("gradients", json!([{"name": "Imported gradients", "items": []}])),
            ("styles", json!([{"name": "Imported styles", "items": []}])),
            ("shapes", json!([{"name": "Imported shapes", "items": []}])),
            ("pattern_groups", json!([{"name": "Imported patterns", "items": ["Bricks"]}])),
            ("tool_presets", json!([{"name": "Imported tool", "tool": "brush", "options": {"size": 17.0}}])),
        ] {
            for wrapped in [false, true] {
                let mut s = crate::session();
                let mut data = json!({});
                data[key] = incoming.clone();
                if wrapped {
                    data = json!({"presets": data});
                }
                std::fs::write(&file, serde_json::to_string(&data).unwrap()).unwrap();
                let prefs_rev = s.prefs.rev();
                let presets_rev = s.presets().revision();
                let r = s.execute("edit.presets.migratePresets", json!({"path": file.to_string_lossy()})).unwrap();
                assert_eq!(r["migrated"], 1, "{key}, wrapped={wrapped}");
                assert_eq!(s.prefs.rev(), prefs_rev + 1, "{key}, wrapped={wrapped}: preferences must be saved");
                assert_ne!(s.presets().revision(), presets_rev);
                let saved = s.prefs_to_json();
                let mut restored = crate::session();
                restored.load_prefs_json(&saved).unwrap();
                let imported = &incoming[0];
                assert!(restored.prefs_value()["presets"][key].as_array().unwrap().contains(imported), "{key}, wrapped={wrapped}");
            }
        }
        let _ = std::fs::remove_file(file);
    }

    #[test]
    fn tool_presets_are_read_entry_by_entry_like_the_launch_loader() {
        use crate::presets::tools::MAX_PRESETS;
        let file = std::env::temp_dir().join(format!("pc-migrate-tools-{}.json", std::process::id()));
        let migrate = |s: &mut Session, data: Value| {
            std::fs::write(&file, serde_json::to_string(&data).unwrap()).unwrap();
            s.execute("edit.presets.migratePresets", json!({"path": file.to_string_lossy()})).unwrap()
        };
        // A damaged entry no longer discards the good ones; blank and overlong names are skipped.
        let mut s = crate::session();
        let before = s.presets().tool_presets.len();
        let r = migrate(
            &mut s,
            json!({"tool_presets": [
                {"name": "4x6 print", "tool": "crop", "options": {}},
                {"name": "old", "tool": null},
                {"name": "  ", "tool": "crop"},
                {"name": "x".repeat(300), "tool": "crop"},
                {"name": "  Padded  ", "tool": "brush", "options": 5},
            ]}),
        );
        assert_eq!(r["added"]["toolPresets"], 2);
        assert_eq!(s.presets().tool_presets.len(), before + 2);
        assert!(s.presets().tool_presets.iter().any(|t| t.name == "4x6 print"));
        let padded = s.presets().tool_presets.iter().find(|t| t.name == "Padded").expect("trimmed name");
        assert_eq!(padded.options, json!({}));
        // What was imported survives the next launch.
        let mut restored = crate::session();
        restored.load_prefs_json(&s.prefs_to_json()).unwrap();
        assert_eq!(restored.presets().tool_presets, s.presets().tool_presets);
        // The library stays within MAX_PRESETS.
        let mut s = crate::session();
        let many: Vec<Value> = (0..MAX_PRESETS + 500).map(|i| json!({"name": format!("p{i}"), "tool": "brush"})).collect();
        let before = s.presets().tool_presets.len();
        let r = migrate(&mut s, json!({"tool_presets": many}));
        assert_eq!(s.presets().tool_presets.len(), MAX_PRESETS);
        assert_eq!(r["added"]["toolPresets"], MAX_PRESETS - before);
        let _ = std::fs::remove_file(file);
    }

    #[test]
    fn bad_path_is_an_error() {
        let mut s = crate::session();
        assert!(s.execute("edit.presets.migratePresets", json!({"path": "/no/such/file.json"})).is_err());
        assert!(s.execute("edit.presets.migratePresets", json!({})).is_err());
    }

    /// A migrated shape group named "Custom Shapes" (the Define Custom Shape results' group name) gets a numbered name
    /// that neither the library nor the file has, so it is added even when the library has "Custom Shapes 1" already;
    /// migrating the file again adds nothing.
    #[test]
    fn a_migrated_custom_shapes_group_gets_a_free_numbered_name() {
        use crate::presets::shapes::CUSTOM_GROUP;
        let file = std::env::temp_dir().join(format!("pc-migrate-reserved-{}.json", std::process::id()));
        let mut s = crate::session();
        s.execute("shape.presets.new", json!({"name": "Mine", "group": "Custom Shapes 1", "path": "M 0 0 L 10 0 L 10 10 Z"})).unwrap();
        let heart = serde_json::to_value(&s.presets().shapes[0].items[0]).unwrap();
        std::fs::write(&file, serde_json::to_string(&json!({"shapes": [{"name": CUSTOM_GROUP, "items": [heart]}]})).unwrap()).unwrap();
        let r = s.execute("edit.presets.migratePresets", json!({"path": file.to_string_lossy()})).unwrap();
        assert_eq!(r["added"]["shapes"], 1);
        let names: Vec<&str> = s.presets().shapes.iter().map(|g| g.name.as_str()).filter(|n| n.starts_with(CUSTOM_GROUP)).collect();
        assert_eq!(names, ["Custom Shapes 1", "Custom Shapes 2"]);
        let r = s.execute("edit.presets.migratePresets", json!({"path": file.to_string_lossy()})).unwrap();
        assert_eq!(r["migrated"], 0, "a second migration adds nothing");
        // A group whose name only starts with "Custom Shapes" was not made by a migration: the same shapes there don't
        // count as migrated already.
        let mut s = crate::session();
        let backup = "Custom Shapes Backup";
        s.presets_mut().shapes.push(Group::new(backup, vec![serde_json::from_value(heart).unwrap()]));
        let r = s.execute("edit.presets.migratePresets", json!({"path": file.to_string_lossy()})).unwrap();
        assert_eq!(r["added"]["shapes"], 1);
        assert!(s.presets().shapes.iter().any(|g| g.name == "Custom Shapes 1"));
        let _ = std::fs::remove_file(file);
    }
}
