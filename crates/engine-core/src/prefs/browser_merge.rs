//! Browser preference saves: three-way merge so a second tab's save keeps the other tab's
//! changes and keys this build does not know (#33633).

use super::InvalidPref;
use serde_json::Value;

/// Merge this tab's preferences into what browser storage holds, keeping the other tab's and
/// newer builds' changes.
///
/// `base` is the stored document this tab last loaded or saved. Whatever `ours` changed since
/// then is written over `theirs`; every other key of `theirs` stays, including keys this build
/// does not know. Objects merge key by key, other values (arrays included) replace whole. A key
/// removed here since `base` is removed from `theirs` only when `theirs` still has the base value.
#[cfg(test)]
pub fn merge_changes(base: &Value, ours: &Value, theirs: &Value) -> Value {
    merge_changes_repairing(base, ours, theirs, &[])
}

/// Like [`merge_changes`], after bringing `theirs` to the current stored format and persisting
/// `repairs` (values the load replaced with this tab's default). A repair replaces the stored
/// value only while it still equals the invalid value that was loaded, so another tab's later
/// edit is kept.
pub fn merge_changes_repairing(base: &Value, ours: &Value, theirs: &Value, repairs: &[InvalidPref]) -> Value {
    let mut theirs = theirs.clone();
    for repair in repairs {
        if get(&theirs, &repair.keys) != Some(&repair.value) {
            continue;
        }
        match get(base, &repair.keys).cloned() {
            Some(repaired) => {
                if let Some(slot) = get_mut(&mut theirs, &repair.keys) {
                    *slot = repaired;
                }
            }
            // The load dropped the entry (an unreadable map value): drop it from storage too.
            None => remove(&mut theirs, &repair.keys),
        }
    }
    super::saved::migrate_prefs_json(&mut theirs);
    settle_tool_keys(&mut theirs);
    let grid_before = grid_fields(&theirs);
    merge_into(base, ours, &mut theirs);
    if grid_fields(&theirs) != grid_before {
        keep_grid_spacing_in_range(&mut theirs);
    }
    theirs
}

/// Brings the tool keys stored under `shortcuts` to the form the load keeps (Shift with a
/// letter is the letter alone), so they compare equal to the base when this tab deletes one.
fn settle_tool_keys(theirs: &mut Value) {
    let Some(shortcuts) = theirs.get_mut("shortcuts").and_then(Value::as_object_mut) else { return };
    for (id, key) in shortcuts.iter_mut() {
        if !super::shortcuts::is_tool_key(id) {
            continue;
        }
        let Some(stored) = key.as_str().and_then(super::shortcuts::tool_key_stored) else { continue };
        *key = Value::String(stored);
    }
}

fn remove(value: &mut Value, keys: &[String]) {
    let Some((last, parents)) = keys.split_last() else { return };
    let parent = if parents.is_empty() { Some(value) } else { get_mut(value, parents) };
    if let Some(map) = parent.and_then(Value::as_object_mut) {
        map.remove(last);
    }
}

fn grid_fields(v: &Value) -> (Option<Value>, Option<Value>) {
    let grid = v.get("guidesGridAndSlices");
    (grid.and_then(|g| g.get("gridUnit")).cloned(), grid.and_then(|g| g.get("gridlineEvery")).cloned())
}

/// Two tabs can each write a valid half of the grid pair (the unit in one, the spacing in the
/// other) that is out of range together. When the merge changed either, the spacing is clamped
/// to the range of the merged unit, as resetting one of the two fields does.
fn keep_grid_spacing_in_range(merged: &mut Value) {
    let Some(grid) = merged.get_mut("guidesGridAndSlices").and_then(Value::as_object_mut) else { return };
    let default = super::GuidesGridAndSlices::default();
    let unit = match grid.get("gridUnit") {
        Some(unit) => match serde_json::from_value::<super::Unit>(unit.clone()) {
            Ok(unit) => unit,
            Err(_) => return,
        },
        None => default.grid_unit,
    };
    let spacing = match grid.get("gridlineEvery") {
        Some(spacing) => match spacing.as_f64() {
            Some(spacing) => spacing,
            None => return,
        },
        None => default.gridline_every,
    };
    let (lo, hi) = super::validate::gridline_range(unit);
    if !(lo..=hi).contains(&spacing) {
        grid.insert("gridlineEvery".into(), Value::from(spacing.clamp(lo, hi)));
    }
}

