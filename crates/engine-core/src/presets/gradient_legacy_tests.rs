//! #17550: `gradient.presets.appendLegacy` appends one Legacy Gradients group holding eleven subgroups in the
//! measured order and sizes (146 gradients, all our own colours); running it twice appends a second group, and
//! deleting the parent group removes its subgroups too. Select/apply and the generic edits find gradients in
//! subgroups; saved groups without subgroups still load.

use serde_json::json;

use super::{GradientPreset, Group, legacy};

const SUBGROUPS: &[(&str, usize)] = &[
    ("Legacy Default Gradients", 16),
    ("Color Harmonies 1", 16),
    ("Color Harmonies 2", 13),
    ("Metals", 5),
    ("Neutral Density", 16),
    ("Noise Samples", 11),
    ("Pastels", 8),
    ("Photographic Toning", 38),
    ("Simple", 14),
    ("Special Effects", 5),
    ("Spectrums", 4),
];

fn total(groups: &[serde_json::Value]) -> usize {
    groups
        .iter()
        .map(|g| {
            g["presets"].as_array().map_or(0, Vec::len)
                + g["subgroups"].as_array().map_or(0, |subs| subs.iter().map(|sg| sg["presets"].as_array().map_or(0, Vec::len)).sum::<usize>())
        })
        .sum()
}

#[test]
fn legacy_group_has_the_eleven_measured_subgroups() {
    let group = legacy();
    assert_eq!(group.name, "Legacy Gradients");
    assert!(group.items.is_empty(), "the parent holds only subgroups");
    assert_eq!(group.subgroups.len(), SUBGROUPS.len());
    let mut sum = 0;
    for (sg, &(name, n)) in group.subgroups.iter().zip(SUBGROUPS) {
        assert_eq!(sg.name, name);
        assert_eq!(sg.items.len(), n, "{name}");
        for p in &sg.items {
            assert!(p.stops.len() >= 2, "{} needs at least two colour stops", p.name);
            assert!(p.stops.iter().all(|(t, _)| (0.0..=1.0).contains(t)), "{} stops stay in 0..=1", p.name);
        }
        sum += n;
    }
    assert_eq!(sum, 146);
    assert_eq!(group.item_count(), 146);

    // Legacy Default Gradients starts with the three Basics gradients.
    let basics = &group.subgroups[0].items;
    assert_eq!(basics[0].name, "Foreground to Background");
    assert_eq!(basics[1].name, "Foreground to Transparent");
    assert_eq!(basics[2].name, "Black, White");
    // The named ramps of the other small subgroups are present.
    let names = |i: usize| group.subgroups[i].items.iter().map(|p| p.name.as_str()).collect::<Vec<_>>();
    assert_eq!(names(3), ["Gold", "Copper", "Silver", "Chrome", "Bronze"]);
    assert_eq!(names(10), ["Spectrum", "Warm Spectrum", "Cool Spectrum", "Pastel Spectrum"]);
}

#[test]
fn append_legacy_twice_then_delete_the_parent_groups() {
    let mut s = crate::session();
    let listed = |s: &mut crate::Session| s.execute("gradient.presets.list", json!({})).unwrap()["groups"].as_array().unwrap().clone();
    assert_eq!(total(&listed(&mut s)), 183);

    let out = s.execute("gradient.presets.appendLegacy", json!({})).unwrap();
    assert_eq!(out["group"], "Legacy Gradients");
    let groups = listed(&mut s);
    assert_eq!(total(&groups), 329, "183 defaults + 146 legacy");
    let legacy_json = groups.last().unwrap();
    assert_eq!(legacy_json["name"], "Legacy Gradients");
    let subs = legacy_json["subgroups"].as_array().unwrap();
    assert_eq!(subs.len(), SUBGROUPS.len());
    for (sg, &(name, n)) in subs.iter().zip(SUBGROUPS) {
        assert_eq!(sg["name"], name);
        assert_eq!(sg["presets"].as_array().unwrap().len(), n, "{name}");
    }

    s.execute("gradient.presets.appendLegacy", json!({})).unwrap();
    assert_eq!(total(&listed(&mut s)), 475, "a second append is a second group, no merge");

    // Deleting the parent group removes its subgroups and their gradients with it.
    let out = s.execute("gradient.presets.edit", json!({"action": "deleteGroup", "group": "Legacy Gradients"})).unwrap();
    assert_eq!(out["deleted"], 146);
    assert_eq!(total(&listed(&mut s)), 329);
    s.execute("gradient.presets.edit", json!({"action": "deleteGroup", "group": "Legacy Gradients"})).unwrap();
    assert_eq!(total(&listed(&mut s)), 183);
}

