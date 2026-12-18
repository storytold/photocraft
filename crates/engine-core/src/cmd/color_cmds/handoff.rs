//! Private colour-state handoff without profile-file or platform access.
//!
//! Settings, per-document proof/HDR choices, and already-known display metadata/profile bytes
//! are preserved. Transform/LUT caches and tracked revisions are fresh in the new process.
//! Working/monitor profiles must name built-ins (or automatic monitoring); external profile
//! paths and proof profiles whose parsed content is not a built-in are explicitly refused.
//! No profile is loaded from a path, no OS profile reader runs, and no file is copied here.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use craft_cms::{Builtin, Intent};
use photocraft_doc::DocId;
use serde::{Deserialize, Serialize};

use super::{ColorSettings, ColorState, ProofSetup, ProofView};
use crate::display_color::{Display, MonitorDetection};
use crate::proof_sim::{HdrPreview, ProofKind};
use crate::{EngineError, Result};

const MAX_DOCUMENT_STATES: usize = 4096;
const MAX_DISPLAYS: usize = 64;
const MAX_PROFILE_BYTES: usize = 8 * 1024 * 1024;
const MAX_DISPLAY_PROFILE_BYTES: usize = 32 * 1024 * 1024;
const MAX_TEXT_BYTES: usize = 4096;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ColorStateDto {
    settings: ColorSettings,
    proofs: Vec<ProofDto>,
    hdr: Vec<(DocId, HdrPreview)>,
    displays: Vec<DisplayDto>,
    monitor_detection: DetectionDto,
    main_display: Option<u32>,
}

