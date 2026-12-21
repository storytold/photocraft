//! Document-owned settings are not image History state.

use photocraft_doc::{DocId, Document, PrintSettings};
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
pub(super) const KEYS: &[&str] = &[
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

/// Sets the active document's portable layout without changing this machine's Print preferences.
pub(super) fn remember_layout(s: &mut crate::Session, p: &serde_json::Value) -> crate::Result<()> {
    let settings = settings(p)?;
    let st = s.active_mut().ok_or(crate::EngineError::NoDocument)?;
    apply_settings(st, settings, false);
    Ok(())
}

pub(super) fn remember(s: &mut crate::Session, document: Option<photocraft_doc::DocId>, p: &serde_json::Value) -> crate::Result<()> {
    remember_with_provenance(s, document, p, false, &[])
}

/// A successfully completed Print establishes durable document ownership even at defaults.
/// Done without a change stays untouched, including its legacy never-printed One Copy behavior.
pub(super) fn printed(s: &mut crate::Session, document: Option<photocraft_doc::DocId>, p: &serde_json::Value, borrowed_layout: &[&str]) -> crate::Result<()> {
    remember_with_provenance(s, document, p, true, borrowed_layout)
}

fn remember_with_provenance(
    s: &mut crate::Session,
    document: Option<photocraft_doc::DocId>,
    p: &serde_json::Value,
    printed: bool,
    borrowed_layout: &[&str],
) -> crate::Result<()> {
    let settings = settings(p)?;
    // Validation precedes both mutations, and a closed asynchronous print source must never
    // write into the tab that happens to be active when the printer finishes.
    let locked = printed && document.is_some_and(|id| s.job_locks(id));
    if let Some(st) = document.and_then(|id| s.docs.iter_mut().find(|st| st.doc.id == id)) {
        if locked {
            // Print does not lock its source. A concurrent Save or filter still owns the original
            // Arc, even if we would only materialize otherwise implicit defaults.
            if st.doc.print_settings != Some(settings) && st.deferred_print_settings.is_none() {
                st.deferred_print_settings =
                    Some(DeferredPrintSettings { previous: st.doc.print_settings, generation: st.print_settings_generation, printed: settings });
            }
        } else {
            apply_settings(st, settings, printed);
        }
    }
    let mut remembered = p.clone();
    if let Some(fields) = remembered.as_object_mut() {
        for key in ["output", "dryRun", "send", "printable", "labelText"] {
            fields.remove(key);
        }
    }
    // Implicit document settings are only for that job. Read the previous fallback now, so an
    // asynchronous completion also cannot undo a newer explicit global layout choice.
    if !borrowed_layout.is_empty()
        && let Some(fields) = remembered.as_object_mut()
    {
        let previous = super::last_print(s);
        for &key in borrowed_layout {
            if let Some(value) = previous.as_ref().and_then(|previous| previous.get(key)) {
                fields.insert(key.into(), value.clone());
            } else {
                fields.remove(key);
            }
        }
    }
    // Ordinary Print dialog seeding always filters the document keys from this snapshot.
    if s.prefs().dialogs.get(super::REMEMBERED) != Some(&remembered) {
        let kept = remembered.clone();
        s.prefs.edit(|prefs| {
            prefs.dialogs.insert(super::REMEMBERED.into(), kept);
        });
    }
    s.file_menu.last_print = Some(remembered);
    Ok(())
}

/// A successful Print's settings waiting for a different job to release this open document.
#[derive(Clone, Copy, Debug, craft_ui_macros::PlainData)]
pub(crate) struct DeferredPrintSettings {
    previous: Option<PrintSettings>,
    generation: u64,
    printed: PrintSettings,
}

/// Once the job has applied or been cancelled, record the Print without invalidating its snapshot.
pub(crate) fn apply_unlocked_print_settings(s: &mut crate::Session, document: Option<DocId>) {
    let Some(document) = document.filter(|id| !s.job_locks(*id)) else { return };
    if let Some(st) = s.docs.iter_mut().find(|st| st.doc.id == document)
        && let Some(pending) = st.deferred_print_settings.take()
        && st.doc.print_settings == pending.previous
        && st.print_settings_generation == pending.generation
    {
        apply_settings(st, pending.printed, true);
    }
}

fn apply_settings(st: &mut crate::DocState, settings: PrintSettings, printed: bool) {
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

pub(super) fn seed_one_copy(s: &crate::Session) -> serde_json::Value {
    if s.active().is_some_and(|st| st.doc.print_settings.is_some()) { seed(s) } else { super::last_print(s).unwrap_or_else(|| serde_json::json!({})) }
}
