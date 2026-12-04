//! Bounded native tool-state handoff for a completed command boundary.
//!
//! Every semantic ToolState field is retained, including its explicit persistence revisions,
//! alternate mask colours, CMYK associations, and mixer reservoir and stroke-distance state.
//! Native serde skips brush CMYK colours and mixer travelled/last_dab, so those have explicit
//! sidecars. Tracked cache revisions are process-local and are recreated on import.
//!
//! An active brush-settings gesture is refused. Owner-backed Stored tips/textures are also
//! refused: their native serde can silently drop the full bitmap or change its representation,
//! and this codec must not resolve files or substitute a thumbnail for meaningful paint.
//! Embedded sampled tips and procedural textures use their existing native serde formats.

use std::io::{self, Write};
use std::sync::Arc;

use craft_tracked::Tracked;
use photocraft_paint::brush::{Pattern, TipShape};
use photocraft_paint::mixer::MixerState;
use photocraft_paint::tile::GrayTile;
use photocraft_paint::{BrushPreset, BrushSettings};
use serde::{Deserialize, Serialize};

use crate::doc_state::CmykPair;
use crate::{EngineError, Result, ToolState};

const MAX_TOOL_BYTES: usize = 64 * 1024 * 1024;
const MAX_PRESETS: usize = 4096;
const MAX_TEXT_BYTES: usize = 4096;
const MAX_FOLDER_DEPTH: usize = 64;
const MAX_TILE_SAMPLES: usize = 4 * 1024 * 1024;
const MAX_TOTAL_TILE_SAMPLES: usize = 16 * 1024 * 1024;
const MAX_SPATIAL_SAMPLES: usize = 64 * 64;

type CmykPick = ([f32; 3], [f32; 4]);
type CmykRoles = [[Option<CmykPick>; 2]; 2];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ToolsHandoff {
    foreground: [f32; 4],
    background: [f32; 4],
    brush: BrushHandoff,
    presets: Vec<PresetHandoff>,
    presets_rev: u64,
    mixer: MixerHandoff,
    current_preset: Option<String>,
    brush_rev: u64,
    brush_saved_rev: u64,
    mask_targeted: bool,
    other_colors: [[f32; 4]; 2],
    cmyk_picks: Vec<CmykPick>,
    cmyk_roles: CmykRoles,
    #[serde(default, skip_serializing_if = "is_default")]
    quick_mask_on: bool,
    #[serde(default = "default_quick_mask_aside", skip_serializing_if = "is_default_quick_mask_aside")]
    quick_mask_aside: ([[f32; 4]; 2], CmykPair),
    #[serde(default, skip_serializing_if = "is_default")]
    sampled_brushes: u32,
}

fn is_default<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}

fn is_default_quick_mask_aside(value: &([[f32; 4]; 2], CmykPair)) -> bool {
    *value == default_quick_mask_aside()
}