impl ColorStateDto {
    /// Keys can be checked against the enclosing document table without resolving profiles.
    pub(crate) fn document_ids(&self) -> impl Iterator<Item = DocId> + '_ {
        self.proofs.iter().map(|p| p.document).chain(self.hdr.iter().map(|(id, _)| *id))
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ProofDto {
    document: DocId,
    name: String,
    builtin: String,
    intent: String,
    bpc: bool,
    simulate_paper: bool,
    kind: ProofKind,
    enabled: bool,
    gamut_warning: bool,
    gamut_threshold: f32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct DisplayDto {
    id: u32,
    name: String,
    frame: [f64; 4],
    profile_name: Option<String>,
    icc: Option<Vec<u8>>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
enum DetectionDto {
    Unsupported,
    Pending,
    Failed(String),
    Found,
    Retained(String),
}

fn refuse(message: impl std::fmt::Display) -> EngineError {
    EngineError::Other(format!("handoff colour: {message}"))
}

fn text(value: &str) -> Result<()> {
    if value.len() > MAX_TEXT_BYTES {
        return Err(refuse("text exceeds byte budget"));
    }
    Ok(())
}

/// Validate only built-in specs before the regular settings validator can resolve a path.
fn settings(settings: &ColorSettings) -> Result<()> {
    for spec in [&settings.working_rgb, &settings.working_cmyk, &settings.working_gray] {
        if Builtin::from_id(spec).is_none() {
            return Err(refuse("external working profiles are unsupported"));
        }
    }
    let monitor = &settings.monitor_profile;
    if !(monitor.is_empty() || monitor == "auto" || Builtin::from_id(monitor).is_some()) {
        return Err(refuse("external monitor profiles are unsupported"));
    }
    text(&settings.preset)?;
    text(&settings.intent)?;
    super::validate_settings(settings).map_err(refuse)
}

/// Snapshot native semantic state. Cached transforms and OS readers are never touched.
pub(crate) fn export(state: &ColorState) -> Result<ColorStateDto> {
    settings(&state.settings)?;
    if state.proofs.len() > MAX_DOCUMENT_STATES || state.hdr.len() > MAX_DOCUMENT_STATES || state.displays.len() > MAX_DISPLAYS {
        return Err(refuse("too many document states or displays"));
    }
    // Refuse before cloning any potentially large byte buffers or platform strings.
    let mut profile_bytes = 0usize;
    for display in &state.displays {
        text(&display.name)?;
        if let Some(name) = &display.profile_name {
            text(name)?;
        }
        if let Some(bytes) = &display.icc {
            if bytes.len() > MAX_PROFILE_BYTES {
                return Err(refuse("display profile exceeds byte budget"));
            }
            profile_bytes = profile_bytes.checked_add(bytes.len()).ok_or_else(|| refuse("display profile budget overflow"))?;
            if profile_bytes > MAX_DISPLAY_PROFILE_BYTES {
                return Err(refuse("display profiles exceed total byte budget"));
            }
        }
    }
    match &state.monitor_detection {
        MonitorDetection::Failed { reason } | MonitorDetection::Retained { reason } => text(reason)?,
        _ => {}
    }
    let mut proofs = Vec::with_capacity(state.proofs.len());
    for (document, view) in state.proofs.iter() {
        text(&view.setup.name)?;
        let profile = Builtin::ALL
            .iter()
            .find(|builtin| builtin.profile() == view.setup.profile.as_ref())
            .ok_or_else(|| refuse("custom proof-profile content is unsupported"))?;
        proofs.push(ProofDto {
            document: *document,
            name: view.setup.name.clone(),
            builtin: profile.id().into(),
            intent: view.setup.intent.id().into(),
            bpc: view.setup.bpc,
            simulate_paper: view.setup.simulate_paper,
            kind: view.setup.kind,
            enabled: view.enabled,
            gamut_warning: view.gamut_warning,
            gamut_threshold: view.gamut_threshold,
        });
    }
    // These maps have no stable iteration order. Checkpoint integrity compares
    // the serialized vectors, so export them in document identity order.
    proofs.sort_unstable_by_key(|proof| proof.document.0);
    let mut hdr: Vec<_> = state.hdr.iter().map(|(id, value)| (*id, *value)).collect();
    hdr.sort_unstable_by_key(|(id, _)| id.0);
    let monitor_detection = match &state.monitor_detection {
        MonitorDetection::Unsupported => DetectionDto::Unsupported,
        MonitorDetection::Pending => DetectionDto::Pending,
        MonitorDetection::Failed { reason } => DetectionDto::Failed(reason.clone()),
        MonitorDetection::Found => DetectionDto::Found,
        MonitorDetection::Retained { reason } => DetectionDto::Retained(reason.clone()),
    };
    let dto = ColorStateDto {
        settings: state.settings.clone(),
        proofs,
        hdr,
        displays: state
            .displays
            .iter()
            .map(|display| DisplayDto {
                id: display.id,
                name: display.name.clone(),
                frame: display.frame,
                profile_name: display.profile_name.clone(),
                icc: display.icc.as_ref().map(|bytes| bytes.as_ref().clone()),
            })
            .collect(),
        monitor_detection,
        main_display: state.main_display,
    };
    validate(&dto)?;
    Ok(dto)
}

fn validate(dto: &ColorStateDto) -> Result<()> {
    settings(&dto.settings)?;
    if dto.proofs.len() > MAX_DOCUMENT_STATES || dto.hdr.len() > MAX_DOCUMENT_STATES || dto.displays.len() > MAX_DISPLAYS {
        return Err(refuse("too many document states or displays"));
    }
    let mut proof_ids = HashSet::new();
    for proof in &dto.proofs {
        text(&proof.name)?;
        if !proof_ids.insert(proof.document) || Builtin::from_id(&proof.builtin).is_none() || Intent::parse(&proof.intent).is_none() {
            return Err(refuse("duplicate proof document or unknown built-in profile/intent"));
        }
        if !proof.gamut_threshold.is_finite() || proof.gamut_threshold < 0.0 || matches!(proof.kind, ProofKind::Plate(4..)) {
            return Err(refuse("invalid proof threshold or plate"));
        }
    }
    let mut hdr_ids = HashSet::new();
    for (id, hdr) in &dto.hdr {
        if !hdr_ids.insert(*id)
            || !hdr.exposure.is_finite()
            || !(-20.0..=20.0).contains(&hdr.exposure)
            || !hdr.gamma.is_finite()
            || !(0.1..=9.99).contains(&hdr.gamma)
        {
            return Err(refuse("duplicate HDR document or invalid HDR settings"));
        }
    }
    let mut total = 0usize;
    let mut display_ids = HashSet::new();
    for display in &dto.displays {
        text(&display.name)?;
        if let Some(name) = &display.profile_name {
            text(name)?;
        }
        if !display_ids.insert(display.id) || !display.frame.iter().all(|coordinate| coordinate.is_finite()) {
            return Err(refuse("duplicate display or nonfinite display frame"));
        }
        if let Some(bytes) = &display.icc {
            if bytes.len() > MAX_PROFILE_BYTES {
                return Err(refuse("display profile exceeds byte budget"));
            }
            total = total.checked_add(bytes.len()).ok_or_else(|| refuse("display profile budget overflow"))?;
            if total > MAX_DISPLAY_PROFILE_BYTES {
                return Err(refuse("display profiles exceed total byte budget"));
            }
        }
    }
    match &dto.monitor_detection {
        DetectionDto::Failed(reason) | DetectionDto::Retained(reason) => text(reason)?,
        _ => {}
    }
    Ok(())
}

/// Build a replacement with fresh caches, without applying global compositor settings.
/// The enclosing session installs its validated settings and process-wide values atomically.
pub(crate) fn import(dto: ColorStateDto) -> Result<ColorState> {
    validate(&dto)?;
    let mut proofs = HashMap::new();
    for proof in dto.proofs {
        let builtin = Builtin::from_id(&proof.builtin).ok_or_else(|| refuse("unknown proof built-in"))?;
        let intent = Intent::parse(&proof.intent).ok_or_else(|| refuse("unknown proof intent"))?;
        proofs.insert(
            proof.document,
            ProofView {
                setup: ProofSetup {
                    name: proof.name,
                    profile: Arc::new(builtin.profile().clone()),
                    intent,
                    bpc: proof.bpc,
                    simulate_paper: proof.simulate_paper,
                    kind: proof.kind,
                },
                enabled: proof.enabled,
                gamut_warning: proof.gamut_warning,
                gamut_threshold: proof.gamut_threshold,
            },
        );
    }
    let monitor_detection = match dto.monitor_detection {
        DetectionDto::Unsupported => MonitorDetection::Unsupported,
        DetectionDto::Pending => MonitorDetection::Pending,
        DetectionDto::Failed(reason) => MonitorDetection::Failed { reason },
        DetectionDto::Found => MonitorDetection::Found,
        DetectionDto::Retained(reason) => MonitorDetection::Retained { reason },
    };
    Ok(ColorState {
        settings: dto.settings,
        proofs: craft_tracked::Tracked::new(proofs),
        hdr: dto.hdr.into_iter().collect(),
        displays: dto
            .displays
            .into_iter()
            .map(|display| Display {
                id: display.id,
                name: display.name,
                frame: display.frame,
                profile_name: display.profile_name,
                icc: display.icc.map(Arc::new),
            })
            .collect(),
        monitor_detection,
        main_display: dto.main_display,
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn document_colour_records_have_stable_handoff_order() {
        let make_state = |ids: &[u64]| {
            let mut state = ColorState::default();
            for &id in ids {
                state.proof_mut(DocId(id)).setup.name = format!("Proof {id}");
                state.hdr.insert(DocId(id), HdrPreview { exposure: id as f32, ..Default::default() });
            }
            state
        };
        let first = make_state(&[7, 2, 5]);
        let second = make_state(&[5, 7, 2]);
        let dto = export(&first).unwrap();
        assert_eq!(dto.proofs.iter().map(|proof| proof.document.0).collect::<Vec<_>>(), [2, 5, 7]);
        assert_eq!(dto.hdr.iter().map(|(id, _)| id.0).collect::<Vec<_>>(), [2, 5, 7]);
        let bytes = serde_json::to_vec(&dto).unwrap();
        assert_eq!(bytes, serde_json::to_vec(&export(&second).unwrap()).unwrap());
        let restored = import(serde_json::from_slice(&bytes).unwrap()).unwrap();
        assert_eq!(bytes, serde_json::to_vec(&export(&restored).unwrap()).unwrap());
        for id in [DocId(2), DocId(5), DocId(7)] {
            assert_eq!(restored.proof(id), first.proof(id));
            assert_eq!(restored.hdr.get(&id), first.hdr.get(&id));
        }
    }

    #[test]
    fn proof_hdr_and_known_display_survive_native_handoff() {
        let id = DocId(17);
        let mut state = ColorState::default();
        state.settings.working_rgb = "display-p3".into();
        let proof = state.proof_mut(id);
        proof.enabled = true;
        proof.gamut_warning = true;
        proof.setup.simulate_paper = true;
        proof.setup.kind = ProofKind::Plate(2);
        state.hdr.insert(id, HdrPreview { exposure: 1.25, gamma: 1.7, highlight_compression: false });
        state.displays.push(Display {
            id: 3,
            name: "Synthetic display".into(),
            frame: [0.0, 0.0, 1920.0, 1080.0],
            profile_name: Some("Synthetic embedded profile".into()),
            icc: Some(Builtin::DisplayP3.profile().to_bytes()),
        });
        state.monitor_detection = MonitorDetection::Found;
        state.main_display = Some(3);
        // This crosses the actual serde boundary, including preserved profile byte buffers.
        let bytes = serde_json::to_vec(&export(&state).unwrap()).unwrap();
        let restored = import(serde_json::from_slice(&bytes).unwrap()).unwrap();
        assert_eq!(restored.settings, state.settings);
        assert_eq!(restored.proof(id), state.proof(id));
        assert_eq!(restored.hdr, state.hdr);
        assert_eq!(restored.displays, state.displays);
        assert_eq!(restored.monitor_detection, state.monitor_detection);
        assert_eq!(restored.main_display, state.main_display);
        assert!(restored.display_cache.lock().unwrap().is_empty());
    }

    #[test]
    fn unsupported_profiles_and_oversize_state_are_refused() {
        let mut state = ColorState::default();
        state.settings.working_rgb = "missing-private-profile.icc".into();
        assert!(export(&state).is_err());
        state.settings = ColorSettings::default();
        let mut custom = Builtin::CoatedCmyk.profile().clone();
        custom.description = "Synthetic custom proof".into();
        state.proof_mut(DocId(1)).setup.profile = Arc::new(custom);
        assert!(export(&state).is_err());
        state.proofs.clear();
        let mut dto = export(&state).unwrap();
        dto.hdr = vec![(DocId(1), HdrPreview::default()); MAX_DOCUMENT_STATES + 1];
        assert!(import(dto).is_err());
    }
}
