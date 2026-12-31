//! The merged image a layered PSD/PSB was opened with, kept so that saving the document again
//! without an edit writes the file's own merged image rather than our render of the layers
//! (#4089). Other programs show only that image; a file opened and saved with no change must
//! keep looking the same in them.

use std::collections::HashSet;
use std::sync::Arc;

use crate::{
    AlphaChannel, ColorMode, ColorTable, Document, Duotone, GlobalLight, Group, Layer, LayerContent, Pattern, SampleType, Size, Timeline, layer_tree::LayerTree,
};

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
            && same_layers(&self.layers, &doc.layers)
    }

    /// Whether this state holds pixel tiles that `doc` no longer does.
    fn holds_tiles_besides(&self, doc: &Document) -> bool {
        let mut held = HashSet::new();
        doc.for_each_surface(|surface| held.extend(surface.tiles().map(|(_, tile)| Arc::as_ptr(tile))));
        // A document of this state's layers, so that the walk covers the same surfaces.
        let shown = Document {
            layers: self.layers.clone(),
            channels: self.channels.clone(),
            quick_mask: self.quick_mask.clone(),
            patterns: self.patterns.clone(),
            ..doc.clone()
        };
        let mut besides = false;
        shown.for_each_surface(|surface| besides = besides || surface.tiles().any(|(_, tile)| !held.contains(&Arc::as_ptr(tile))));
        besides
    }
}

/// Whether two layer lists are equal but for the groups' `expanded` flag, at every nesting level:
/// opening or closing a group in the Layers panel is a view change that leaves the merged image
/// as it was.
fn same_layers(a: &[Layer], b: &[Layer]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same_layer(a, b))
}

fn same_layer(a: &Layer, b: &Layer) -> bool {
    // Every field is named, so a field added to `Layer` has to be placed here.
    let Layer {
        id,
        name,
        visible,
        locks,
        blend,
        opacity,
        fill_opacity,
        clipped,
        mask,
        vector_mask,
        effects,
        label,
        content,
        frame,
        psd_blocks,
        psd_id,
        psd_rect,
        fill_cache,
        link_group,
        excluded_channels,
        blend_if,
        advanced,
        video,
        xmp,
        generative,
    } = a;
    let content_matches = match (content, &b.content) {
        (LayerContent::Group(x), LayerContent::Group(y)) => {
            let Group { children, expanded: _, artboard, frame_stroke } = x;
            artboard == &y.artboard && frame_stroke == &y.frame_stroke && same_layers(children, &y.children)
        }
        (x, y) => x == y,
    };
    content_matches
        && id == &b.id
        && name == &b.name
        && visible == &b.visible
        && locks == &b.locks
        && blend == &b.blend
        && opacity == &b.opacity
        && fill_opacity == &b.fill_opacity
        && clipped == &b.clipped
        && mask == &b.mask
        && vector_mask == &b.vector_mask
        && effects == &b.effects
        && label == &b.label
        && frame == &b.frame
        && psd_blocks == &b.psd_blocks
        && psd_id == &b.psd_id
        && psd_rect == &b.psd_rect
        && fill_cache == &b.fill_cache
        && link_group == &b.link_group
        && excluded_channels == &b.excluded_channels
        && blend_if == &b.blend_if
        && advanced == &b.advanced
        && video == &b.video
        && xmp == &b.xmp
        && generative == &b.generative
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

    /// Drops the kept image from `doc`, a state an edit just made, when the edit replaced or removed opened pixels: it
    /// would hold them in memory for as long as the document is open (#34365). The states from before the edit keep
    /// theirs, so Undo brings it back. An edit after which `doc` still holds all the opened pixels, such as hiding a
    /// layer, drops nothing: taking it back by hand makes the image match again.
    pub fn release_after_edit(doc: &mut Document) {
        if doc.metadata.psd_merged.as_ref().is_some_and(|kept| !kept.shows.matches(doc) && kept.shows.holds_tiles_besides(doc)) {
            doc.metadata.psd_merged = None;
        }
    }
}
