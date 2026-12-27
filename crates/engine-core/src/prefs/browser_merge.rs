//! Browser preference saves: three-way merge so a second tab's save keeps the other tab's
//! changes and keys this build does not know (#33633).

use serde_json::Value;

/// Merge this tab's preferences into what browser storage holds, keeping the other tab's and
/// newer builds' changes.
///
/// `base` is the stored document this tab last loaded or saved. Whatever `ours` changed since
/// then is written over `theirs`; every other key of `theirs` stays, including keys this build
/// does not know. Objects merge key by key, other values (arrays included) replace whole. A key
/// removed here since `base` is removed from `theirs` only when `theirs` still has the base value.
pub fn merge_changes(base: &Value, ours: &Value, theirs: &Value) -> Value {
    let mut theirs = theirs.clone();
    merge_into(base, ours, &mut theirs);
    theirs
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
                t.remove(k);
            }
        }
        (_, _, theirs) => *theirs = ours.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::merge_changes;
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
}