#[test]
fn select_and_edits_find_gradients_in_subgroups() {
    let mut s = crate::session();
    s.execute("gradient.presets.appendLegacy", json!({})).unwrap();
    let out = s.execute("gradient.presets.select", json!({"preset": "Spectrum"})).unwrap();
    assert_eq!(out["current"]["name"], "Spectrum", "select finds a subgroup gradient by name alone");
    let out = s.execute("gradient.presets.select", json!({"preset": "Gold", "group": "Metals"})).unwrap();
    assert_eq!(out["current"]["name"], "Gold", "and qualified by its subgroup");
    assert!(s.execute("gradient.presets.select", json!({"preset": "No Such Gradient"})).is_err());

    // The generic edits reach subgroup items too.
    s.execute("gradient.presets.edit", json!({"action": "rename", "preset": "Gold", "name": "Gold-ish"})).unwrap();
    let v = s.execute("gradient.presets.list", json!({})).unwrap();
    let metals = v["groups"].as_array().unwrap().last().unwrap()["subgroups"].as_array().unwrap()[3]["presets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["name"].as_str().unwrap_or_default().to_string())
        .collect::<Vec<_>>();
    assert_eq!(metals[0], "Gold-ish");
    s.execute("gradient.presets.edit", json!({"action": "delete", "preset": "Gold-ish"})).unwrap();
    let v = s.execute("gradient.presets.list", json!({})).unwrap();
    assert_eq!(total(v["groups"].as_array().unwrap()), 328, "the renamed subgroup preset deleted");
}

#[test]
fn subgroup_destinations_resolve_without_creating_top_groups() {
    let mut s = crate::session();
    s.execute("gradient.presets.appendLegacy", json!({})).unwrap();
    let listed = |s: &mut crate::Session| s.execute("gradient.presets.list", json!({})).unwrap()["groups"].as_array().unwrap().clone();
    let subgroup_len = |groups: &[serde_json::Value], parent: &str, sub: &str| {
        groups
            .iter()
            .find(|g| g["name"] == parent)
            .and_then(|g| g["subgroups"].as_array())
            .and_then(|subs| subs.iter().find(|sg| sg["name"] == sub))
            .map(|sg| sg["presets"].as_array().unwrap().len())
    };

    // Move Gold by its subgroup name alone: no top-level "Photographic Toning" group is created.
    s.execute("gradient.presets.edit", json!({"action": "move", "preset": "Gold", "group": "Metals", "to": "Photographic Toning"})).unwrap();
    let groups = listed(&mut s);
    assert_eq!(subgroup_len(&groups, "Legacy Gradients", "Metals"), Some(4));
    assert_eq!(subgroup_len(&groups, "Legacy Gradients", "Photographic Toning"), Some(39));
    assert!(!groups.iter().any(|g| g["name"] == "Photographic Toning"), "no top group was created");
    assert_eq!(total(&groups), 329, "the move kept every preset");

    // With "parent", the subgroup inside that parent wins over the like-named top-level group.
    s.execute("gradient.presets.edit", json!({"action": "move", "preset": "Chrome", "group": "Metals", "to": "Pastels", "parent": "Legacy Gradients"}))
        .unwrap();
    let groups = listed(&mut s);
    assert_eq!(subgroup_len(&groups, "Legacy Gradients", "Pastels"), Some(9), "the nested Pastels subgroup gained it");
    assert_eq!(groups.iter().find(|g| g["name"] == "Pastels").unwrap()["presets"].as_array().unwrap().len(), 9, "the top-level Pastels group is unchanged");

    // renameGroup/deleteGroup with "parent" act on the subgroup, not the like-named top group.
    s.execute("gradient.presets.edit", json!({"action": "renameGroup", "group": "Metals", "parent": "Legacy Gradients", "name": "Shiny Metals"})).unwrap();
    let groups = listed(&mut s);
    assert_eq!(subgroup_len(&groups, "Legacy Gradients", "Shiny Metals"), Some(3));
    let out = s.execute("gradient.presets.edit", json!({"action": "deleteGroup", "group": "Pastels", "parent": "Legacy Gradients"})).unwrap();
    assert_eq!(out["deleted"], 9);
    let groups = listed(&mut s);
    assert_eq!(subgroup_len(&groups, "Legacy Gradients", "Pastels"), None, "the nested Pastels subgroup is gone");
    assert!(groups.iter().any(|g| g["name"] == "Pastels"), "the top-level Pastels group remains");
}

/// A move whose parent-qualified subgroup destination does not exist errors before anything is
/// taken out: the preset stays where it was and can still be moved by a retry.
#[test]
fn a_move_to_a_missing_subgroup_destination_removes_nothing() {
    let mut s = crate::session();
    s.execute("gradient.presets.appendLegacy", json!({})).unwrap();
    let listed = |s: &mut crate::Session| s.execute("gradient.presets.list", json!({})).unwrap()["groups"].as_array().unwrap().clone();

    let err = s
        .execute("gradient.presets.edit", json!({"action": "move", "preset": "Gold", "group": "Metals", "to": "Missing", "parent": "Legacy Gradients"}))
        .unwrap_err();
    assert!(err.to_string().contains("no subgroup"), "{err}");
    let groups = listed(&mut s);
    assert_eq!(total(&groups), 329, "the failed move removed nothing");
    let metals = groups.iter().find(|g| g["name"] == "Legacy Gradients").unwrap()["subgroups"].as_array().unwrap()[3]["presets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["name"].as_str().unwrap_or_default())
        .collect::<Vec<_>>();
    assert_eq!(metals.first(), Some(&"Gold"), "Gold is still in Metals");

    // The retry with a real destination works.
    s.execute(
        "gradient.presets.edit",
        json!({"action": "move", "preset": "Gold", "group": "Metals", "to": "Photographic Toning", "parent": "Legacy Gradients"}),
    )
    .unwrap();
    assert_eq!(total(&listed(&mut s)), 329);
}

#[test]
fn groups_saved_without_subgroups_still_load() {
    // The pre-#17550 saved shape: no "subgroups" key.
    let old: Group<GradientPreset> = serde_json::from_value(json!({"name": "Basics", "items": []})).unwrap();
    assert!(old.subgroups.is_empty());
    assert_eq!(old.item_count(), 0);

    // And a legacy group round-trips with its subgroups.
    let saved = serde_json::to_value(legacy()).unwrap();
    let back: Group<GradientPreset> = serde_json::from_value(saved).unwrap();
    assert_eq!(back, legacy());
}
