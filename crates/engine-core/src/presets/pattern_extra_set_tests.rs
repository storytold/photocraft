//! #31583: `pattern.presets.appendLegacy` appends one Legacy Patterns group holding four subgroups of
//! clean-room procedural seamless patterns at the end of the library, without a history step; running it
//! again appends a second independent group; subgroup patterns work with select, apply, edit and persistence.

use std::collections::HashSet;

use photocraft_geom::Rect;
use serde_json::{Value, json};

use super::{Group, LEGACY_GROUP, legacy_templates};
use crate::presets::PresetsExt;

const EXPECTED_SUBGROUPS: &[(&str, usize)] = &[("Geometric", 8), ("Weaves", 6), ("Surfaces", 6), ("Halftones", 6)];

fn total_patterns(groups: &[Value]) -> usize {
    groups
        .iter()
        .map(|g| {
            g["patterns"].as_array().map_or(0, Vec::len)
                + g["subgroups"].as_array().map_or(0, |subs| subs.iter().map(|sg| sg["patterns"].as_array().map_or(0, Vec::len)).sum::<usize>())
        })
        .sum()
}

fn listed_groups(s: &mut crate::Session) -> Vec<Value> {
    s.execute("pattern.presets.list", json!({})).unwrap()["groups"].as_array().unwrap().clone()
}

#[test]
fn append_legacy_adds_one_group_with_subgroups_and_no_history_step() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 64, "height": 64})).unwrap();
    let history_before = s.active().unwrap().history.past_len();
    let groups_before = listed_groups(&mut s);
    let builtin_count = total_patterns(&groups_before);

    let out = s.execute("pattern.presets.appendLegacy", json!({})).unwrap();
    assert_eq!(out["group"], LEGACY_GROUP);
    assert_eq!(s.active().unwrap().history.past_len(), history_before, "appending patterns must not add a history step");

    let groups = listed_groups(&mut s);
    assert_eq!(groups.len(), groups_before.len() + 1, "one top-level group appended");
    assert_eq!(&groups[..groups_before.len()], &groups_before[..], "existing groups and patterns are unchanged");

    let added = groups.last().unwrap();
    assert_eq!(added["name"], LEGACY_GROUP);
    assert!(added["patterns"].as_array().unwrap().is_empty(), "parent holds subgroups only");
    let subs = added["subgroups"].as_array().unwrap();
    assert_eq!(subs.len(), EXPECTED_SUBGROUPS.len());

    let mut expected_added = 0usize;
    let mut seen_ids = HashSet::new();
    let mut seen_names = HashSet::new();
    for (sg, &(name, count)) in subs.iter().zip(EXPECTED_SUBGROUPS) {
        assert_eq!(sg["name"], name);
        let pats = sg["patterns"].as_array().unwrap();
        assert_eq!(pats.len(), count, "{name}");
        for pat in pats {
            let id = pat["id"].as_str().unwrap();
            let pname = pat["name"].as_str().unwrap();
            let w = pat["width"].as_u64().unwrap();
            let h = pat["height"].as_u64().unwrap();
            assert!(!id.is_empty());
            assert!(!pname.is_empty());
            assert!(w > 0 && h > 0, "{pname} must have non-zero tile dimensions");
            assert!(seen_ids.insert(id.to_string()), "duplicate pattern id {id}");
            assert!(seen_names.insert(pname.to_string()), "duplicate pattern name {pname}");
        }
        expected_added += count;
    }
    assert_eq!(total_patterns(&groups), builtin_count + expected_added);
    assert_eq!(out["patterns"], builtin_count + expected_added);
    assert!(!groups.iter().any(|g| g["name"] == "Patterns"), "sync must not treat subgroup patterns as loose");

    // Every generated template is paintable and has non-trivial pixel variation.
    for (_, patterns) in legacy_templates() {
        for pat in patterns {
            assert!(pat.is_paintable(), "{} must be paintable", pat.name);
            let px = pat.surface.read_region(Rect::from_xywh(0, 0, pat.width, pat.height));
            let first = &px[..3];
            let (chunks, _) = px.as_chunks::<3>();
            assert!(chunks.iter().any(|c| c.as_slice() != first), "{} must not be a flat solid tile", pat.name);
        }
    }
}

