//! Edit › Presets › Migrate Presets. Photoshop imports presets from a previous version; we merge a
//! presets file (another install's preferences, or an exported preset library) into the current
//! library, appending groups the library doesn't already have (by name). Headless and scriptable.

use crate::presets::PresetsExt;
use crate::presets::presets_changed;
use crate::presets::tools::ToolPreset;
use serde_json::{Value, json};

use crate::presets::shapes::{CUSTOM_GROUP, ShapePreset};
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

/// [`new_groups`] for shapes, in the file's order. "Custom Shapes" names the Define Custom Shape results, so an incoming
/// group of that name gets a numbered name that neither the library nor another incoming group has; it is skipped only
/// when a group of such a name in the library or earlier in the file already holds the same shapes (an earlier
/// migration of the same file). Only an earlier group counts, so a skipped group never changes which shape a name
/// finds first.
fn new_shape_groups(cur: &[Group<ShapePreset>], incoming: Vec<Group<ShapePreset>>) -> Vec<Group<ShapePreset>> {
    use std::collections::HashSet;
    // "Custom Shapes" or "Custom Shapes N" with N from 1 and no leading zero, within `usize`: the names this gives such
    // a group.
    let numbered = |n: &str| {
        n == CUSTOM_GROUP
            || n.strip_prefix(CUSTOM_GROUP).and_then(|r| r.strip_prefix(' ')).is_some_and(|d| {
                d.bytes().next().is_some_and(|b| (b'1'..=b'9').contains(&b)) && d.bytes().all(|b| b.is_ascii_digit()) && d.parse::<usize>().is_ok()
            })
    };
    // The names in use: the library's, then every incoming group that keeps its own name, so a numbered name skips
    // them however late in the file they come.
    let mut taken: HashSet<String> = cur.iter().map(|g| g.name.clone()).collect();
    taken.insert(CUSTOM_GROUP.to_string());
    let keep: Vec<bool> = incoming.iter().map(|g| g.name != CUSTOM_GROUP && taken.insert(g.name.clone())).collect();
    // The groups a "Custom Shapes" group may have been migrated into before: the library's of a numbered name, then,
    // as the file goes on, its kept ones of such a name and the ones this migration numbers. A group is its shapes and
    // its subgroups.
    let contents = |g: &Group<ShapePreset>| (g.items.clone(), g.subgroups.clone());
    let mut migrated: Vec<(Vec<ShapePreset>, Vec<Group<ShapePreset>>)> = cur.iter().filter(|g| numbered(&g.name)).map(contents).collect();
    let mut next = 1usize;
    let mut fresh = Vec::new();
    for (mut g, keep) in incoming.into_iter().zip(keep) {
        if g.name != CUSTOM_GROUP {
            if keep {
                if numbered(&g.name) {
                    migrated.push(contents(&g));
                }
                fresh.push(g);
            }
            continue;
        }
        if migrated.iter().any(|(items, subgroups)| *items == g.items && *subgroups == g.subgroups) {
            continue;
        }
        // The suffixes only go up, so each one is tried once over the whole migration.
        let name = loop {
            let name = format!("{CUSTOM_GROUP} {next}");
            next = next.saturating_add(1);
            if taken.insert(name.clone()) {
                break name;
            }
        };
        g.name = name;
        migrated.push(contents(&g));
        fresh.push(g);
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
    let gradients = new_groups(&ps.gradients, groups(&v, "gradients"));
    let styles = new_groups(&ps.styles, crate::presets::styles::upgrade_saved(groups(&v, "styles"), v.get("styles_version").and_then(Value::as_u64)));
    let shapes = new_shape_groups(&ps.shapes, groups(&v, "shapes"));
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
    let (g, st, sh, pt, tp) = (gradients.len(), styles.len(), shapes.len(), pattern_groups.len(), tool_presets.len());
    let total = g + st + sh + pt + tp;
    if total > 0 {
        let ps: &mut PresetState = s.presets_mut();
        ps.gradients.extend(gradients);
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

    /// A shape of `name` with a square path `size` wide.
    fn shape(name: &str, size: f64) -> ShapePreset {
        let path = crate::presets::shapes::parse(&format!("M 0 0 L {size} 0 L {size} {size} L 0 {size} Z")).unwrap();
        ShapePreset { name: name.into(), path, id: None }
    }

    /// The accepted groups keep the file's order, so `shape.presets.place` with a name alone places the same shape as
    /// before the migration renumbered "Custom Shapes": the Badge of the first group.
    #[test]
    fn migrated_shape_groups_keep_the_files_order() {
        use crate::presets::shapes::CUSTOM_GROUP;
        let incoming = vec![
            Group::new(CUSTOM_GROUP, vec![shape("Badge", 10.0)]),
            Group::new("My Set", vec![shape("Badge", 20.0)]),
            Group::new(CUSTOM_GROUP, vec![shape("Other", 5.0)]),
        ];
        let names: Vec<String> = new_shape_groups(&[], incoming).into_iter().map(|g| g.name).collect();
        assert_eq!(names, ["Custom Shapes 1", "My Set", "Custom Shapes 2"]);
        // A plain group named like a numbered one keeps its name, and the numbered names skip it.
        let incoming = vec![Group::new(CUSTOM_GROUP, vec![shape("A", 10.0)]), Group::new("Custom Shapes 1", vec![shape("B", 20.0)])];
        let names: Vec<String> = new_shape_groups(&[], incoming).into_iter().map(|g| g.name).collect();
        assert_eq!(names, ["Custom Shapes 2", "Custom Shapes 1"]);
    }

    /// A numbered group counts as an earlier migration only when its subgroups match too: two "Custom Shapes" groups
    /// with no shapes of their own but different subgroups are different groups.
    #[test]
    fn a_group_with_other_subgroups_is_not_migrated_already() {
        use crate::presets::shapes::CUSTOM_GROUP;
        let with_sub = |sub: &str, size: f64| Group { subgroups: vec![Group::new(sub, vec![shape("A", size)])], ..Group::new(CUSTOM_GROUP, Vec::new()) };
        let cur = vec![Group { name: "Custom Shapes 1".into(), ..with_sub("Old", 10.0) }];
        let names: Vec<String> = new_shape_groups(&cur, vec![with_sub("New", 20.0)]).into_iter().map(|g| g.name).collect();
        assert_eq!(names, ["Custom Shapes 2"], "different subgroups: the group is added");
        let names: Vec<String> = new_shape_groups(&cur, vec![with_sub("Old", 10.0)]).into_iter().map(|g| g.name).collect();
        assert!(names.is_empty(), "the same subgroups: migrated already, {names:?}");
    }

    /// Only a name the migration gives ("Custom Shapes 1", "Custom Shapes 2"…) counts as an earlier migration of the
    /// same shapes: "Custom Shapes 01" and "Custom Shapes 0" do not.
    #[test]
    fn only_a_generated_suffix_counts_as_migrated_already() {
        use crate::presets::shapes::CUSTOM_GROUP;
        let incoming = || vec![Group::new(CUSTOM_GROUP, vec![shape("Badge", 10.0)])];
        // A suffix past `usize` is one the numbering never reaches.
        for name in ["Custom Shapes 01", "Custom Shapes 0", "Custom Shapes 00", "Custom Shapes 100000000000000000000000000000"] {
            let cur = vec![Group::new(name, vec![shape("Badge", 10.0)])];
            assert_eq!(new_shape_groups(&cur, incoming()).len(), 1, "{name} was not made by a migration");
        }
        for name in ["Custom Shapes 1", "Custom Shapes 10"] {
            let cur = vec![Group::new(name, vec![shape("Badge", 10.0)])];
            assert!(new_shape_groups(&cur, incoming()).is_empty(), "{name} holds the same shapes already");
        }
    }

    /// An incoming numbered group counts as an earlier migration only for a "Custom Shapes" group after it: dropping
    /// a group whose shapes an earlier group has leaves the first match of every name as it was. A "Custom Shapes"
    /// group before it is numbered and keeps its place, so a name-only `shape.presets.place` still finds its Badge
    /// before the "My Set" one.
    #[test]
    fn an_incoming_numbered_group_does_not_displace_an_earlier_custom_shapes_group() {
        use crate::presets::shapes::CUSTOM_GROUP;
        let incoming = vec![
            Group::new(CUSTOM_GROUP, vec![shape("Badge", 10.0)]),
            Group::new("My Set", vec![shape("Badge", 20.0)]),
            Group::new("Custom Shapes 1", vec![shape("Badge", 10.0)]),
        ];
        let fresh = new_shape_groups(&[], incoming);
        let names: Vec<&str> = fresh.iter().map(|g| g.name.as_str()).collect();
        assert_eq!(names, ["Custom Shapes 2", "My Set", "Custom Shapes 1"]);
        assert_eq!(fresh[0].items, vec![shape("Badge", 10.0)], "the first Badge is still the triangle group's");
        // After the numbered group, the same shapes are a copy of it: dropped.
        let incoming = vec![Group::new("Custom Shapes 1", vec![shape("Badge", 10.0)]), Group::new(CUSTOM_GROUP, vec![shape("Badge", 10.0)])];
        let names: Vec<String> = new_shape_groups(&[], incoming).into_iter().map(|g| g.name).collect();
        assert_eq!(names, ["Custom Shapes 1"]);
    }

    /// Many "Custom Shapes" groups get their numbered names without a search from 1 for each: 4,000 groups take well
    /// under a second (a search from 1 for each took billions of name compares).
    #[test]
    fn many_custom_shapes_groups_are_numbered_quickly() {
        use crate::presets::shapes::CUSTOM_GROUP;
        let incoming: Vec<Group<ShapePreset>> = (0..4000).map(|i| Group::new(CUSTOM_GROUP, vec![shape(&format!("S{i}"), 10.0)])).collect();
        let start = std::time::Instant::now();
        let fresh = new_shape_groups(&[], incoming);
        let took = start.elapsed();
        assert_eq!(fresh.len(), 4000);
        assert_eq!(fresh.last().map(|g| g.name.as_str()), Some("Custom Shapes 4000"));
        assert!(took < std::time::Duration::from_secs(2), "took {took:?}");
    }
}
