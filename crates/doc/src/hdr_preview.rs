//! View › 32-bit Preview Options: how a 32-bit document is shown, a value of the document.

use serde::{Deserialize, Serialize};

/// View › 32-bit Preview Options.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, craft_ui_macros::PlainData)]
#[serde(default, rename_all = "camelCase")]
pub struct HdrPreview {
    /// "exposureGamma" | "highlightCompression".
    pub highlight_compression: bool,
    /// Stops, −20…20.
    pub exposure: f32,
    /// 0.1…9.99.
    pub gamma: f32,
}

impl Default for HdrPreview {
    fn default() -> Self {
        Self { highlight_compression: false, exposure: 0.0, gamma: 1.0 }
    }
}

impl HdrPreview {
    /// Whether the preview passes values through unchanged.
    pub fn is_identity(&self) -> bool {
        self.highlight_compression || (self.exposure == 0.0 && self.gamma == 1.0)
    }
}
