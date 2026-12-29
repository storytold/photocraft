//! Keep RAW opening choices together with the presets they reference. Older builds replace
//! the ordinary preferences record on save, so these fields live in a separate record.
use serde_json::{Value, json};

const FIELDS: [&str; 4] = ["openingDefault", "overrideOpeningByCamera", "cameraOpeningDefaults", "developPresets"];

/// Move only the four linked fields out of an ordinary preferences record.
pub fn take(prefs: &mut Value) -> Value {
    let mut raw = json!({"openingDefault":"factory","overrideOpeningByCamera":false,"cameraOpeningDefaults":[],"developPresets":[]});
    if let Some(section) = prefs.get_mut("rawDefaults").and_then(Value::as_object_mut) {
        for field in FIELDS {
            if let Some(value) = section.remove(field) {
                raw[field] = value;
            }
        }
    }
    raw
}

pub fn restore(prefs: &mut Value, raw: &Value) -> Result<(), String> {
    let prefs = prefs.as_object_mut().ok_or("Invalid browser preferences")?;
    let section = prefs.entry("rawDefaults").or_insert_with(|| json!({})).as_object_mut().ok_or("Invalid RAW defaults")?;
    for field in FIELDS {
        section.insert(field.into(), raw.get(field).ok_or("Incomplete RAW opening preferences")?.clone());
    }
    Ok(())
}

/// A stale tab saving unrelated changes leaves the current record alone. Refuse competing
/// edits to the library rather than silently detaching camera choices from their definitions.
pub fn should_write(base: &Value, ours: &Value, stored: Option<&Value>) -> Result<bool, String> {
    if let Some(latest) = stored {
        if ours == base || ours == latest {
            return Ok(false);
        }
        if latest != base {
            return Err("RAW opening preferences changed in another tab. Reload before editing them.".into());
        }
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unrelated_save_from_a_stale_tab_cannot_remove_another_tabs_library() {
        let mut old = json!({"rawDefaults":{"resolution":240}});
        let base = take(&mut old);
        let mut fresh = json!({"rawDefaults":{"openingDefault":"preset:Bright","developPresets":[{"name":"Bright"}],"overrideOpeningByCamera":true,"cameraOpeningDefaults":[{"default":"camera"}]}});
        let latest = take(&mut fresh);
        assert!(should_write(&base, &latest, None).unwrap());
        assert!(!should_write(&base, &base, Some(&latest)).unwrap());
        // A pre-feature tab overwrote the ordinary record, which has no opening choices.
        restore(&mut old, &latest).unwrap();
        assert_eq!(take(&mut old), latest);
        assert_eq!(old["rawDefaults"]["resolution"], 240);
    }

    #[test]
    fn stale_library_edits_are_refused_and_intentional_reset_is_saved() {
        let base = take(&mut json!({}));
        let ours = take(&mut json!({"rawDefaults":{"openingDefault":"camera"}}));
        let latest = take(&mut json!({"rawDefaults":{"openingDefault":"preset:Bright"}}));
        assert!(should_write(&base, &ours, Some(&latest)).is_err());
        assert!(should_write(&latest, &base, Some(&latest)).unwrap());
        assert!(!should_write(&base, &latest, Some(&latest)).unwrap());
    }
}