fn default_quick_mask_aside() -> ([[f32; 4]; 2], CmykPair) {
    (ToolState::MASK_COLORS, [None; 2])
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct BrushHandoff {
    settings: BrushSettings,
    color_cmyk: Option<CmykPick>,
}

impl BrushHandoff {
    fn export(source: &BrushSettings) -> Self {
        let mut settings = source.clone();
        let color_cmyk = settings.color_cmyk.take();
        Self { settings, color_cmyk }
    }

    fn import(self) -> BrushSettings {
        let mut settings = self.settings;
        settings.color_cmyk = self.color_cmyk;
        settings
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct PresetHandoff {
    preset: BrushPreset,
    color_cmyk: Option<CmykPick>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct MixerHandoff {
    state: MixerState,
    travelled: f32,
    last_dab: Option<(usize, f64, f64)>,
}

fn refuse(message: impl std::fmt::Display) -> EngineError {
    EngineError::Other(format!("handoff tools: {message}"))
}

fn text(value: &str) -> Result<()> {
    if value.len() > MAX_TEXT_BYTES {
        return Err(refuse("text exceeds byte budget"));
    }
    Ok(())
}

fn tile(tile: &GrayTile, total: &mut usize) -> Result<()> {
    if !tile.is_valid() || tile.data.len() > MAX_TILE_SAMPLES {
        return Err(refuse("invalid or oversized sampled brush tile"));
    }
    *total = total.checked_add(tile.data.len()).ok_or_else(|| refuse("sampled brush budget overflow"))?;
    if *total > MAX_TOTAL_TILE_SAMPLES {
        return Err(refuse("sampled brush tiles exceed total budget"));
    }
    Ok(())
}

fn tip(shape: &TipShape, total: &mut usize) -> Result<()> {
    match shape {
        TipShape::Round => Ok(()),
        TipShape::Sampled(bitmap) => tile(bitmap, total),
        TipShape::Stored(_) => Err(refuse("owner-backed stored brush tips are unsupported")),
    }
}

fn brush(settings: &BrushSettings, total: &mut usize) -> Result<()> {
    tip(&settings.tip, total)?;
    tip(&settings.dual_brush.tip, total)?;
    match &settings.texture.pattern {
        Pattern::Procedural { .. } => {}
        Pattern::Tile(bitmap) => tile(bitmap, total)?,
        Pattern::Stored(_) => return Err(refuse("owner-backed stored brush textures are unsupported")),
    }
    if let Some(id) = &settings.texture.pattern_id {
        text(id)?;
    }
    Ok(())
}

/// Preflight bounds before any sizeable buffer/string clone or native bitmap serialization.
fn preflight<'a>(
    brush_settings: &BrushSettings,
    presets: impl ExactSizeIterator<Item = &'a BrushPreset>,
    current: Option<&str>,
    mixer: &MixerState,
    pick_count: usize,
) -> Result<()> {
    if presets.len() > MAX_PRESETS || pick_count > ToolState::CMYK_PICKS {
        return Err(refuse("too many brush presets or remembered CMYK picks"));
    }
    if mixer.spatial.as_ref().is_some_and(|spatial| spatial.len() != MAX_SPATIAL_SAMPLES) {
        return Err(refuse("mixer spatial load must be a complete 64 by 64 tip"));
    }
    if let Some(name) = current {
        text(name)?;
    }
    let mut samples = 0;
    brush(brush_settings, &mut samples)?;
    for preset in presets {
        text(&preset.name)?;
        text(&preset.group)?;
        if preset.folder.len() > MAX_FOLDER_DEPTH {
            return Err(refuse("brush preset folder nesting exceeds budget"));
        }
        for folder in &preset.folder {
            text(folder)?;
        }
        brush(&preset.brush, &mut samples)?;
    }
    Ok(())
}

/// Export only at a completed brush-settings gesture boundary. Mixer carried paint and
/// distance state are retained even when nondefault; they are never treated as a cache.
pub(crate) fn export(state: &ToolState) -> Result<ToolsHandoff> {
    if state.brush_gesture.is_some() {
        return Err(refuse("brush-settings gesture is active"));
    }
    preflight(&state.brush, state.presets.iter(), state.current_preset.as_deref(), &state.mixer, state.cmyk_picks.len())?;
    let mut mixer = state.mixer.clone();
    let travelled = std::mem::take(&mut mixer.travelled);
    let last_dab = mixer.last_dab.take();
    let dto = ToolsHandoff {
        foreground: state.foreground,
        background: state.background,
        brush: BrushHandoff::export(&state.brush),
        presets: state
            .presets
            .iter()
            .map(|source| {
                let mut preset = source.clone();
                let color_cmyk = preset.brush.color_cmyk.take();
                PresetHandoff { preset, color_cmyk }
            })
            .collect(),
        presets_rev: state.presets_rev,
        mixer: MixerHandoff { state: mixer, travelled, last_dab },
        current_preset: state.current_preset.clone(),
        brush_rev: state.brush_rev,
        brush_saved_rev: state.brush_saved_rev,
        mask_targeted: state.mask_targeted,
        other_colors: state.other_colors,
        cmyk_picks: state.cmyk_picks.clone(),
        cmyk_roles: state.cmyk_roles,
        quick_mask_on: state.quick_mask_on,
        quick_mask_aside: state.quick_mask_aside,
        sampled_brushes: state.sampled_brushes,
    };
    validate(&dto)?;
    Ok(dto)
}

fn validate(dto: &ToolsHandoff) -> Result<()> {
    preflight(&dto.brush.settings, dto.presets.iter().map(|entry| &entry.preset), dto.current_preset.as_deref(), &dto.mixer.state, dto.cmyk_picks.len())?;
    if dto.mixer.travelled < 0.0 {
        return Err(refuse("mixer travelled distance is negative"));
    }
    // Comparing the full native serde roundtrip rejects any nonfinite float (including nested
    // dynamics and optional colours) instead of accepting serde_json's NaN -> null conversion.
    // It also refuses future native serde changes that would otherwise silently discard state.
    // The enclosing transport bounds its input before decoding this DTO.
    struct BudgetBuffer(Vec<u8>);
    impl Write for BudgetBuffer {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            let remaining = MAX_TOOL_BYTES.saturating_sub(self.0.len());
            if bytes.len() > remaining {
                return Err(io::Error::other("tool-state byte budget exceeded"));
            }
            self.0.extend_from_slice(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let mut output = BudgetBuffer(Vec::new());
    serde_json::to_writer(&mut output, dto).map_err(refuse)?;
    let restored: ToolsHandoff = serde_json::from_slice(&output.0).map_err(refuse)?;
    if &restored != dto {
        return Err(refuse("native tool state is not losslessly representable by the handoff codec"));
    }
    Ok(())
}

/// Construct a complete replacement; installation belongs to the enclosing session codec.
pub(crate) fn import(dto: ToolsHandoff) -> Result<ToolState> {
    validate(&dto)?;
    let presets = dto
        .presets
        .into_iter()
        .map(|entry| {
            let mut preset = entry.preset;
            preset.brush.color_cmyk = entry.color_cmyk;
            preset
        })
        .collect();
    let mut mixer = dto.mixer.state;
    mixer.travelled = dto.mixer.travelled;
    mixer.last_dab = dto.mixer.last_dab;
    Ok(ToolState {
        foreground: dto.foreground,
        background: dto.background,
        brush: Tracked::new(dto.brush.import()),
        presets: Tracked::new(Arc::new(presets)),
        presets_rev: dto.presets_rev,
        mixer,
        brush_gesture: None,
        current_preset: dto.current_preset,
        brush_rev: dto.brush_rev,
        brush_saved_rev: dto.brush_saved_rev,
        mask_targeted: dto.mask_targeted,
        other_colors: dto.other_colors,
        cmyk_picks: dto.cmyk_picks,
        cmyk_roles: dto.cmyk_roles,
        quick_mask_on: dto.quick_mask_on,
        quick_mask_aside: dto.quick_mask_aside,
        sampled_brushes: dto.sampled_brushes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mask_cmyk_brush_and_mixer_distance_survive_serde() {
        let mut state = ToolState::default();
        let pick = ([0.3, 0.5, 0.7], [0.2, 0.4, 0.6, 0.1]);
        state.foreground = [0.3, 0.5, 0.7, 1.0];
        state.mask_targeted = true;
        state.other_colors = [[0.1, 0.2, 0.3, 1.0], [0.9, 0.8, 0.7, 1.0]];
        state.cmyk_picks.push(pick);
        state.cmyk_roles[1][0] = Some(pick);
        state.quick_mask_on = true;
        state.quick_mask_aside = (state.other_colors, [Some(pick), None]);
        state.sampled_brushes = 3;
        state.brush.color_cmyk = Some(pick);
        state.brush.size = 37.0;
        let mut presets = state.presets.as_ref().clone();
        presets[0].brush.color_cmyk = Some(pick);
        state.current_preset = Some(presets[0].name.clone());
        state.presets = Tracked::new(Arc::new(presets));
        state.presets_rev = 7;
        state.brush_rev = 11;
        state.brush_saved_rev = 9;
        state.mixer.load_sampled([0.2, 0.1, 0.8, 1.0], state.foreground);
        state.mixer.pickup = Some([0.8, 0.4, 0.1, 1.0]);
        state.mixer.travelled = 91.5;
        state.mixer.last_dab = Some((12, 5.25, 6.75));
        state.mixer.spatial = Some(vec![[0.2, 0.1, 0.8, 1.0]; MAX_SPATIAL_SAMPLES]);
        let bytes = serde_json::to_vec(&export(&state).unwrap()).unwrap();
        let restored = import(serde_json::from_slice(&bytes).unwrap()).unwrap();
        assert_eq!(restored.foreground, state.foreground);
        assert_eq!(restored.background, state.background);
        assert_eq!(restored.other_colors, state.other_colors);
        assert_eq!(restored.mask_targeted, state.mask_targeted);
        assert_eq!(restored.cmyk_picks, state.cmyk_picks);
        assert_eq!(restored.cmyk_roles, state.cmyk_roles);
        assert_eq!(restored.quick_mask_on, state.quick_mask_on);
        assert_eq!(restored.quick_mask_aside, state.quick_mask_aside);
        assert_eq!(restored.sampled_brushes, state.sampled_brushes);
        assert_eq!(*restored.brush, *state.brush);
        assert_eq!(*restored.presets, *state.presets);
        assert_eq!(restored.current_preset, state.current_preset);
        assert_eq!((restored.presets_rev, restored.brush_rev, restored.brush_saved_rev), (state.presets_rev, state.brush_rev, state.brush_saved_rev));
        assert_eq!(restored.mixer, state.mixer);
        assert!(restored.brush_gesture.is_none());
    }

    #[test]
    fn active_gesture_nonfinite_brush_and_oversize_mixer_are_refused() {
        let mut state = ToolState { brush_gesture: Some(("synthetic gesture".into(), BrushSettings::default())), ..Default::default() };
        assert!(export(&state).is_err());
        state.brush_gesture = None;
        state.brush.shape_dynamics.size.jitter = f32::NAN;
        assert!(export(&state).is_err());
        state.brush.shape_dynamics.size.jitter = 0.0;
        state.mixer.spatial = Some(vec![[0.0; 4]; MAX_SPATIAL_SAMPLES + 1]);
        assert!(export(&state).is_err());
    }
}
