//! Document-owned settings are not image History state.

use photocraft_doc::Document;
use std::sync::Arc;

/// Carry live Print choices across a History restore without copying image tiles. File Revert
/// intentionally does not use this: opening the saved file restores its saved Print choices.
pub(crate) fn carry(current: &Document, incoming: &mut Arc<Document>) {
    if incoming.print_settings != current.print_settings {
        Arc::make_mut(incoming).print_settings = current.print_settings;
    }
}

/// Document-owned keys must never leak from the legacy last-job snapshot into another
/// document's Print dialog. Unknown keys retain their existing application-wide behavior.
const KEYS: &[&str] = &[
    "center",
    "top",
    "left",
    "scale",
    "scaleToFit",
    "cornerCropMarks",
    "centerCropMarks",
    "registrationMarks",
    "description",
    "labels",
    "emulsionDown",
    "bleed",
];

pub(super) fn settings(p: &serde_json::Value) -> crate::Result<photocraft_doc::PrintSettings> {
    use photocraft_doc::PrintSettings;
    use serde_json::Value;
    // Match layout's established optional-value semantics. In particular, null bleed means
    // zero, optional flags use their defaults, and an absent/nonpositive scale means 100%.
    let flag = |key: &str, default| p.get(key).and_then(Value::as_bool).unwrap_or(default);
    let center = flag("center", true);
    let position = |key: &str| -> crate::Result<f64> {
        match p.get(key) {
            None => Ok(0.0),
            Some(value) => {
                value.as_f64().or_else(|| center.then_some(0.0)).ok_or_else(|| super::bad("file.print", "print positions must be finite numbers in inches"))
            }
        }
    };
    let bleed = match p.get("bleed") {
        None | Some(Value::Null) => 0.0,
        Some(value) => value
            .as_f64()
            .filter(|value| value.is_finite() && *value >= 0.0)
            .ok_or_else(|| super::bad("file.print", "bleed is a width in inches, 0 or more"))?,
    };
    let settings = PrintSettings {
        center,
        top: position("top")?,
        left: position("left")?,
        scale: p.get("scale").and_then(Value::as_f64).filter(|value| *value > 0.0).unwrap_or(100.0),
        scale_to_fit: flag("scaleToFit", false),
        corner_crop_marks: flag("cornerCropMarks", false),
        center_crop_marks: flag("centerCropMarks", false),
        registration_marks: flag("registrationMarks", false),
        description: flag("description", false),
        labels: flag("labels", false),
        emulsion_down: flag("emulsionDown", false),
        bleed,
    };
    if !settings.is_valid() {
        return Err(super::bad("file.print", "Print position, scale and bleed must be finite; scale must be positive and bleed nonnegative"));
    }
    Ok(settings)
}

/// Opens Print from global choices plus this document's own choices, never the previous
/// document's placement. None and an explicitly reset record both seed effective defaults.
pub(super) fn seed(s: &crate::Session) -> serde_json::Value {
    let mut last = super::last_print(s).unwrap_or_else(|| serde_json::json!({}));
    let Some(fields) = last.as_object_mut() else { return serde_json::json!({}) };
    for key in KEYS {
        fields.remove(*key);
    }
    let settings = s.active().and_then(|st| st.doc.print_settings).unwrap_or_default();
    if let Ok(serde_json::Value::Object(owned)) = serde_json::to_value(settings) {
        fields.extend(owned);
    }
    last
}

pub(super) fn remember(s: &mut crate::Session, document: Option<photocraft_doc::DocId>, p: &serde_json::Value) -> crate::Result<()> {
    remember_with_provenance(s, document, p, false)
}

/// A successfully completed Print establishes durable document ownership even at defaults.
/// Done without a change stays untouched, including its legacy never-printed One Copy behavior.
pub(super) fn printed(s: &mut crate::Session, document: Option<photocraft_doc::DocId>, p: &serde_json::Value) -> crate::Result<()> {
    remember_with_provenance(s, document, p, true)
}

fn remember_with_provenance(s: &mut crate::Session, document: Option<photocraft_doc::DocId>, p: &serde_json::Value, printed: bool) -> crate::Result<()> {
    let settings = settings(p)?;
    // Validation precedes both mutations, and a closed asynchronous print source must never
    // write into the tab that happens to be active when the printer finishes.
    if let Some(st) = document.and_then(|id| s.docs.iter_mut().find(|st| st.doc.id == id)) {
        if st.doc.print_settings.unwrap_or_default() != settings {
            Arc::make_mut(st.doc_mut()).print_settings = Some(settings);
            st.print_settings_generation = st.print_settings_generation.wrapping_add(1);
            st.bump_view_revision(false);
        } else if printed && st.doc.print_settings.is_none() {
            // This changes provenance, not effective placement. Preserve cleanliness, revision,
            // damage and History, but save the explicit defaults on the next normal file save.
            Arc::make_mut(st.doc_mut()).print_settings = Some(settings);
        }
    }
    let mut remembered = p.clone();
    if let Some(fields) = remembered.as_object_mut() {
        for key in ["output", "dryRun", "send", "printable", "labelText"] {
            fields.remove(key);
        }
    }
    // This complete snapshot remains solely for Print One Copy's unmeasured never-printed
    // fallback. Dialog seeding always filters its document keys above.
    if s.prefs().dialogs.get(super::REMEMBERED) != Some(&remembered) {
        let kept = remembered.clone();
        s.prefs.edit(|prefs| {
            prefs.dialogs.insert(super::REMEMBERED.into(), kept);
        });
    }
    s.file_menu.last_print = Some(remembered);
    Ok(())
}

pub(super) fn seed_one_copy(s: &crate::Session) -> serde_json::Value {
    if s.active().is_some_and(|st| st.doc.print_settings.is_some()) { seed(s) } else { super::last_print(s).unwrap_or_else(|| serde_json::json!({})) }
}
