//! Edit › Presets › Migrate Presets. Photoshop imports presets from a previous version; we merge a
//! presets file (another install's preferences, or an exported preset library) into the current
//! library, appending groups the library doesn't already have (by name). Headless and scriptable.

use crate::presets::PresetsExt;
use crate::presets::presets_changed;
use crate::presets::tools::ToolPreset;
use serde_json::{Value, json};

use crate::presets::{Group, PresetState};
use crate::{EngineError, Result, Session};

/// The incoming groups whose name neither the library nor an earlier incoming group has.
fn new_groups<T>(cur: &[Group<T>], incoming: Vec<Group<T>>) -> Vec<Group<T>> {
    // Names seen so far: a file of many distinct groups must not rescan the growing library.
    let mut names: std::collections::HashSet<String> = cur.iter().map(|e| e.name.clone()).collect();
    let mut fresh: Vec<Group<T>> = Vec::new();
    for g in incoming {
        if names.insert(g.name.clone()) {
            fresh.push(g);
        }
    }
    fresh
}

/// Deserialize `v[key]` into `Vec<Group<T>>`, defaulting to empty.
fn groups<T: serde::de::DeserializeOwned>(v: &Value, key: &str) -> Vec<Group<T>> {
    v.get(key).cloned().and_then(|g| serde_json::from_value(g).ok()).unwrap_or_default()
}

/// The file a call names. `Session::admit` asks for it before dispatch drops a floating selection, so that a call
/// without one (which the automation rule lets through, for the menu item's message box) leaves the piece floating.
pub(crate) fn require_path(p: &Value) -> Result<&str> {
    p.get("path")
        .and_then(Value::as_str)
        .ok_or_else(|| EngineError::BadParams { cmd: "edit.presets.migratePresets".into(), msg: "need `path` to a presets or preferences file".into() })
}