#[test]
fn append_legacy_twice_adds_independent_groups_and_delete_group_preserves_other() {
    let mut s = crate::session();
    let base_groups = listed_groups(&mut s);
    let base_count = total_patterns(&base_groups);
    let extra_count: usize = EXPECTED_SUBGROUPS.iter().map(|(_, n)| *n).sum();

    s.execute("pattern.presets.appendLegacy", json!({})).unwrap();
    s.execute("pattern.presets.appendLegacy", json!({})).unwrap();

    let groups = listed_groups(&mut s);
    assert_eq!(groups.len(), base_groups.len() + 2, "running twice appends a second group");
    assert_eq!(&groups[..base_groups.len()], &base_groups[..], "existing groups stay unchanged");
    assert_eq!(total_patterns(&groups), base_count + extra_count * 2);

    // Every library pattern has a distinct ID even across repeated appends.
    let ids: HashSet<&str> = s.patterns.items.iter().map(|p| p.id.as_str()).collect();
    assert_eq!(ids.len(), s.patterns.items.len(), "library pattern IDs remain unique");

    // A repeat append takes a name of its own, so a group command reaches the copy it names and no other.
    let names: Vec<&str> = groups.iter().rev().take(2).map(|g| g["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["Legacy Patterns 2", LEGACY_GROUP]);

    // Deleting the second copy removes only its own patterns; the first stays intact.
    let first_pattern = s.presets().pattern_groups[base_groups.len()].subgroups[0].items[0].clone();
    let del2 = s.execute("pattern.presets.edit", json!({"action": "deleteGroup", "group": "Legacy Patterns 2"})).unwrap();
    assert_eq!(del2["deleted"], extra_count);
    let after_second_delete = listed_groups(&mut s);
    assert_eq!(total_patterns(&after_second_delete), base_count + extra_count);
    assert_eq!(after_second_delete.last().unwrap()["name"], LEGACY_GROUP);
    assert!(s.presets().pattern_groups.last().unwrap().all_items().contains(&&first_pattern));

    // Appending again reuses the freed name; deleting the first copy restores the base library.
    let again = s.execute("pattern.presets.appendLegacy", json!({})).unwrap();
    assert_eq!(again["group"], "Legacy Patterns 2");
    s.execute("pattern.presets.edit", json!({"action": "deleteGroup", "group": "Legacy Patterns 2"})).unwrap();
    let del1 = s.execute("pattern.presets.edit", json!({"action": "deleteGroup", "group": LEGACY_GROUP})).unwrap();
    assert_eq!(del1["deleted"], extra_count);
    assert_eq!(total_patterns(&listed_groups(&mut s)), base_count);
    assert_eq!(s.patterns.items.len(), base_count);
}

#[test]
fn delete_group_counts_only_the_patterns_it_removes_from_the_library() {
    let mut s = crate::session();
    s.execute("pattern.presets.appendLegacy", json!({})).unwrap();
    let kept = s.presets().pattern_groups.last().unwrap().subgroups[0].items[0].clone();
    // A second group lists one of the patterns too, so deleting the Legacy group keeps it in the library.
    s.presets_mut().pattern_groups.insert(0, Group::new("Shared", vec![kept.clone()]));
    let extra_count: usize = EXPECTED_SUBGROUPS.iter().map(|(_, n)| *n).sum();
    let del = s.execute("pattern.presets.edit", json!({"action": "deleteGroup", "group": LEGACY_GROUP})).unwrap();
    assert_eq!(del["deleted"], extra_count - 1);
    assert!(s.patterns.items.iter().any(|p| p.id == kept));
}

#[test]
fn subgroup_patterns_select_apply_and_subgroup_edits_work() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 48, "height": 48})).unwrap();
    s.execute("pattern.presets.appendLegacy", json!({})).unwrap();

    let selected = s.execute("pattern.presets.select", json!({"pattern": "Hexagons"})).unwrap();
    assert_eq!(selected["name"], "Hexagons");
    let applied = s.execute("pattern.presets.apply", json!({"pattern": "Tartan"})).unwrap();
    assert!(applied["layer"].as_u64().is_some(), "pattern.presets.apply creates a Pattern Fill layer");

    // Rename and delete a single subgroup using "parent".
    s.execute("pattern.presets.edit", json!({"action": "renameGroup", "group": "Weaves", "parent": LEGACY_GROUP, "name": "Fabrics"})).unwrap();
    let groups = listed_groups(&mut s);
    let subs = groups.last().unwrap()["subgroups"].as_array().unwrap();
    assert!(subs.iter().any(|sg| sg["name"] == "Fabrics"));
    assert!(!subs.iter().any(|sg| sg["name"] == "Weaves"));

    let del = s.execute("pattern.presets.edit", json!({"action": "deleteGroup", "group": "Fabrics", "parent": LEGACY_GROUP})).unwrap();
    assert_eq!(del["deleted"], 6);
    let groups_after = listed_groups(&mut s);
    assert!(!groups_after.iter().any(|g| g["name"] == "Patterns"), "deleted subgroup patterns are removed from library, not made loose");
    assert_eq!(groups_after.last().unwrap()["subgroups"].as_array().unwrap().len(), EXPECTED_SUBGROUPS.len() - 1);
}

