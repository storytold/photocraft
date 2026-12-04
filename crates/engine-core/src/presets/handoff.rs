//! Private session handoff of the complete native preset state.
//!
//! Unlike preference loading, this codec never repairs, truncates, renames, or drops entries.
//! Current gradient/pattern selections, recent document settings, export defaults, swatches,
//! contours and all five clone-source slots travel with their native serde representation.
//! Clone sources refer to native document IDs, which the enclosing document table preserves.
//! Oversize state or an invalid active clone slot is refused before a replacement is installed.

use std::io::{self, Write};

use serde::{Deserialize, Serialize};

use super::PresetState;
use crate::{EngineError, Result};

const MAX_PRESET_BYTES: usize = 32 * 1024 * 1024;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PresetStateDto {
    state: PresetState,
}

/// Export without invoking preference normalization or accessing files.
pub(crate) fn export(state: &PresetState) -> Result<PresetStateDto> {
    validate(state)?;
    Ok(PresetStateDto { state: state.clone() })
}

/// Construct a complete replacement; the caller installs it only after all slots validate.
pub(crate) fn import(dto: PresetStateDto) -> Result<PresetState> {
    validate(&dto.state)?;
    Ok(dto.state)
}

fn validate(state: &PresetState) -> Result<()> {
    if state.clone.active >= super::clone_source::SLOTS {
        return Err(EngineError::Other("handoff presets: active clone-source slot is out of range".into()));
    }
    // Check without allocating another JSON copy of a potentially large library. The outer
    // handoff envelope also bounds incoming bytes before serde allocates this native DTO.
    struct Budget(usize);
    impl Write for Budget {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.0 = self.0.checked_sub(bytes.len()).ok_or_else(|| io::Error::other("preset byte budget exceeded"))?;
            Ok(bytes.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    serde_json::to_writer(Budget(MAX_PRESET_BYTES), state).map_err(|e| EngineError::Other(format!("handoff presets: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transient_selections_and_clone_sources_survive_serde() {
        let mut state = PresetState { pattern: Some("Synthetic selected pattern".into()), ..Default::default() };
        state.gradient.name = "Synthetic selected gradient".into();
        state.clone.active = 3;
        state.clone.slots[3].source = Some([12.0, 9.0]);
        state.clone.slots[3].document = Some(photocraft_doc::DocId(37));
        state.layer_defaults.insert("shadow".into(), serde_json::json!({"distance": 13}));
        let bytes = serde_json::to_vec(&export(&state).unwrap()).unwrap();
        let restored = import(serde_json::from_slice(&bytes).unwrap()).unwrap();
        assert_eq!(restored.pattern, state.pattern);
        assert_eq!(restored.gradient, state.gradient);
        assert_eq!(restored.clone, state.clone);
        assert_eq!(restored.layer_defaults, state.layer_defaults);
    }
}
