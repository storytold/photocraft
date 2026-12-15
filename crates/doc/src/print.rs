//! Document-owned Print layout and marks. Printer and color-management choices belong to Preferences.

use serde::{Deserialize, Serialize};

/// Print choices saved with this document, independent of its undoable image edits.
/// Distances are inches and `scale` is a percentage. New documents use these defaults.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, craft_ui_macros::PlainData)]
#[serde(default, rename_all = "camelCase")]
pub struct PrintSettings {
    pub center: bool,
    pub top: f64,
    pub left: f64,
    pub scale: f64,
    pub scale_to_fit: bool,
    pub corner_crop_marks: bool,
    pub center_crop_marks: bool,
    pub registration_marks: bool,
    pub description: bool,
    pub labels: bool,
    pub emulsion_down: bool,
    pub bleed: f64,
}

impl Default for PrintSettings {
    fn default() -> Self {
        Self {
            center: true,
            top: 0.0,
            left: 0.0,
            scale: 100.0,
            scale_to_fit: false,
            corner_crop_marks: false,
            center_crop_marks: false,
            registration_marks: false,
            description: false,
            labels: false,
            emulsion_down: false,
            bleed: 0.0,
        }
    }
}

impl PrintSettings {
    /// Reject malformed file metadata before it can seed a print layout. Page-dependent
    /// constraints, including the widest bleed, are still checked by the Print command.
    pub fn is_valid(&self) -> bool {
        self.top.is_finite() && self.left.is_finite() && self.scale.is_finite() && self.scale > 0.0 && self.bleed.is_finite() && self.bleed >= 0.0
    }
}

#[cfg(test)]
mod tests {
    use super::PrintSettings;

    #[test]
    fn print_defaults_and_old_partial_records_are_safe() {
        let defaults = PrintSettings::default();
        assert!(defaults.center);
        assert_eq!(defaults.scale, 100.0);
        assert_eq!(defaults, serde_json::from_str::<PrintSettings>("{}").unwrap());
        assert_eq!(serde_json::from_str::<PrintSettings>(r#"{"scale":75.5}"#).unwrap(), PrintSettings { scale: 75.5, ..defaults });
    }

    #[test]
    fn print_metadata_rejects_nonfinite_or_nonpositive_geometry() {
        for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert!(!PrintSettings { top: value, ..Default::default() }.is_valid());
            assert!(!PrintSettings { left: value, ..Default::default() }.is_valid());
            assert!(!PrintSettings { scale: value, ..Default::default() }.is_valid());
            assert!(!PrintSettings { bleed: value, ..Default::default() }.is_valid());
        }
        assert!(!PrintSettings { scale: 0.0, ..Default::default() }.is_valid());
        assert!(!PrintSettings { bleed: -0.1, ..Default::default() }.is_valid());
        assert!(PrintSettings { top: -1.25, left: 0.5, scale: 137.25, bleed: 0.01, ..Default::default() }.is_valid());
    }
}
