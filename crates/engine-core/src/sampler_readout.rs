//! How each Color Sampler reads in the Info panel (#11735): a colour mode and a value range of its own. View state
//! beside [`DocState::color_samplers`], outside History: a pick makes no step, and Undo of another step leaves it. Each
//! sampler has an id, which the History steps keep with the points, so a readout stays with its sampler when others are
//! deleted, when a crop drops some, and when Undo brings a deleted one back.

use std::collections::BTreeMap;

use photocraft_ops::ColorSamplerChange;

use crate::{DocState, EngineError, Result, Session};

/// The colour mode a sampler reads in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize, craft_ui_macros::PlainData)]
#[serde(rename_all = "camelCase")]
pub enum SamplerMode {
    /// The document's own mode.
    #[default]
    Actual,
    Proof,
    Gray,
    Rgb,
    Web,
    Hsb,
    Hsl,
    Cmyk,
    Lab,
    TotalInk,
}

impl SamplerMode {
    /// Every mode, in the menus' order.
    pub const ALL: [Self; 10] = [Self::Actual, Self::Proof, Self::Gray, Self::Rgb, Self::Web, Self::Hsb, Self::Hsl, Self::Cmyk, Self::Lab, Self::TotalInk];
}

/// The range a sampler's values are shown in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, craft_ui_macros::PlainData)]
pub enum SamplerRange {
    /// 0 to 255.
    #[default]
    Bits8,
    /// 0 to 32768.
    Bits16,
    /// 0.0 to 1.0, and above for the brighter values of a 32-bit document.
    Bits32,
}

impl SamplerRange {
    /// Every range, in the menu's order.
    pub const ALL: [Self; 3] = [Self::Bits8, Self::Bits16, Self::Bits32];

    /// The bit depth that names the range in commands.
    pub fn bits(self) -> u64 {
        match self {
            Self::Bits8 => 8,
            Self::Bits16 => 16,
            Self::Bits32 => 32,
        }
    }

    pub fn from_bits(bits: u64) -> Option<Self> {
        Self::ALL.into_iter().find(|range| range.bits() == bits)
    }
}

/// One sampler's readout; a new sampler has the default.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, craft_ui_macros::PlainData)]
pub struct SamplerReadout {
    pub mode: SamplerMode,
    pub range: SamplerRange,
}

/// The samplers' ids, parallel to [`DocState::color_samplers`], and the readouts that are not the default.
#[derive(Clone, Debug, Default, craft_ui_macros::PlainData)]
pub(crate) struct SamplerReadouts {
    ids: Vec<u32>,
    last_id: u32,
    set: BTreeMap<u32, SamplerReadout>,
}

impl SamplerReadouts {
    /// The ids of a list of `len` samplers: points added since have new ones at the end.
    fn ids_for(&mut self, len: usize) -> Vec<u32> {
        self.ids.truncate(len);
        while self.ids.len() < len {
            self.last_id = self.last_id.wrapping_add(1);
            self.ids.push(self.last_id);
        }
        self.ids.clone()
    }
}

impl DocState {
    /// How sampler `index` reads; the default for one that is not placed yet.
    pub fn sampler_readout(&self, index: usize) -> SamplerReadout {
        self.sampler_readouts.ids.get(index).and_then(|id| self.sampler_readouts.set.get(id)).copied().unwrap_or_default()
    }

    /// The id of sampler `index`, which stays with that sampler as others come and go; `None` for a point that has no
    /// id yet or is not placed.
    pub fn sampler_id(&self, index: usize) -> Option<u32> {
        self.sampler_readouts.ids.get(index).copied()
    }

    /// The ids of the samplers, in their order.
    pub(crate) fn sampler_ids(&mut self) -> Vec<u32> {
        self.sampler_readouts.ids_for(self.color_samplers.len())
    }

    /// [`Self::sampler_ids`] as they stand, without numbering a point that has no id yet.
    pub(crate) fn sampler_ids_held(&self) -> Vec<u32> {
        self.sampler_readouts.ids.clone()
    }

    /// Replaces the points and says which samplers they are.
    pub(crate) fn set_samplers(&mut self, points: Vec<[f64; 2]>, ids: Vec<u32>) {
        self.color_samplers = points;
        self.sampler_readouts.ids = ids;
    }

    /// Goes back before `change`, or forward past it.
    pub(crate) fn step_samplers(&mut self, change: &ColorSamplerChange, forward: bool) {
        let (points, ids) = if forward { (change.after(), change.after_ids()) } else { (change.before(), change.before_ids()) };
        self.set_samplers(points.to_vec(), ids.to_vec());
    }

    /// Moves each point with `f` and drops the ones it answers `false` for; how many were dropped.
    pub(crate) fn retain_samplers(&mut self, mut f: impl FnMut(&mut [f64; 2]) -> bool) -> usize {
        let ids = self.sampler_ids();
        let before = ids.len();
        let kept = std::mem::take(&mut self.color_samplers).into_iter().zip(ids).filter_map(|(mut point, id)| f(&mut point).then_some((point, id)));
        let (points, ids): (Vec<_>, Vec<_>) = kept.unzip();
        self.set_samplers(points, ids);
        before - self.color_samplers.len()
    }
}

impl Session {
    /// Sets how sampler `index` of the active document reads. No History step, and a clean document stays clean.
    pub fn set_sampler_readout(&mut self, index: usize, readout: SamplerReadout) -> Result<()> {
        let st = self.active().ok_or(EngineError::NoDocument)?;
        let n = st.color_samplers.len();
        if index >= n {
            return Err(EngineError::Other(format!("no sample point {index} (the document has {n})")));
        }
        // `active_mut` alone moves the document's revision, so a pick of what is set already stops here.
        if st.sampler_readout(index) == readout {
            return Ok(());
        }
        let st = self.active_mut().ok_or(EngineError::NoDocument)?;
        if let Some(id) = st.sampler_ids().get(index).copied() {
            if readout == SamplerReadout::default() {
                st.sampler_readouts.set.remove(&id);
            } else {
                st.sampler_readouts.set.insert(id, readout);
            }
            st.bump_view_revision(st.at_saved_revision());
        }
        Ok(())
    }
}