fn migrate(s: &mut Session, p: &Value) -> Result<Value> {
    let path = require_path(p)?;
    let text = std::fs::read_to_string(path).map_err(|e| EngineError::Other(format!("read `{path}`: {e}")))?;
    let root: Value = serde_json::from_str(&text).map_err(|e| EngineError::Other(format!("`{path}` is not JSON: {e}")))?;
    // Accept a full preferences file (has a `presets` section) or a bare presets object.
    let v = root.get("presets").cloned().unwrap_or(root);

    // Work out what is new against the library as it is, and write the presets only when something
    // is added: a write through `&mut` moves their revision, and every view that shows them runs again.
    let ps: &PresetState = s.presets();
    // The gradients outside every folder (the group named "") merge by gradient name, as the names stay unique across
    // the library: what the library has is skipped, the rest joins its holder, or makes one (#28940).
    let mut file_gradients: Vec<Group<crate::presets::gradients::GradientPreset>> = groups(&v, "gradients");
    let holder = file_gradients.iter().position(|g| g.name == crate::presets::OUTSIDE_GROUPS).map(|at| file_gradients.remove(at));
    let gradients = new_groups(&ps.gradients, file_gradients);
    let mut outside = None;
    if let Some(mut holder) = holder {
        // The names of the library and of the folders this file adds are taken; the file's own repeats too.
        let mut known: std::collections::HashSet<String> = ps.gradients.iter().chain(&gradients).flat_map(|g| g.all_items()).map(|p| p.name.clone()).collect();
        holder.items.retain(|p| known.insert(p.name.clone()));
        for sub in &mut holder.subgroups {
            sub.items.retain(|p| known.insert(p.name.clone()));
        }
        holder.subgroups.retain(|sub| !sub.items.is_empty());
        outside = Some(holder).filter(|holder| !holder.items.is_empty() || !holder.subgroups.is_empty());
    }
    let styles = new_groups(&ps.styles, crate::presets::styles::upgrade_saved(groups(&v, "styles"), v.get("styles_version").and_then(Value::as_u64)));
    let shapes = new_groups(&ps.shapes, groups(&v, "shapes"));
    let pattern_groups = new_groups(&ps.pattern_groups, groups(&v, "pattern_groups"));
    // Tool presets are a flat list. Read them like the launch loader does (entry by entry, checked
    // names), and keep the library within its cap, so what we import survives a restart.
    let mut tool_presets = Vec::new();
    if let Some(arr) = v.get("tool_presets").cloned() {
        let room = crate::presets::tools::MAX_PRESETS.saturating_sub(ps.tool_presets.len());
        for t in new_tool_presets(&ps.tool_presets, crate::presets::tools::load(arr)) {
            if tool_presets.len() >= room {
                break;
            }
            tool_presets.push(t);
        }
    }
    let (g, st, sh, pt, tp) = (gradients.len() + usize::from(outside.is_some()), styles.len(), shapes.len(), pattern_groups.len(), tool_presets.len());
    let total = g + st + sh + pt + tp;
    if total > 0 {
        let ps: &mut PresetState = s.presets_mut();
        if let Some(outside) = outside {
            match ps.gradients.iter_mut().find(|g| g.name == crate::presets::OUTSIDE_GROUPS) {
                Some(holder) => {
                    holder.items.extend(outside.items);
                    holder.subgroups.extend(outside.subgroups);
                    ps.gradients.extend(gradients);
                }
                None => {
                    ps.gradients.extend(gradients);
                    ps.gradients.push(outside);
                }
            }
        } else {
            ps.gradients.extend(gradients);
        }
        ps.styles.extend(styles);
        ps.shapes.extend(shapes);
        ps.pattern_groups.extend(pattern_groups);
        for preset in tool_presets {
            crate::presets::tools::insert(&mut ps.tool_presets, preset, ps.tool_presets_sorted);
        }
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

/// The presets of `file` the `library` lacks. Presets may share a name (#28405), so each library preset stands for one
/// of the file's with its name and tool: first one with the same options, then any other. The rest are new, but an
/// empty name is added only once, as the saved list keeps one.
fn new_tool_presets(library: &[ToolPreset], file: Vec<ToolPreset>) -> Vec<ToolPreset> {
    let mut taken = vec![false; library.len()];
    let mut held = vec![false; file.len()];
    for same_options in [true, false] {
        for (new, held) in file.iter().zip(&mut held).filter(|(_, held)| !**held) {
            let free = library.iter().zip(&mut taken).find(|(old, taken)| {
                !**taken && old.name == new.name && old.tool.eq_ignore_ascii_case(&new.tool) && (!same_options || old.options == new.options)
            });
            if let Some((_, taken)) = free {
                *taken = true;
                *held = true;
            }
        }
    }
    let empty_taken = library.iter().any(|old| old.name.is_empty());
    file.into_iter().zip(held).filter(|(new, held)| !held && !(empty_taken && new.name.is_empty())).map(|(new, _)| new).collect()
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
    fn gradients_outside_every_folder_merge_by_name_into_the_holder() {
        let mut s = crate::session();
        s.execute("gradient.presets.new", json!({"name": "Mine", "outside": true})).unwrap();
        let mut incoming = s.presets().gradient.clone();
        incoming.name = "From the file".into();
        let mut known = incoming.clone();
        known.name = "Mine".into();
        let file = std::env::temp_dir().join(format!("pc-migrate-outside-{}.json", std::process::id()));
        let data = json!({"presets": {"gradients": [{"name": "", "items": [incoming, known]}]}});
        std::fs::write(&file, serde_json::to_string(&data).unwrap()).unwrap();
        let r = s.execute("edit.presets.migratePresets", json!({"path": file.to_string_lossy()})).unwrap();
        assert_eq!(r["added"]["gradients"], 1, "the gradient the library lacks is added, the one it has is not");
        let holder = s.presets().gradients.iter().find(|g| g.name.is_empty()).unwrap();
        let names: Vec<_> = holder.items.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["Mine", "From the file"], "the holder took it and stayed one group");

        // Without a holder the file's holder makes one, and a name a folder already has is skipped, as is a repeat.
        let mut s = crate::session();
        let taken = s.presets().gradients[0].items[0].clone();
        let mut fresh = taken.clone();
        fresh.name = "Fresh".into();
        let mut in_folder = fresh.clone();
        in_folder.name = "In a folder".into();
        let data = json!({"presets": {"gradients": [
            {"name": "", "items": [taken, fresh.clone(), fresh, in_folder.clone()]},
            {"name": "Z", "items": [in_folder]},
        ]}});
        std::fs::write(&file, serde_json::to_string(&data).unwrap()).unwrap();
        let r = s.execute("edit.presets.migratePresets", json!({"path": file.to_string_lossy()})).unwrap();
        assert_eq!(r["added"]["gradients"], 2, "the new folder and the top-level group");
        assert_eq!(s.presets().gradients.last().unwrap().name, "", "the top-level group stands after the folders");
        let holders: Vec<_> = s.presets().gradients.iter().filter(|g| g.name.is_empty()).collect();
        assert_eq!(holders.len(), 1);
        assert_eq!(holders[0].items.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["Fresh"], "one copy of the new name, none taken by the library or by the file's new folder");
        let _ = std::fs::remove_file(file);
    }

    #[test]
    fn each_migrated_preset_kind_marks_preferences_dirty_and_survives_reload() {
        let file = std::env::temp_dir().join(format!("pc-migrate-persist-{}.json", std::process::id()));
        for (key, wrapped, incoming) in [
            ("gradients", false, json!([{"name": "Imported gradients", "items": []}])),
            ("styles", true, json!([{"name": "Imported styles", "items": []}])),
            ("shapes", false, json!([{"name": "Imported shapes", "items": []}])),
            ("pattern_groups", true, json!([{"name": "Imported patterns", "items": ["Bricks"]}])),
            ("tool_presets", false, json!([{"name": "Imported tool", "tool": "brush", "options": {"size": 17.0}}])),
        ] {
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
    fn migrating_keeps_tool_presets_that_share_a_name() {
        let file = std::env::temp_dir().join(format!("pc-migrate-namesakes-{}.json", std::process::id()));
        let ink = |size: f64| ToolPreset { name: "Ink".into(), tool: "brush".into(), options: json!({"size": size}) };
        std::fs::write(&file, json!({"tool_presets": [ink(80.0), ink(20.0)]}).to_string()).unwrap();
        let mut s = crate::session();
        s.presets_mut().tool_presets = vec![ink(20.0)];
        // The second run adds nothing: the library has both.
        for added in [1, 0] {
            let r = s.execute("edit.presets.migratePresets", json!({"path": file.to_string_lossy()})).unwrap();
            assert_eq!(r["added"]["toolPresets"], added);
            assert_eq!(s.presets().tool_presets, [ink(20.0), ink(80.0)]);
        }
        let _ = std::fs::remove_file(file);
    }

    #[test]
    fn bad_path_is_an_error() {
        let mut s = crate::session();
        assert!(s.execute("edit.presets.migratePresets", json!({"path": "/no/such/file.json"})).is_err());
        assert!(s.execute("edit.presets.migratePresets", json!({})).is_err());
    }
}
