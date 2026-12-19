//! Stable identities for the asset-picker families shown by the shared picker UI.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PickerKind {
    Brush,
    Gradient,
    Pattern,
    Swatch,
    Style,
    Shape,
}

impl PickerKind {
    /// Resolve a persisted/UI panel key at the boundary. Legacy aliases intentionally do not
    /// resolve here; they are handled only by the one-time preference migration.
    pub(crate) fn from_panel(panel: &str) -> Option<Self> {
        match panel {
            "brushes" => Some(Self::Brush),
            "gradients" => Some(Self::Gradient),
            "patterns" => Some(Self::Pattern),
            "swatches" => Some(Self::Swatch),
            "styles" => Some(Self::Style),
            "shapes" => Some(Self::Shape),
            _ => None,
        }
    }

    pub(crate) const fn has_search_and_recents(self) -> bool {
        matches!(self, Self::Brush | Self::Gradient | Self::Pattern | Self::Swatch | Self::Style | Self::Shape)
    }

    pub(crate) const fn is_brush(self) -> bool {
        matches!(self, Self::Brush)
    }

    pub(crate) const fn allows_recent_arranging(self) -> bool {
        matches!(self, Self::Style)
    }
}

#[cfg(all(test, feature = "picker-tests-legacy"))]
mod tests {
    use super::PickerKind;

    #[test]
    fn canonical_panel_keys_resolve_and_legacy_brush_alias_does_not() {
        assert_eq!(PickerKind::from_panel("brushes"), Some(PickerKind::Brush));
        assert_eq!(PickerKind::from_panel("gradients"), Some(PickerKind::Gradient));
        assert_eq!(PickerKind::from_panel("cloneSource"), None);
        assert_eq!(PickerKind::from_panel("toolPresets"), None);
        assert_eq!(PickerKind::from_panel("brush-picker"), None);
        assert_eq!(PickerKind::from_panel("unknown-picker"), None);
    }
}
