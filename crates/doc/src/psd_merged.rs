//! The merged image a layered PSD/PSB was opened with, kept so that saving the document again
//! without an edit writes the file's own merged image rather than our render of the layers
//! (#4089). Other programs show only that image; a file opened and saved with no change must
//! keep looking the same in them.

use std::sync::Arc;

use crate::{AlphaChannel, ColorMode, ColorTable, Document, Duotone, GlobalLight, Pattern, SampleType, Size, Timeline, layer_tree::LayerTree};

/// The image data section of the opened file, as it was stored, with the header fields its
/// encoding depends on, and the document state that image shows.
#[derive(Clone, craft_ui_macros::PlainData)]
pub struct PsdMergedImage {
    /// The section's compression code, as PSD stores it.
    pub compression: u16,
    /// The encoded channels, verbatim.
    pub data: Arc<Vec<u8>>,
    /// Header version (1: PSD, 2: PSB): the row byte counts of RLE data are 16 or 32 bits wide.
    pub version: u16,
    /// Header channel count: colour channels, the merged transparency, then the extra channels.
    pub channels: u16,
    /// Header depth in bits per channel.
    pub depth: u16,
    /// Header colour mode, as PSD numbers it.
    pub mode: u16,
    /// Whether the channel after the colour channels is the merged transparency.
    pub has_alpha: bool,
    /// Everything of the document the merged image is made from, as it was opened.
    pub shows: Arc<CompositeState>,
}

/// The parts of a document that decide its merged image: the canvas, its colour space, the
/// layers (pixels, settings, masks, effects), the extra channels written beside it, and the
/// document-wide settings that layers render with.
#[derive(Clone, Debug, PartialEq, craft_ui_macros::PlainData)]
pub struct CompositeState {
    size: Size,
    mode: ColorMode,
    depth: SampleType,
    icc_profile: Option<Arc<Vec<u8>>>,
    layers: LayerTree,
    channels: Vec<AlphaChannel>,
    quick_mask: Option<AlphaChannel>,
    global_light: GlobalLight,
    patterns: Vec<Pattern>,
    color_table: Option<ColorTable>,
    duotone: Option<Duotone>,
    timeline: Option<Timeline>,
}

impl CompositeState {
    /// `doc`'s state now. Cloning shares the pixel tiles; the layer records, names, channels,
    /// patterns and the other fields are cloned.
    pub fn of(doc: &Document) -> Self {
        CompositeState {
            size: doc.size,
            mode: doc.mode,
            depth: doc.depth,
            icc_profile: doc.icc_profile.clone(),
            layers: doc.layers.clone(),
            channels: doc.channels.clone(),
            quick_mask: doc.quick_mask.clone(),
            global_light: doc.global_light,
            patterns: doc.patterns.clone(),
            color_table: doc.color_table.clone(),
            duotone: doc.duotone.clone(),
            timeline: doc.timeline.clone(),
        }
    }

    /// Whether `doc` still has this state: no edit since changed what its merged image shows.
    pub fn matches(&self, doc: &Document) -> bool {
        self.size == doc.size
            && self.mode == doc.mode
            && self.depth == doc.depth
            && self.icc_profile == doc.icc_profile
            && self.global_light == doc.global_light
            && self.color_table == doc.color_table
            && self.duotone == doc.duotone
            && self.timeline == doc.timeline
            && self.channels == doc.channels
            && self.quick_mask == doc.quick_mask
            && self.patterns == doc.patterns
            && self.layers == doc.layers
    }
}

// `Arc`'s own equality only short-circuits on pointer identity for `Eq` data, which these are not:
// without the pointer checks a history step would walk the whole recorded layer tree.
impl PartialEq for PsdMergedImage {
    fn eq(&self, other: &Self) -> bool {
        self.compression == other.compression
            && self.version == other.version
            && self.channels == other.channels
            && self.depth == other.depth
            && self.mode == other.mode
            && self.has_alpha == other.has_alpha
            && (Arc::ptr_eq(&self.data, &other.data) || self.data == other.data)
            && (Arc::ptr_eq(&self.shows, &other.shows) || self.shows == other.shows)
    }
}

// The encoded bytes and the layers they show would repeat most of a document's debug output.
impl std::fmt::Debug for PsdMergedImage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PsdMergedImage")
            .field("compression", &self.compression)
            .field("bytes", &self.data.len())
            .field("version", &self.version)
            .field("channels", &self.channels)
            .field("depth", &self.depth)
            .field("mode", &self.mode)
            .field("has_alpha", &self.has_alpha)
            .finish_non_exhaustive()
    }
}

impl PsdMergedImage {
    /// The kept image when `doc` still shows what it showed when opened.
    pub fn for_unchanged(doc: &Document) -> Option<&PsdMergedImage> {
        doc.metadata.psd_merged.as_deref().filter(|kept| kept.shows.matches(doc))
    }
}