#[test]
fn appended_patterns_and_subgroups_survive_persistence_round_trip() {
    let mut s = crate::session();
    s.execute("pattern.presets.appendLegacy", json!({})).unwrap();

    // Every appended pattern is distinct from the shipped built-ins, so preset_store persists it.
    let builtins = crate::pattern_cmds::builtin();
    let legacy_group = s.presets().pattern_groups.last().unwrap();
    for id in legacy_group.all_items() {
        let pat = s.patterns.items.iter().find(|p| &p.id == id).expect("pattern in library");
        assert!(!crate::pattern_cmds::is_pristine_builtin(pat, &builtins), "{} must be persisted by preset_store", pat.name);
    }

    // Group<String> with subgroups round-trips through PresetState JSON persistence and sync().
    let saved_presets = s.presets().to_json(&s);
    let saved_patterns = s.patterns.items.clone();

    let mut reloaded = crate::session();
    reloaded.patterns.items = saved_patterns;
    reloaded.load_presets_json(saved_presets);
    super::sync(&mut reloaded);

    let reloaded_groups = listed_groups(&mut reloaded);
    let reloaded_legacy = reloaded_groups.last().unwrap();
    assert_eq!(reloaded_legacy["name"], LEGACY_GROUP);
    let subs = reloaded_legacy["subgroups"].as_array().unwrap();
    assert_eq!(subs.len(), EXPECTED_SUBGROUPS.len());
    for (sg, &(name, count)) in subs.iter().zip(EXPECTED_SUBGROUPS) {
        assert_eq!(sg["name"], name);
        assert_eq!(sg["patterns"].as_array().unwrap().len(), count);
    }
    assert!(!reloaded_groups.iter().any(|g| g["name"] == "Patterns"));

    // Groups saved without a "subgroups" field still load cleanly.
    let old: Group<String> = serde_json::from_value(json!({"name": "Geometric", "items": ["abc"]})).unwrap();
    assert!(old.subgroups.is_empty());
}

#[test]
fn append_refuses_a_copy_the_names_could_not_recognise_and_changes_nothing() {
    let mut s = crate::session();
    let template = legacy_templates()[0].1[0].clone();
    // Every id append could derive for this template is taken already, so the next copy would be past the limit.
    let taken: Vec<String> = (2..=super::LEGACY_COPIES_RECOGNISED).map(|copy| super::derived_id(&template.id, copy)).collect();
    s.presets_mut().pattern_groups.push(Group::new("Held", taken));
    s.patterns.upsert(template);
    let (groups, library) = (s.presets().pattern_groups.len(), s.patterns.items.len());
    assert!(s.execute("pattern.presets.appendLegacy", json!({})).is_err());
    assert_eq!((s.presets().pattern_groups.len(), s.patterns.items.len()), (groups, library), "a refusal adds nothing");
}

#[test]
fn append_leaves_folders_naming_patterns_the_library_does_not_hold_yet() {
    // While the preset store loads, a saved folder names patterns that are not in the library yet.
    let mut s = crate::session();
    s.presets_mut().pattern_groups.push(Group::new("Mine", vec!["saved-later".to_string()]));
    s.execute("pattern.presets.appendLegacy", json!({})).unwrap();
    let mine = s.presets().pattern_groups.iter().find(|g| g.name == "Mine").expect("the folder stays");
    assert_eq!(mine.items, ["saved-later"]);
}

#[test]
fn a_reused_id_does_not_keep_a_stored_preview_entry() {
    let mut s = crate::session();
    let template = legacy_templates()[0].1[0].clone();
    s.patterns.stored.insert(template.id.clone(), (512, 512));
    s.execute("pattern.presets.appendLegacy", json!({})).unwrap();
    assert!(!s.patterns.stored.contains_key(&template.id), "the generated pixels are the pattern");
    let added = s.patterns.items.iter().find(|p| p.id == template.id).expect("the pattern is in the library");
    assert!(crate::pattern_cmds::full(&s, added).is_ok(), "full reads the pattern itself, not the store");
}