fn get<'a>(mut value: &'a Value, keys: &[String]) -> Option<&'a Value> {
    for key in keys {
        value = value.as_object()?.get(key)?;
    }
    Some(value)
}

fn get_mut<'a>(value: &'a mut Value, keys: &[String]) -> Option<&'a mut Value> {
    let (key, rest) = keys.split_first()?;
    let child = value.as_object_mut()?.get_mut(key)?;
    if rest.is_empty() { Some(child) } else { get_mut(child, rest) }
}

fn merge_into(base: &Value, ours: &Value, theirs: &mut Value) {
    if ours == base {
        return;
    }
    match (base, ours, theirs) {
        (Value::Object(b), Value::Object(o), Value::Object(t)) => {
            for (k, ov) in o {
                match (b.get(k), t.get_mut(k)) {
                    (Some(bv), Some(tv)) if k == "toolColors" => {
                        if bv != ov {
                            // Tool colours merge by role, keeping independent swatch edits and
                            // native CMYK picks from both tabs.
                            let merged = super::merge_tool_colors(bv, ov, tv);
                            *tv = merged;
                        }
                    }
                    (Some(bv), Some(tv)) => merge_into(bv, ov, tv),
                    // Removed there, unchanged here: it stays removed.
                    (Some(bv), None) if bv == ov => {}
                    _ => {
                        t.insert(k.clone(), ov.clone());
                    }
                }
            }
            for k in b.keys().filter(|k| !o.contains_key(*k)) {
                if t.get(k) == b.get(k) {
                    t.remove(k);
                }
            }
        }
        (_, _, theirs) => *theirs = ours.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::merge_changes;
    use crate::prefs::{SavedPrefsExt, merge_browser_preferences};
    use serde_json::json;

    #[test]
    fn another_tabs_change_and_unknown_keys_survive_a_save() {
        let base = json!({"k1": 1, "k2": 2});
        // Tab A changed k1; tab B changed k2; a newer build stored newKey.
        let theirs = json!({"k1": 10, "k2": 2, "newKey": true});
        let ours = json!({"k1": 1, "k2": 20});
        let merged = merge_changes(&base, &ours, &theirs);
        assert_eq!(merged["k1"], json!(10), "the other tab's change is kept");
        assert_eq!(merged["k2"], json!(20), "this tab's change is written");
        assert_eq!(merged["newKey"], json!(true), "a newer build's key is kept");
    }

    #[test]
    fn this_tabs_deletion_removes_only_an_unchanged_key() {
        let base = json!({"removed": 1, "changedElsewhere": 2, "arr": [1, 2]});
        let theirs = json!({"removed": 1, "changedElsewhere": 20, "arr": [1, 2], "unknown": 7});
        let ours = json!({"changedElsewhere": 2, "arr": [1, 2, 3]});
        let merged = merge_changes(&base, &ours, &theirs);
        assert!(merged.get("removed").is_none(), "this tab removed it and the other did not touch it");
        assert_eq!(merged["changedElsewhere"], json!(20), "the other tab's edit stays");
        assert_eq!(merged["arr"], json!([1, 2, 3]), "this tab's array replaces the stored one whole");
        assert_eq!(merged["unknown"], json!(7), "the stored unknown key stays");
    }

    #[test]
    fn tool_colour_roles_merge_independently() {
        let base = json!({"toolColors": crate::ToolState::saved_colors([crate::ToolState::PIXEL_COLORS, crate::ToolState::MASK_COLORS], &[])});
        let mut theirs = base.clone();
        theirs["toolColors"]["foreground"] = json!([0.2f32, 0.2f32, 0.2f32, 1.0f32].map(f64::from));
        let mut ours = base.clone();
        ours["toolColors"]["background"] = json!([0.0f32, 0.0f32, 1.0f32, 1.0f32].map(f64::from));
        let merged = merge_changes(&base, &ours, &theirs);
        assert!((merged["toolColors"]["foreground"][0].as_f64().unwrap() as f32 - 0.2).abs() < 1e-6, "the other tab's foreground");
        assert!((merged["toolColors"]["background"][2].as_f64().unwrap() as f32 - 1.0).abs() < 1e-6, "this tab's background");
    }

    #[test]
    fn this_tabs_deletion_keeps_a_key_another_tab_changed() {
        let base = json!({"removed": 1, "nested": {"removed": 1}});
        let ours = json!({"nested": {}});
        let theirs = json!({"removed": 2, "nested": {"removed": 3}});
        let merged = merge_changes(&base, &ours, &theirs);
        assert_eq!(merged["removed"], json!(2), "the other tab's edit survives this tab's deletion");
        assert_eq!(merged["nested"]["removed"], json!(3), "the same rule applies inside nested objects");
    }

    #[test]
    fn a_choice_made_after_loading_version_2_survives_save_and_reload() {
        let stored = json!({"version": 2, "type": {"showFontNamesInEnglish": true}});
        let mut session = crate::session();
        session.load_prefs_json(&stored.to_string()).unwrap();
        let base = session.prefs_value();
        assert_eq!(base["version"], json!(3));
        assert_eq!(base["type"]["showFontNamesInEnglish"], json!(false), "the old true reset to the default");
        session.execute("prefs.set", json!({"path": "type.showFontNamesInEnglish", "value": true})).unwrap();
        let ours = session.prefs_value();
        let merged = merge_browser_preferences(&base, &ours, &stored, &[]);
        assert_eq!(merged["version"], json!(3), "the stored version is migrated before the merge");
        assert_eq!(merged["type"]["showFontNamesInEnglish"], json!(true));
        let mut reloaded = crate::session();
        reloaded.load_prefs_json(&merged.to_string()).unwrap();
        assert!(reloaded.prefs().type_.show_font_names_in_english, "the choice survives reload");
    }

    #[test]
    fn an_unrelated_save_does_not_make_an_old_default_explicit() {
        let stored = json!({"version": 2, "type": {"showFontNamesInEnglish": true}, "general": {"beepWhenDone": false}});
        let mut session = crate::session();
        session.load_prefs_json(&stored.to_string()).unwrap();
        let base = session.prefs_value();
        let beep = !base["general"]["beepWhenDone"].as_bool().unwrap_or(false);
        session.execute("prefs.set", json!({"path": "general.beepWhenDone", "value": beep})).unwrap();
        let ours = session.prefs_value();
        let merged = merge_browser_preferences(&base, &ours, &stored, &[]);
        assert_eq!(merged["version"], json!(3));
        assert_eq!(merged["general"]["beepWhenDone"], json!(beep));
        assert!(merged["type"].get("showFontNamesInEnglish").is_none(), "the old default is not kept as an explicit choice");
        let mut reloaded = crate::session();
        reloaded.load_prefs_json(&merged.to_string()).unwrap();
        assert!(!reloaded.prefs().type_.show_font_names_in_english);
    }

    #[test]
    fn repairs_are_saved_over_the_invalid_value_but_not_a_newer_tab_edit() {
        let stored = json!({"version": 3, "fileHandling": {"recentFileCount": "ten"}});
        let mut session = crate::session();
        let invalid = session.load_prefs_json(&stored.to_string()).unwrap();
        assert_eq!(invalid.len(), 1, "{invalid:?}");
        let base = session.prefs_value();
        let repaired = base["fileHandling"]["recentFileCount"].clone();
        let merged = merge_browser_preferences(&base, &base, &stored, &invalid);
        assert_eq!(merged["fileHandling"]["recentFileCount"], repaired, "the repaired default is written over the invalid value");
        let newer = json!({"version": 3, "fileHandling": {"recentFileCount": 42}});
        let merged = merge_browser_preferences(&base, &base, &newer, &invalid);
        assert_eq!(merged["fileHandling"]["recentFileCount"], json!(42), "another tab's later edit wins");
    }

    #[test]
    fn a_dropped_invalid_entry_is_removed_from_storage_unless_another_tab_changed_it() {
        let stored = json!({"version": 3, "shortcuts": {"tools.select.move": "1"}});
        let mut session = crate::session();
        let invalid = session.load_prefs_json(&stored.to_string()).unwrap();
        assert_eq!(invalid.len(), 1, "{invalid:?}");
        let base = session.prefs_value();
        assert!(base["shortcuts"].get("tools.select.move").is_none(), "the load dropped the entry");
        let merged = merge_browser_preferences(&base, &base, &stored, &invalid);
        assert!(merged["shortcuts"].get("tools.select.move").is_none(), "the invalid entry is removed from storage");
        let newer = json!({"version": 3, "shortcuts": {"tools.select.move": "K"}});
        let merged = merge_browser_preferences(&base, &base, &newer, &invalid);
        assert_eq!(merged["shortcuts"]["tools.select.move"], json!("K"), "another tab's later choice stays");
    }

    #[test]
    fn resetting_a_tool_key_stored_with_shift_removes_it_but_keeps_another_tabs_choice() {
        let stored = json!({"version": 3, "shortcuts": {"tools.select.move": "Shift+Q"}});
        let mut session = crate::session();
        session.load_prefs_json(&stored.to_string()).unwrap();
        let base = session.prefs_value();
        assert_eq!(base["shortcuts"]["tools.select.move"], json!("Q"), "the load stores Shift with a letter as the letter");
        let mut ours = base.clone();
        ours["shortcuts"].as_object_mut().unwrap().remove("tools.select.move");
        let merged = merge_browser_preferences(&base, &ours, &stored, &[]);
        assert!(merged["shortcuts"].get("tools.select.move").is_none(), "the reset removes the stored override");
        let newer = json!({"version": 3, "shortcuts": {"tools.select.move": "Shift+K"}});
        let merged = merge_browser_preferences(&base, &ours, &newer, &[]);
        assert_eq!(merged["shortcuts"]["tools.select.move"], json!("K"), "another tab's choice is kept");
    }

    #[test]
    fn merged_grid_unit_and_spacing_stay_in_range_together() {
        let base = json!({"version": 3, "guidesGridAndSlices": {"gridUnit": "cm", "gridlineEvery": 2.0}});
        // This tab switched to pixels; another tab set a spacing only a centimetre grid takes.
        let mut ours = base.clone();
        ours["guidesGridAndSlices"]["gridUnit"] = json!("pixels");
        let mut theirs = base.clone();
        theirs["guidesGridAndSlices"]["gridlineEvery"] = json!(2000.0);
        let merged = merge_browser_preferences(&base, &ours, &theirs, &[]);
        assert_eq!(merged["guidesGridAndSlices"]["gridUnit"], json!("pixels"));
        assert_eq!(merged["guidesGridAndSlices"]["gridlineEvery"], json!(1000.0));
        // The other way round.
        let merged = merge_browser_preferences(&base, &theirs, &ours, &[]);
        assert_eq!(merged["guidesGridAndSlices"]["gridUnit"], json!("pixels"));
        assert_eq!(merged["guidesGridAndSlices"]["gridlineEvery"], json!(1000.0));
        // A valid pair is left as it is.
        let mut valid = base.clone();
        valid["guidesGridAndSlices"]["gridlineEvery"] = json!(500.0);
        let merged = merge_browser_preferences(&base, &ours, &valid, &[]);
        assert_eq!(merged["guidesGridAndSlices"]["gridlineEvery"], json!(500.0));
    }

    #[test]
    fn migration_never_lowers_a_newer_stored_version() {
        let base = json!({"version": 3, "general": {"beepWhenDone": false}});
        let ours = json!({"version": 3, "general": {"beepWhenDone": true}});
        let theirs = json!({"version": 9, "general": {"beepWhenDone": false}});
        let merged = merge_changes(&base, &ours, &theirs);
        assert_eq!(merged["version"], json!(9));
    }
}
