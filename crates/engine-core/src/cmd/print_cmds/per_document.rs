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
    let settings: photocraft_doc::PrintSettings = serde_json::from_value(p.clone()).map_err(|e| super::bad("file.print", e.to_string()))?;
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
    let settings = settings(p)?;
    // Validation precedes both mutations, and a closed asynchronous print source must never
    // write into the tab that happens to be active when the printer finishes.
    if let Some(st) = document.and_then(|id| s.docs.iter_mut().find(|st| st.doc.id == id))
        && st.doc.print_settings.unwrap_or_default() != settings
    {
        Arc::make_mut(st.doc_mut()).print_settings = Some(settings);
        st.bump_view_revision(false);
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
