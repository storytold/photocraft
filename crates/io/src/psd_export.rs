//! [`Document`] → PSD/PSB.

use craft_psd::file::{GlobalLayerMask, LayerInfoPlacement};
use craft_psd::layer::{BlendingRanges, ChannelData, LayerFlags, LayerInfo, LayerMask as PsdMask, MaskData, MaskParameters};
use craft_psd::resources::{ImageResource, ResolutionInfo, ids, version_info_resource};
use craft_psd::{
    BlendMode as PsdBlend, ColorMode as PsdMode, Compression, Header, ImageData, LayerRecord, PsdFile, Rect as PsdRect, SectionType, TaggedBlock, Version,
};
use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_doc::{Document, Layer, LayerContent, LayerMask, Locks, SmartContentsId};
use photocraft_raster::{Interrupt, Surface};

use crate::adjust_map;
use crate::blocks;
use crate::pixels::{deinterleave, encode_be, psd_depth};
use crate::psd_import::REGENERATED;

mod banded;
mod document;
mod estimate;
mod merged;
mod resources;
mod smart;
mod stage;
pub(crate) use stage::STAGE_DOCUMENTS_FROM;

pub(crate) use document::document_to_psd_interruptible;
#[cfg(test)]
use document::document_to_psd_sized;
pub use document::{document_to_psd, document_to_psd_with, psd_always_has_merged_image};
use document::{document_to_psd_nested, mask_parameters};
pub(crate) use estimate::{fit_psd_size, psd_version, sign_global_blocks};
pub(crate) use resources::{
    global_block, guides_resource, imported_clipping_flatness_edit, imported_resource_data, keep_imported_resource, legacy_name, pascal_names_resource,
    path_resources, unicode_names_resource,
};
use smart::{
    LINK_KEYS, SmartOut, Source, contents_uuid, effects_unchanged, embed_source_hash, legacy_effects_current, masked, size_from_layer, smart_keys, upsert,
};

/// Blocks that define a layer's content as something other than pixels: fill (`SoCo`, `GdFl`,
/// `PtFl`), placed / smart object (`SoLd`, `PlLd`, `SoLE`), type (`TySh`) and shape fill (`vscg`).
/// A raster layer never writes them, nor adjustment blocks.
const RASTER_STALE_KEYS: [&[u8; 4]; 8] = [b"SoCo", b"GdFl", b"PtFl", b"SoLd", b"PlLd", b"SoLE", b"TySh", b"vscg"];

/// Photoshop uses this layer record bit to expose saved effects as editable styles (#16908).
const LAYER_HAS_EFFECTS: u8 = 0x20;

/// Photoshop counts four-byte alignment padding in the layer block's length.
fn align_layer_block(block: &mut TaggedBlock) {
    let size = block.data.len();
    let aligned = size.next_multiple_of(4);
    if size == aligned {
        return;
    }
    // Metadata readers expect the declared items to fill `shmd`. Count the pad in
    // the last item's length too, keeping every original byte outside that field.
    if block.key == *b"shmd"
        && let Ok(items) = craft_psd::metadata::parse_shmd(&block.data)
        && let Some(last) = items.last()
        && let Ok(length) = u32::try_from(last.data.len() + (aligned - size))
    {
        let data_start = size - last.data.len();
        block.data[data_start - 4..data_start].copy_from_slice(&length.to_be_bytes());
    }
    block.data.resize(aligned, 0);
}

/// The largest file written as PSD: past it, the document is saved as PSB (Large Document Format),
/// as Photoshop does.
const PSD_MAX_FILE_SIZE: u64 = 2 * 1024 * 1024 * 1024;
/// Room kept under [`PSD_MAX_FILE_SIZE`] for what the save adds after the conversion (the image
/// preview resource, a few KB).
const PSD_SAVE_HEADROOM: u64 = 1024 * 1024;

/// Options for [`document_to_psd_with`].
#[derive(Debug, Clone)]
pub struct PsdExportOptions {
    /// Write PSB even when the document fits PSD limits.
    pub force_psb: bool,
    /// Switch to PSB when the encoded file exceeds PSD's 2 GB limit (`fit_psd_size`). A writer
    /// that embeds the layer data elsewhere turns this off: the layered TIFF writes PSD-style
    /// layer data and falls back to PSB only when a length really overflows 32 bits.
    pub size_limit_psb: bool,
    /// Matte the merged image against white where it is translucent, as Photoshop does
    /// (`false` keeps straight colour under the alpha: for containers that store the composite
    /// with its own alpha, such as a layered TIFF). Does not apply to a merged image written back
    /// by `keep_opened_merged`.
    pub merged_matte: bool,
    /// Compression of the merged image (32-bit float documents are always written raw). Does not
    /// apply to a merged image written back by `keep_opened_merged`, which keeps its stored
    /// compression (raw only, for 32-bit float).
    pub merged_compression: Compression,
    /// Write the real merged image (Preferences › File Handling › Maximize PSD and PSB File
    /// Compatibility). `false` writes Photoshop's white placeholder instead and records
    /// `has_real_merged_data = false` in resource 1057: a smaller file and a faster save, but
    /// readers that only show the merged image see white. A document without layer records always
    /// gets the real image, since its pixels live nowhere else.
    pub maximize_compatibility: bool,
    /// The path of the document's own file: linked smart objects are resolved against it
    /// ([`crate::doc_path::resolve`]) before they are read and embedded.
    pub document_path: Option<std::path::PathBuf>,
    /// Read and embed the files linked smart objects name. On by default; automation turns it
    /// off, since a stored path is document data rather than a granted file: such a layer is
    /// then written as pixels, with a warning.
    pub read_linked_files: bool,
    /// Park each encoded channel on the scratch disk, not in memory, when the document's raw
    /// pixel bytes (layers and composite) reach this and spilling is on (`None`: never). The
    /// save then holds the file model's structure, not a second copy of its pixels (#5333).
    pub stage_on_scratch_from: Option<u64>,
    /// Write the document's ICC profile (resource 1039). Off leaves it out of the file only: the
    /// document's colours are still read through it (a CMYK document's layers and merged image).
    pub embed_icc: bool,
    /// Write back the merged image of the PSD/PSB the document was opened from while the document
    /// still shows what it showed then (#4089). A writer that reads the merged image as raw
    /// planes of its own (the layered TIFF) turns this off. It takes precedence over
    /// `merged_matte` and `merged_compression`: the stored image is written as it is.
    pub keep_opened_merged: bool,
}

/// Work shared by an export and the documents nested in its smart objects: the sources being
/// converted above (a source that contains itself is not converted again) and the bytes of nested
/// documents converted so far, across the whole save.
#[derive(Debug, Clone, Default)]
pub(super) struct NestedWork {
    pub(super) ancestors: Vec<[u8; 32]>,
    /// Bytes reserved for copies of linked records throughout this save.
    copied: std::sync::Arc<std::sync::atomic::AtomicU64>,
    pub(super) spent: std::sync::Arc<std::sync::atomic::AtomicU64>,
}

/// The most nested document bytes one save converts, counting each conversion at no less than
/// [`NESTED_MIN_CHARGE`]. Each nested document is exported with caches of its own, so a document
/// that lists many distinct sources, each listing many more, multiplies work at every level; this
/// bounds the whole tree. Far above what a document built in Photoshop carries.
const NESTED_BUDGET: u64 = 4 << 30;
const NESTED_MIN_CHARGE: u64 = 64 << 10;
/// The most bytes of preserved linked-source records one save copies for independent smart
/// objects that share a source (each copy is kept, then written out again).
const LINKED_COPY_BUDGET: u64 = 4 << 30;
/// The most working memory one fill layer's rendering may take.
const FILL_RENDER_BUDGET: u64 = 64 << 30;

impl Default for PsdExportOptions {
    fn default() -> Self {
        PsdExportOptions {
            force_psb: false,
            size_limit_psb: true,
            merged_matte: true,
            merged_compression: Compression::Rle,
            maximize_compatibility: true,
            document_path: None,
            read_linked_files: true,
            stage_on_scratch_from: None,
            embed_icc: true,
            keep_opened_merged: true,
        }
    }
}

/// The PSD ids of the layers a save writes, and which of those layers are not in the document.
#[derive(Default)]
struct LayerIds {
    ids: std::collections::HashMap<photocraft_doc::LayerId, u32>,
    /// Layers [`Ex::emit`] adds that are not in the document (the parts of a frame).
    export_only: std::collections::HashSet<photocraft_doc::LayerId>,
}

impl std::ops::Deref for LayerIds {
    type Target = std::collections::HashMap<photocraft_doc::LayerId, u32>;
    fn deref(&self) -> &Self::Target {
        &self.ids
    }
}

impl std::ops::DerefMut for LayerIds {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.ids
    }
}

struct Ex<'c> {
    /// The save's interrupt: a layer saved in bands checks it between bands and channels, so a
    /// cancelled save stops within a band (#5333).
    ctl: Interrupt<'c>,
    fmt: PixelFormat,
    /// Document resolution (for generated type-layer data).
    dpi: f32,
    /// The document's own file, which linked smart objects are resolved against.
    document: Option<std::path::PathBuf>,
    /// Whether linked files may be read and embedded ([`PsdExportOptions::read_linked_files`]).
    read_linked_files: bool,
    /// The sources above this document and the nested work done so far in this save.
    nested: NestedWork,
    /// Character/paragraph styles written into every type layer's engine data.
    text_styles: photocraft_doc::TextStyles,
    mask_fmt: PixelFormat,
    cc: usize,
    cmyk: bool,
    version: Version,
    next_id: u32,
    /// Reserved imported layer and generated divider IDs.
    used_ids: std::collections::HashSet<u32>,
    /// PSD ids assigned to document layers (kept from `psd_id` when unique).
    layer_ids: LayerIds,
    /// The generated `Txt2` object number of each type layer (a preserved `TySh` keeps its own
    /// `TextIndex`, others get the next free number; see `photocraft_text::psd::build_txt2`),
    /// written into the `TySh` data this export re-serializes.
    text_index: std::collections::HashMap<photocraft_doc::LayerId, i32>,
    canvas: photocraft_geom::Rect,
    records: Vec<LayerRecord>,
    warnings: Vec<String>,
    /// Guides (artboard blocks list the guides inside each board).
    guides: photocraft_doc::Guides,
    /// Layer comps to regenerate into each layer's `cmls`; None = preserved data still matches.
    comps: Option<(Vec<photocraft_doc::LayerComp>, Option<photocraft_doc::LayerComp>)>,
    /// The timeline the file opened with was deleted: layers drop their timeline data
    /// (`shmd` › `tmln`), which would bring it back on reopening.
    timeline_deleted: bool,
    /// Smart objects: embedded files and filter caches for the global blocks.
    smart: SmartOut,
    /// The document's patterns, which Pattern Fill layers are rendered from.
    patterns: Vec<photocraft_doc::Pattern>,
    /// How the stored pixels of a Pattern Fill layer take the pattern's colours: as the document
    /// paints them (the grey profile's greys in a Grayscale document, #14975).
    pattern_space: photocraft_compose::pattern::PatternSpace,
    /// The layer written as Photoshop's Background (see [`psd_background`]).
    background: Option<photocraft_doc::LayerId>,
    /// The transparent Index layer's locks when its record is written as RGB.
    index_layer_locks: Option<(photocraft_doc::LayerId, Locks)>,
    /// Where encoded channels go instead of memory ([`PsdExportOptions::stage_on_scratch_from`]).
    stage: Option<std::sync::Arc<stage::Stage>>,
}

/// The layer Photoshop should open as its Background: the bottom top-level layer when it is a
/// locked (transparency and position), unclipped, unmasked raster that is opaque over the whole
/// canvas at full opacity and Normal, as a Background always is. Photoshop recognises a
/// Background by the bottom layer having no transparency channel (measured on Photoshop 27.11:
/// with the `-1` channel written, 317 of 427 re-exported corpus files reopened with the
/// Background as an ordinary layer).
fn psd_background(doc: &Document) -> Option<photocraft_doc::LayerId> {
    let l = doc.layers.first()?;
    let LayerContent::Raster(s) = &l.content else { return None };
    let locked = l.locks.transparency && l.locks.position;
    let plain = !l.clipped && l.mask.is_none() && l.vector_mask.is_none() && l.opacity >= 1.0 && l.fill_opacity >= 1.0;
    let normal = l.blend == photocraft_doc::BlendMode::Normal;
    if !(locked && plain && normal) {
        return None;
    }
    let canvas = doc.bounds();
    if canvas.is_empty() || s.content_bounds() != canvas {
        return None;
    }
    crate::flat::opaque_surface(s, canvas).then_some(l.id)
}

/// How deep embedded documents are exported inside each other before a smart object is written
/// as pixels instead.
const MAX_NESTING: u32 = 8;

/// `file` (a path [`crate::doc_path::resolve`] accepted) as the file to read, when it is inside the
/// folder of `document` after symlinks are resolved. A document is data a user may have received:
/// the paths in it are not grants to read other places on this computer, so a save embeds only
/// files that sit with the document, where a person who moves the document moves them too.
#[cfg(not(target_arch = "wasm32"))]
fn inside_document_folder(file: &std::path::Path, document: Option<&std::path::Path>) -> Result<std::path::PathBuf, String> {
    let folder = document
        .and_then(std::path::Path::parent)
        .filter(|p| !p.as_os_str().is_empty())
        .map_or_else(|| document.map(|_| std::path::PathBuf::from(".")), |p| Some(p.to_path_buf()))
        .ok_or("the document has not been saved, so there is no folder it may read from")?;
    let folder = std::fs::canonicalize(folder).map_err(|e| format!("the document's folder can't be read: {e}"))?;
    let real = std::fs::canonicalize(file).map_err(|e| format!("it can't be read: {e}"))?;
    if real.starts_with(&folder) { Ok(real) } else { Err("it is outside the document's folder".to_string()) }
}

/// Bytes of working memory rendering a fill over `canvas` takes: its float RGBA pixels, the float
/// samples converted to `fmt`, and the surface they are written into.
fn fill_working_bytes(canvas: photocraft_geom::Rect, fmt: PixelFormat) -> u64 {
    let area = u64::from(canvas.width()).saturating_mul(u64::from(canvas.height()));
    let channels = fmt.channels() as u64;
    area.saturating_mul(20 + 4 * channels).saturating_add(photocraft_raster::tile_storage_bytes(canvas, &fmt))
}

fn h_of(r: photocraft_geom::Rect) -> usize {
    r.height() as usize
}

fn psd_mode(m: ColorMode) -> PsdMode {
    match m {
        ColorMode::Grayscale => PsdMode::Grayscale,
        ColorMode::Cmyk => PsdMode::Cmyk,
        ColorMode::Lab => PsdMode::Lab,
        _ => PsdMode::Rgb,
    }
}

fn to_psd_rect(r: photocraft_geom::Rect) -> PsdRect {
    PsdRect { top: r.y0, left: r.x0, bottom: r.y1, right: r.x1 }
}

/// A 0..1 value as the byte PSD stores it, clamped: a mask density, a layer opacity. A value that
/// is not a number counts as full, so a layer whose opacity arrived broken is saved visible; `as
/// u8` alone would turn NaN into 0 and hide it without a word (#8612 review).
fn q255(v: f32) -> u8 {
    if v.is_nan() {
        return 255;
    }
    (v.clamp(0.0, 1.0) * 255.0).round() as u8
}

/// Whether `s`, written in `fmt` (the file's layer format), shows something outside its pixels:
/// its default pixel in `fmt` is not clear. A surface without alpha shows its default opaque,
/// black where it is all zero; a layer record has no place for it either way.
pub(crate) fn shows_default(s: &Surface, fmt: PixelFormat) -> bool {
    let d = photocraft_raster::convert_pixel(&s.format(), &fmt, &s.default_pixel());
    if fmt.alpha { d.last().is_some_and(|a| *a != 0.0) } else { d.iter().any(|c| *c != 0.0) }
}

/// Whether a layer or mask rect is within what a PSD layer may span (the reader's limit, so a
/// written layer reopens with its pixels).
fn within_psd_limit(r: photocraft_geom::Rect) -> bool {
    r.width() <= craft_psd::header::MAX_DIMENSION && r.height() <= craft_psd::header::MAX_DIMENSION
}

/// The contents `img` of `sm` placed in the document, before any smart filter.
fn place_unfiltered(
    sm: &photocraft_doc::SmartObject,
    img: &Surface,
    bounds: photocraft_geom::Rect,
) -> std::result::Result<Surface, photocraft_raster::AllocationError> {
    match &sm.perspective {
        Some(p) => {
            let h = photocraft_algo::transform::Homography(*p);
            photocraft_algo::warp::place_source_projective_sampled(img, bounds, &h, sm.warp.as_ref(), sm.sampling())
        }
        None => photocraft_algo::warp::place_source_sampled(img, bounds, &sm.transform, sm.warp.as_ref(), sm.sampling()),
    }
}

impl Ex<'_> {
    fn compression(&self) -> Compression {
        if self.fmt.sample == SampleType::F32 { Compression::ZipPrediction } else { Compression::Rle }
    }

    /// One channel, compressed, else raw. An error when even raw encoding fails: writing the
    /// plane anyway would store a channel this reader rejects, so the layer would reopen empty
    /// without a word (#8612).
    fn encode(&self, id: i16, plane: &[u8], w: usize, h: usize) -> Result<ChannelData, String> {
        let depth = psd_depth(self.fmt.sample);
        // Photoshop writes empty layer/mask channels as just the raw compression code.
        // A ZIP stream for a zero-sized channel makes readers try to decompress an
        // invalid image extent (notably psd-tools for 32-bit adjustment layers).
        let compression = if w == 0 || h == 0 { Compression::Raw } else { self.compression() };
        let c = ChannelData::encode(id, compression, plane, w, h, depth, self.version)
            .or_else(|_| ChannelData::encode(id, Compression::Raw, plane, w, h, depth, self.version))
            .map_err(|e| e.to_string())?;
        Ok(match &self.stage {
            Some(stage) => stage.channel(c),
            None => c,
        })
    }

    fn empty_channels(&self) -> Vec<ChannelData> {
        // A zero-sized channel is just its compression code: nothing to encode, nothing to fail.
        (-1..self.cc as i16).map(|id| self.encode(id, &[], 0, 0).unwrap_or_else(|_| ChannelData::new(id, Some(Compression::Raw), Vec::new()))).collect()
    }

    /// A generative layer's pixels with a default pixel that is not clear written out over the
    /// canvas (#17243): a variation that is one colour everywhere shows it through its default
    /// pixel, which a layer record has no place for, so the layer would reopen clear there. The
    /// copy is in the file's layer format over a clear default, so every pixel it shows is
    /// content (an opaque black default of pixels without alpha too). Pixels so far past the
    /// canvas that the rect would be wider or taller than a layer may be are left out of it, with
    /// a warning: the layer's pixels then cover the canvas, and its variations keep the rest. None
    /// when the default is clear, when the save is cancelled, or (with a warning) when the copy
    /// doesn't fit in memory.
    fn default_written(&mut self, s: &Surface, name: &str) -> Option<Surface> {
        // A cancelled save is not returned (`export_stages_with_renderer` checks again), so nothing is built for it.
        if !shows_default(s, self.fmt) || self.ctl.cancelled() {
            return None;
        }
        let converted;
        let shown = if s.format() == self.fmt {
            s
        } else {
            converted = match s.try_convert(self.fmt) {
                Ok(c) => c,
                Err(e) => {
                    self.warnings.push(format!("layer \"{name}\": the colour it shows outside its pixels could not be written ({e})"));
                    return None;
                }
            };
            self.warnings.push(format!("layer \"{name}\": pixels converted from {:?} to {:?}", s.format(), self.fmt));
            &converted
        };
        let mut r = self.canvas.union(&shown.content_bounds());
        if !within_psd_limit(r) {
            self.warnings.push(format!("layer \"{name}\": its pixels reach too far past the canvas for one layer, so it was saved as the canvas shows it"));
            r = self.canvas;
        }
        let mut out = Surface::new(self.fmt);
        match shown.try_to_interleaved(r).and_then(|px| out.try_write_interleaved(r, &px)) {
            Ok(()) => Some(out),
            Err(e) => {
                self.warnings.push(format!("layer \"{name}\": the colour it shows outside its pixels could not be written ({e})"));
                None
            }
        }
    }

    /// A layer's pixels as PSD channels: the rect its content spans, one encoded plane per
    /// channel, and the warnings to show the user (a rect past what a PSD layer may span, or a
    /// plane that would not encode, writes an empty layer and says why — #8612).
    /// `stored` is the rect the layer was read with (see `Layer::psd_rect`): kept while the
    /// pixels fit inside it, so margins of untouched pixels aren't cropped on resave.
    fn pixel_channels(&self, s: &Surface, stored: Option<photocraft_geom::Rect>, name: &str) -> (PsdRect, Vec<ChannelData>, Vec<String>) {
        let mut warnings = Vec::new();
        let s = if s.format() != self.fmt {
            warnings.push(format!("layer \"{name}\": pixels converted from {:?} to {:?}", s.format(), self.fmt));
            s.convert(self.fmt)
        } else {
            s.clone()
        };
        let content = s.content_bounds();
        if content.is_empty() {
            return (PsdRect::default(), self.empty_channels(), warnings);
        }
        // A layer record is one dense rectangle, so a few pixels far apart make a box of mostly
        // nothing, gathered and then copied again. Past `banded_from` the layer is gathered and
        // encoded a band of rows at a time instead (#5333).
        // A stored rect is only reused while it holds the content and stays gatherable: a
        // hostile record rect (import keeps it even when it refused to decode the layer) would
        // otherwise make the save gather a huge empty area.
        let fits = |k: &photocraft_geom::Rect| {
            let bytes = u64::from(k.width()).saturating_mul(u64::from(k.height())).saturating_mul(s.format().bytes_per_pixel() as u64);
            k.contains_rect(&content) && bytes <= banded::MAX_LAYER_GATHER_BYTES
        };
        let r = stored.filter(fits).unwrap_or(content);
        let dense = u64::from(r.width()).saturating_mul(u64::from(r.height())).saturating_mul(s.format().bytes_per_pixel() as u64);
        // Wider or taller than a PSD layer may be: the reader refuses such a rect, so the layer
        // would reopen empty. Said once here, before either path tries to write it (#8612).
        if !within_psd_limit(r) {
            warnings.push(format!("layer \"{name}\" spans {}×{} px, too large to write: saved without its pixels", r.width(), r.height()));
            return (PsdRect::default(), self.empty_channels(), warnings);
        }
        if dense > banded::banded_from() {
            return (to_psd_rect(r), self.banded_channels(&s, r), warnings);
        }
        // The interleaved gather is the sequential pass for full-canvas layers, so it runs
        // in row bands on all cores and the band results concatenate in order.
        let row_len = r.width() as usize;
        let bands = crate::pixels::bands(h_of(r));
        let parts =
            crate::pixels::par_map(bands, |rows| s.to_interleaved(photocraft_geom::Rect::new(r.x0, r.y0 + rows.start as i32, r.x1, r.y0 + rows.end as i32)));
        let mut bytes = Vec::with_capacity(row_len * h_of(r) * s.format().bytes_per_pixel());
        for part in parts {
            bytes.extend_from_slice(&part);
            // Free gathered bands before allocating channel planes below; pooling them here
            // retains another layer-sized allocation throughout deinterleave.
        }
        if self.fmt.mode == ColorMode::Lab && self.fmt.sample == SampleType::U16 {
            crate::pixels::lab16_chroma(&mut bytes, self.cc + 1, false);
        }
        let mut invert = vec![self.cmyk; self.cc];
        invert.push(false);
        let planes = deinterleave(&bytes, self.cc + 1, self.fmt.sample, &invert);
        drop(bytes);
        let (w, h) = (r.width() as usize, r.height() as usize);
        // Alpha (-1) first, then the colour channels; each compressed on its own thread.
        let order: Vec<(i16, &Vec<u8>)> =
            std::iter::once((-1, &planes[self.cc])).chain(planes.iter().take(self.cc).enumerate().map(|(c, p)| (c as i16, p))).collect();
        let ch = crate::pixels::par_map(order, |(id, plane)| self.encode(id, plane, w, h));
        match ch.into_iter().collect::<Result<Vec<_>, _>>() {
            Ok(ch) => (to_psd_rect(r), ch, warnings),
            Err(e) => {
                warnings.push(format!("layer \"{name}\": its pixels could not be encoded ({e}): saved without its pixels"));
                (PsdRect::default(), self.empty_channels(), warnings)
            }
        }
    }

    /// A layer mask as PSD writes it: its rect and the encoded plane, or the vector mask's
    /// density and feather where it has one. An error when the plane will not encode, so the
    /// caller can say so instead of writing a mask that reopens empty (#8612).
    fn mask(&self, m: &LayerMask, vector: Option<(f32, f32)>) -> Result<(MaskData, Option<ChannelData>), String> {
        let s = if m.surface.format() != self.mask_fmt { m.surface.convert(self.mask_fmt) } else { m.surface.clone() };
        let default = s.default_pixel().first().copied().unwrap_or(0.0);
        let r = s.content_bounds();
        if !within_psd_limit(r) {
            return Err(format!("it spans {}×{} px, past the PSD limit of {} px", r.width(), r.height(), craft_psd::header::MAX_DIMENSION));
        }
        // Past the gather size a mask is written band by band, as a layer is (`banded`), however
        // sparse: empty tiles read as the default pixel, so dense, edge-only and sparse masks all
        // save (autocraft-bot on #10262).
        let dense = u64::from(r.width()).saturating_mul(u64::from(r.height())).saturating_mul(s.format().bytes_per_pixel() as u64);
        let banded = dense > banded::banded_from();
        let (w, h) = (r.width() as usize, r.height() as usize);
        let plane = if r.is_empty() || banded { Vec::new() } else { deinterleave(&s.to_interleaved(r), 1, self.mask_fmt.sample, &[false]).remove(0) };
        let mut flags = 0u8;
        if !m.linked {
            flags |= PsdMask::FLAG_RELATIVE;
        }
        if !m.enabled {
            flags |= PsdMask::FLAG_DISABLED;
        }
        let parameters = mask_parameters(Some((m.density, m.feather)), vector);
        if parameters.is_some() {
            flags |= PsdMask::FLAG_PARAMETERS;
        }
        let pm = PsdMask {
            rect: if r.is_empty() { PsdRect::default() } else { to_psd_rect(r) },
            default_color: q255(default),
            flags,
            trailing: if parameters.is_none() { vec![0, 0] } else { Vec::new() },
            parameters,
            real: None,
            real_first: true,
        };
        let channel = if banded { self.banded_mask(&s, r)? } else { self.encode(-2, &plane, w, h)? };
        Ok((MaskData::Mask(pm), Some(channel)))
    }

    /// Prefer numbers above imported layer IDs, wrapping safely at u32::MAX.
    fn fresh_id(&mut self) -> u32 {
        loop {
            self.next_id = self.next_id.wrapping_add(1).max(1);
            if self.used_ids.insert(self.next_id) {
                return self.next_id;
            }
        }
    }

    fn layer_id(&mut self, l: &Layer) -> u32 {
        match self.layer_ids.get(&l.id) {
            Some(id) => *id,
            None => self.fresh_id(),
        }
    }

    fn record(&mut self, l: &Layer, extra: Vec<TaggedBlock>, pixels: Option<&Surface>) -> LayerRecord {
        let id = self.layer_id(l);
        let (rect, mut channels, warnings) = match pixels {
            Some(s) => self.pixel_channels(s, l.psd_rect, &l.name),
            None => (PsdRect::default(), self.empty_channels(), Vec::new()),
        };
        self.warnings.extend(warnings);
        let mut mask = MaskData::None;
        // Vector mask density/feather live in the mask parameters, with or without a user mask.
        // A shape layer's path is its vector mask, with the shape's own density and feather.
        let vector = match &l.content {
            LayerContent::Shape(sh) if l.vector_mask.is_none() => Some((sh.density, sh.feather)),
            _ => l.vector_mask.as_ref().map(|vm| (vm.density, vm.feather)),
        };
        let mut user_mask = false;
        if let Some(m) = &l.mask {
            match self.mask(m, vector) {
                Ok((md, ch)) => {
                    mask = md;
                    channels.extend(ch);
                    user_mask = true;
                }
                Err(e) => self.warnings.push(format!("layer \"{}\": its layer mask could not be encoded ({e}): saved without it", l.name)),
            }
        }
        // No user mask written (none, or one that couldn't be encoded): the vector mask's density
        // and feather still go in as parameters.
        if !user_mask && let Some(parameters) = mask_parameters(None, vector) {
            // Parameters only: no user mask channel, so nothing hides on re-import.
            mask = MaskData::Mask(PsdMask {
                rect: PsdRect::default(),
                default_color: 255,
                flags: PsdMask::FLAG_PARAMETERS,
                parameters: Some(parameters),
                real: None,
                trailing: Vec::new(),
                real_first: true,
            });
        }
        // A Background carries no transparency channel: that is how Photoshop tells it apart.
        if self.background == Some(l.id) {
            channels.retain(|c| c.id != -1);
        }
        // As Photoshop writes them: bit 4 is meaningful, and set for layers whose pixels don't
        // show (adjustment layers and shapes).
        let mut flags = LayerFlags(LayerFlags::BIT4_USEFUL);
        if matches!(l.content, LayerContent::Adjustment(_) | LayerContent::Shape(_)) {
            flags.0 |= LayerFlags::PIXEL_DATA_IRRELEVANT;
        }
        let locks = self.index_layer_locks.filter(|(id, _)| *id == l.id).map_or(l.locks, |(_, locks)| locks);
        flags.set_hidden(!l.visible);
        flags.set_transparency_protected(locks.transparency);
        let mut blocks = vec![TaggedBlock::unicode_name(&l.name), TaggedBlock::layer_id(id)];
        let lspf = blocks::lspf_from_locks(&locks);
        if lspf != 0 {
            blocks.push(TaggedBlock::protection(lspf));
        }
        if l.label != photocraft_doc::LabelColor::None {
            blocks.push(TaggedBlock::sheet_color(blocks::label_index(l.label)));
        }
        blocks.push(TaggedBlock::fill_opacity(q255(l.fill_opacity)));
        // Effects: the original lfx2 while the effects are unchanged (or
        // could not be decoded at all); otherwise regenerated.
        let fx = &l.effects;
        for effect in &fx.items {
            use photocraft_doc::effects::Effect;
            let modes = match effect {
                Effect::DropShadow(s) | Effect::InnerShadow(s) => [Some(s.common.blend), None],
                Effect::OuterGlow(g) | Effect::InnerGlow(g) => [Some(g.common.blend), None],
                Effect::Stroke(s) => [Some(s.common.blend), None],
                Effect::ColorOverlay { common, .. } | Effect::GradientOverlay { common, .. } | Effect::PatternOverlay { common, .. } => {
                    [Some(common.blend), None]
                }
                Effect::Satin(s) => [Some(s.common.blend), None],
                Effect::BevelEmboss(b) => [Some(b.highlight.blend), Some(b.shadow.blend)],
            };
            for mode in modes.into_iter().flatten() {
                if !mode.has_psd_equivalent() {
                    self.warnings.push(format!(
                        "layer \"{}\", {}: {} has no PSD equivalent and was written as Normal; save as .pcraft to preserve it",
                        l.name,
                        effect.label(),
                        mode.label()
                    ));
                }
            }
        }
        // A generated modern style would supersede the legacy block on reopen, losing
        // effects we cannot decode (such as bevels). Keep the original alone until edited.
        let multi = extra.iter().any(|b| &b.key == b"lmfx");
        let legacy = extra.iter().find(|b| &b.key == b"lrFX").and_then(|b| crate::effects_map::parse_lrfx(&b.data));
        // Groups ignore lrFX on import, even when a copied style happens to match it.
        let legacy_unchanged =
            !l.is_group() && fx.psd_raw.is_none() && !multi && legacy.as_ref().is_some_and(|(enabled, items)| *enabled == fx.enabled && *items == fx.items);
        let lfx2 = match effects_unchanged(l) {
            _ if legacy_unchanged => None,
            Some(true) | None if fx.psd_raw.is_some() => fx.psd_raw.as_ref().map(|r| r.to_vec()),
            _ => (!fx.items.is_empty()).then(|| crate::effects_map::write_lfx2(fx.enabled, &fx.items)),
        };
        let has_modern_effects = lfx2.is_some() || multi;
        if has_modern_effects {
            flags.0 |= LAYER_HAS_EFFECTS;
        }
        if let Some(d) = lfx2 {
            let key = if l.is_group() { *b"lfxs" } else { *b"lfx2" };
            blocks.push(TaggedBlock::new(key, d));
        }
        // A cleared legacy style has no modern block or raw style to signal the edit.
        let cleared = !l.is_group() && fx.items.is_empty() && legacy.is_some_and(|(_, items)| !items.is_empty());
        let keep_with_modern = !l.is_group() && (fx.psd_raw.is_some() || multi) && legacy_effects_current(l);
        let drop_legacy = if has_modern_effects { !keep_with_modern } else { cleared };
        blocks.extend(extra.into_iter().filter(|b| &b.key != b"lrFX" || !drop_legacy));
        for block in &mut blocks {
            align_layer_block(block);
        }
        if !l.blend.has_psd_equivalent() {
            self.warnings.push(format!(
                "layer \"{}\": {} has no PSD equivalent and was written as Normal; save as .pcraft to preserve it",
                l.name,
                l.blend.label()
            ));
        }
        LayerRecord {
            rect,
            channels,
            blend_mode: PsdBlend::from_key(l.blend.psd_key()),
            opacity: q255(l.opacity),
            clipping: u8::from(l.clipped),
            flags,
            filler: 0,
            mask,
            blending_ranges: crate::blocks::ranges_from_blend_if(&l.blend_if, self.cc),
            name: legacy_name(&l.name),
            blocks,
            extra_trailing: Vec::new(),
        }
    }

    /// The adjustment part of [`Self::content_blocks`] for layer `l` holding `a`: keeps a preserved
    /// block of `raw` that still decodes to `a` (or a Gradient Map retargeted in place, or the
    /// verbatim block of an unknown type); otherwise drops the stale blocks from `raw` and pushes
    /// the regenerated ones onto `regenerated`, warning about anything PSD cannot hold as it is.
    fn adjustment_blocks(&mut self, l: &Layer, a: &photocraft_doc::Adjustment, raw: &mut Vec<([u8; 4], Vec<u8>)>, regenerated: &mut Vec<([u8; 4], Vec<u8>)>) {
        let channels = match self.fmt.mode {
            ColorMode::Rgb => adjust_map::Channels::Rgb,
            ColorMode::Grayscale => adjust_map::Channels::Gray,
            ColorMode::Cmyk => adjust_map::Channels::Cmyk,
            ColorMode::Lab => adjust_map::Channels::Lab,
            _ => adjust_map::Channels::Other,
        };
        let cged = raw.iter().find(|(k, _)| k == b"CgEd").map(|(_, d)| d.clone());
        let keep = raw.iter().any(|(k, d)| {
            // A previously saved PhotoCraft v2 Photo Filter block may be 18 bytes.
            // It parses here, but Photoshop requires four-byte alignment, so repair
            // that legacy record on re-save rather than preserving the broken bytes.
            let legacy_phfl = k == b"phfl" && d.starts_with(&[0, 2]) && d.len() % 4 != 0;
            // Older PhotoCraft builds wrote `grdm` 2 bytes short of four-byte alignment,
            // which makes Photoshop refuse the file (#8070): regenerate it too.
            let legacy_grdm = k == b"grdm" && adjust_map::is_unpadded_photocraft_gradient_map(d);
            !legacy_phfl && !legacy_grdm && adjust_map::ADJUSTMENT_KEYS.contains(&k) && adjust_map::parse(k, d, cged.as_deref(), channels) == *a
        });
        // A Gradient Map whose stops are unchanged keeps the file's own block (stops in
        // the document's CMYK/Lab/Gray space, smoothness, method) with Reverse and Dither
        // updated in place.
        let keep = keep
            || (matches!(a, photocraft_doc::Adjustment::GradientMap { .. })
                && raw
                    .iter_mut()
                    .any(|(k, d)| k == b"grdm" && !adjust_map::is_unpadded_photocraft_gradient_map(d) && adjust_map::retarget_gradient_map(d, a, channels)));
        // An adjustment type no mapper knows (#6575) is its block: kept verbatim, and
        // never written a second time beside a stale copy.
        let own = match a {
            photocraft_doc::Adjustment::Unsupported { psd_key, .. } => Some(psd_key.as_bytes()),
            _ => None,
        };
        let keep =
            keep || matches!(a, photocraft_doc::Adjustment::Unsupported { raw: r, .. } if raw.iter().any(|(k, d)| own == Some(&k[..]) && d[..] == r[..]));
        if !keep {
            raw.retain(|(k, _)| !adjust_map::ADJUSTMENT_KEYS.contains(&k) && k != b"CgEd" && own != Some(&k[..]));
            // A Channel Mixer whose outputs don't match the document's mode has no
            // PSD encoding that reads back as it is: save its nearest equivalent.
            let reshaped = adjust_map::mixer_for(a, channels);
            let target = reshaped.as_ref().unwrap_or(a);
            // No Photoshop sample shows a monochrome CMYK `mixr` yet (#8047), so its layout would
            // be a guess: such a mixer is saved only as the imported block it came from (kept
            // above), never regenerated, whether it was a CMYK mixer or an RGB one reshaped here.
            let unconfirmed = matches!(target, photocraft_doc::Adjustment::ChannelMixer { cmyk: Some(_), monochrome: true, .. });
            if unconfirmed {
                self.warnings
                    .push(format!("layer \"{}\": monochrome CMYK Channel Mixer is not written to PSD (its Photoshop layout is not confirmed yet)", l.name));
                return;
            }
            if reshaped.is_some() {
                let shape = if channels == adjust_map::Channels::Cmyk { "cyan, magenta, yellow and black" } else { "red, green and blue" };
                self.warnings.push(format!("layer \"{}\": Channel Mixer saved with {shape} outputs, the document mode's own", l.name));
            }
            let w = adjust_map::write(target);
            if w.is_empty() {
                self.warnings.push(format!("layer \"{}\": {} adjustment is not yet written to PSD", l.name, a.label()));
            }
            // Photoshop's `clrL` descriptor has no interpolation setting, so the
            // reopened layer renders trilinear.
            if matches!(a, photocraft_doc::Adjustment::ColorLookup { tetrahedral: true, .. }) {
                self.warnings
                    .push(format!("layer \"{}\": Color Lookup tetrahedral interpolation is saved as trilinear (PSD has no interpolation setting)", l.name));
            }
            regenerated.extend(w);
        }
    }

    /// Content blocks for `l`: preserved raw blocks (with `psd_raw`
    /// overrides) plus regenerated adjustment/fill blocks. A preserved
    /// adjustment or fill block is reused verbatim while it still decodes to
    /// the layer's current parameters; otherwise it is regenerated.
    /// Sets the `TySh` of type layer `t` (of `l`) in its blocks `raw`, warning when the layer can
    /// only be written as pixels.
    fn type_blocks(&mut self, l: &Layer, t: &photocraft_doc::TextLayer, raw: &mut Vec<([u8; 4], Vec<u8>)>) {
        if matches!(t.shape, photocraft_doc::text::TextShape::Area { .. }) {
            self.warnings.push(format!("layer \"{}\": area type is saved as paragraph text over its path's bounds (PSD area type is not written yet)", l.name));
        }
        // PSD has no setting for it (#19136): the lines after the first reopen on the path's upper run.
        // Only horizontal text with something after its first line break (a paragraph or a forced line break) has
        // lines on the lower half to lose.
        let breaks = ['\n', '\r', '\u{3}'];
        if matches!(&t.shape, photocraft_doc::text::TextShape::Path { path, lower_half: true, .. } if path.closed)
            && t.orientation != photocraft_doc::text::Orientation::Vertical
            && t.text.split_once(breaks).is_some_and(|(_, rest)| rest.chars().any(|c| !c.is_whitespace() && !breaks.contains(&c)))
        {
            self.warnings.push(format!(
                "layer \"{}\": path text with its lower lines on the lower half is saved as ordinary path text (PSD has no such setting)",
                l.name
            ));
        }
        if t.paragraphs.iter().any(|p| p.style.list.is_some()) {
            self.warnings.push(format!("layer \"{}\": list markers are not saved (PSD lists are not written yet); the paragraphs keep their text", l.name));
        }
        match self.type_tysh(l, t) {
            Some(d) => match raw.iter_mut().find(|(k, _)| k == b"TySh") {
                Some(e) => e.1 = d.to_vec(),
                None => raw.push((*b"TySh", d.to_vec())),
            },
            // No block to write (none generated for a layer without PSD data): drop an imported
            // one too, or the file would reopen with the text from before the edit.
            None => raw.retain(|(k, _)| k != b"TySh"),
        }
        if !raw.iter().any(|(k, _)| k == b"TySh") {
            self.warnings.push(format!("layer \"{}\": text layer written as pixels (no TySh data)", l.name));
        }
    }

    /// The `TySh` block to write for type layer `t` of `l`, or `None` to write it as pixels.
    fn type_tysh(&self, l: &Layer, t: &photocraft_doc::TextLayer) -> Option<std::sync::Arc<Vec<u8>>> {
        // Text layers without PSD data (created here) get a generated TySh.
        let generated = t.psd_raw.is_none().then(|| photocraft_text::psd::build_tysh(t, self.dpi, None)).flatten().map(std::sync::Arc::new);
        let src = t.psd_raw.as_ref().or(generated.as_ref())?;
        // Character/paragraph style sheets from the document's styles.
        let styled = crate::text_styles_map::export_tysh(src, t, &self.text_styles, self.dpi).map(std::sync::Arc::new);
        // `TextIndex` names the layer's object in the document's `Txt2` (where the
        // auto-kern mode lives); left at 0, every type layer would claim object 0 (#1348).
        // Keep an unchanged preserved TySh byte-for-byte (corpus_tysh_lossless).
        // Duplicate or out-of-range file TextIndex values must be renumbered,
        // however, even when no style sheet needed rebuilding: otherwise two
        // layers may read the same Txt2 object and acquire the wrong kerning.
        let idx = self.text_index.get(&l.id).copied().unwrap_or(0);
        let rewrite = styled.as_ref().or(generated.as_ref()).or_else(|| Some(src).filter(|d| photocraft_text::psd::text_index(d.as_slice()) != Some(idx)));
        let fresh = rewrite.and_then(|d| photocraft_text::psd::set_text_index(d.as_slice(), idx)).map(std::sync::Arc::new);
        Some(fresh.or(styled).unwrap_or_else(|| src.clone()))
    }

    fn content_blocks(&mut self, l: &Layer) -> Vec<TaggedBlock> {
        let mut raw: Vec<([u8; 4], Vec<u8>)> = l.psd_blocks.iter().filter(|(k, _)| !REGENERATED.contains(&k)).map(|(k, d)| (*k, d.to_vec())).collect();
        // A stale multi-effects block would override the regenerated lfx2.
        if effects_unchanged(l) == Some(false) {
            raw.retain(|(k, _)| k != b"lmfx");
        }
        // A stale legacy block is read back when no lfx2 is written, as after Clear Layer Style (#23841).
        if !legacy_effects_current(l) {
            raw.retain(|(k, _)| k != b"lrFX");
        }
        // Regenerate the private preview from its typed, source-bound value. Never retain a
        // stale block after source replacement or rasterization.
        // The compressed-SVG marker this version knows is written from `svgz_as_vector` below; a
        // payload it does not know stays with the unchanged Smart Object.
        let smart = matches!(l.content, LayerContent::Smart(_));
        raw.retain(|(key, data)| {
            key != &crate::vector_preview::PSD_KEY && (key != &crate::svg::PSD_VECTOR_SVGZ || (smart && data.as_slice() != crate::svg::PSD_VECTOR_SVGZ_V1))
        });
        // The method a Smart Object is drawn with is written from the object below, under the same rule as that
        // marker: a payload this version does not know stays with a Smart Object that has no method to write.
        let method = match &l.content {
            LayerContent::Smart(sm) => crate::smart_map::method_block(sm),
            _ => None,
        };
        raw.retain(|(key, data)| key != &crate::smart_map::METHOD_KEY || (smart && method.is_none() && crate::smart_map::read_method(data).is_none()));
        let mut regenerated: Vec<([u8; 4], Vec<u8>)> = Vec::new();
        // `keys` is in the importer's priority order (`psd_raw` came from the first key present),
        // not file order: Photoshop writes `PlLd` before `SoLd`, and overwriting the first match
        // in file order put `soLD` data under the `PlLd` key (#200).
        let set_principal = |raw: &mut Vec<([u8; 4], Vec<u8>)>, keys: &[&[u8; 4]], data: Option<&std::sync::Arc<Vec<u8>>>| {
            let Some(d) = data else { return };
            match keys.iter().find_map(|k| raw.iter().position(|(rk, _)| rk == *k)) {
                Some(i) => raw[i].1 = d.to_vec(),
                None => raw.push((*keys[0], d.to_vec())),
            }
        };
        // `shift`: how far the file's pattern phase lies from the layer's
        // ([`blocks::pattern_phase_shift`], #19990). The kept block is compared as the importer
        // reads it, with the shift taken off, so an unedited fractional phase keeps its block and
        // the descriptor entries the writer does not know.
        let fill_rule = |raw: &mut Vec<([u8; 4], Vec<u8>)>, regenerated: &mut Vec<([u8; 4], Vec<u8>)>, f: &photocraft_doc::Fill, shift: Option<(f32, f32)>| {
            let as_read = |k: &[u8; 4], d: &[u8]| {
                let mut read = blocks::parse_fill(k, d)?;
                if let Some((dx, dy)) = shift {
                    blocks::shift_pattern_phase(&mut read, (-dx, -dy));
                }
                Some(read)
            };
            let keep = raw.iter().any(|(k, d)| {
                matches!(k, b"SoCo" | b"GdFl" | b"PtFl") && (as_read(k, d.as_slice()).as_ref() == Some(f) || blocks::is_fill_before_smooth_curve(k, d, f))
            });
            if !keep {
                raw.retain(|(k, _)| !matches!(k, b"SoCo" | b"GdFl" | b"PtFl"));
                let write = if matches!(l.content, LayerContent::Shape(_)) { blocks::write_shape_fill } else { blocks::write_fill };
                let written = match shift {
                    // The file measures the phase from the document origin, not from the corner
                    // of the layer's hide-all mask.
                    Some(by) => {
                        let mut written = f.clone();
                        blocks::shift_pattern_phase(&mut written, by);
                        write(&written)
                    }
                    None => write(f),
                };
                regenerated.push(written);
            }
        };
        match &l.content {
            LayerContent::Adjustment(a) => self.adjustment_blocks(l, a, &mut raw, &mut regenerated),
            LayerContent::Fill(f) => fill_rule(&mut raw, &mut regenerated, f, blocks::pattern_phase_shift(l, self.canvas)),
            LayerContent::Shape(sh) => {
                // A shape whose fill lives in `vscg` (every shape Photoshop CS6 and later
                // writes) keeps it there: `shape_blocks` rewrites that block when the fill
                // changes. A second fill block next to it (`SoCo`/`GdFl`/`PtFl`) is something
                // Photoshop never writes (none of the corpus shapes has one) and made an
                // unedited re-save differ from the file it came from (#1281). One that an
                // earlier save left there is dropped: it would go stale once the fill changes.
                let in_vscg = raw.iter().any(|(k, d)| k == b"vscg" && crate::vector_map::fill_from_vscg(d).is_some());
                if in_vscg {
                    raw.retain(|(k, _)| !matches!(k, b"SoCo" | b"GdFl" | b"PtFl"));
                } else if let Some(f) = &sh.fill {
                    fill_rule(&mut raw, &mut regenerated, f, None);
                }
                let (w, h) = (self.canvas.width(), self.canvas.height());
                crate::vector_map::shape_blocks(sh, &mut raw, w, h, self.dpi);
            }
            LayerContent::Text(t) => self.type_blocks(l, t, &mut raw),
            LayerContent::Smart(sm) if sm.smart_filters.iter().any(|f| f.params["__mockupSurface"] == true) => {
                // PSD has no live surface projection. Preserve the rendered pixels as a raster layer.
                raw.retain(|(k, _)| !RASTER_STALE_KEYS.contains(&k));
                self.warnings.push(format!("layer \"{}\": mockup written as pixels because PSD cannot store editable surface projection", l.name));
            }
            LayerContent::Smart(sm) => {
                if sm.svgz_as_vector {
                    raw.push((crate::svg::PSD_VECTOR_SVGZ, crate::svg::PSD_VECTOR_SVGZ_V1.to_vec()));
                }
                if let Some(data) = method {
                    raw.push((crate::smart_map::METHOD_KEY, data.to_vec()));
                }
                if let Some(preview) = self.smart.vector_preview(sm) {
                    raw.push((crate::vector_preview::PSD_KEY, preview.block.clone()));
                }
                let parsed = sm.psd_raw.as_deref().and_then(|d| crate::smart_map::parse_sold(d));
                if sm.psd_raw.is_some() && parsed.is_none() && !self.plld_edited(sm) {
                    // Placed-layer data that isn't `SoLd` (a CS2 `PlLd` record, or one we can't
                    // read) and still says what the layer is: kept verbatim.
                    self.smart.prune_ok = false;
                    set_principal(&mut raw, smart_keys(sm.psd_raw.as_deref().map(Vec::as_slice)), sm.psd_raw.as_ref());
                } else {
                    // An edited CS2 `PlLd`-only layer is written like any other smart object
                    // (`SoLd` and a regenerated `PlLd`), with its current placement (#2465).
                    self.smart_blocks(l, sm, parsed, &mut raw);
                }
            }
            // A pixel layer carries no content-defining blocks: a fill, placed (smart), type or
            // shape-fill block left over from before Rasterize would make a reader (ours or
            // Photoshop's) reopen the layer as that kind and discard the pixels. A shape stroke
            // (`vstk`) beside a vector mask makes a shape too; without one, Photoshop keeps it on
            // pixel layers, so it stays. A vector mask (`vmsk`/`vsms`, `vogk`) stays.
            // Left out before its blocks are built (`emit`).
            LayerContent::Filter(_) => {}
            LayerContent::Raster(_) => {
                let masked = l.vector_mask.is_some();
                raw.retain(|(k, _)| !(RASTER_STALE_KEYS.contains(&k) || adjust_map::ADJUSTMENT_KEYS.contains(&k) || k == b"CgEd" || (k == b"vstk" && masked)));
            }
            // A Frame's stroke (`vstk`), kept byte-identical while it still decodes to the model.
            LayerContent::Group(g) => {
                let pos = raw.iter().position(|(k, _)| k == b"vstk");
                let old = pos.and_then(|i| raw.get(i)).and_then(|(_, d)| crate::vector_map::parse_vstk(d, self.dpi));
                // One we can't decode stays as it was unless the model has a stroke to write.
                let stale = match &old {
                    Some(v) => v.stroke != g.frame_stroke,
                    None => g.frame_stroke.is_some(),
                };
                if stale {
                    let data = crate::vector_map::vstk_bytes(g.frame_stroke.as_ref(), old.is_none_or(|v| v.fill_enabled), self.dpi);
                    match pos.and_then(|i| raw.get_mut(i)) {
                        Some(e) => e.1 = data,
                        None => raw.push((*b"vstk", data)),
                    }
                }
            }
        }
        // Effects reference point: written from the field (in place, keeping block order).
        match l.effects.reference {
            Some((x, y)) => {
                let data: Vec<u8> = x.to_be_bytes().into_iter().chain(y.to_be_bytes()).collect();
                match raw.iter_mut().find(|(k, _)| k == b"fxrp") {
                    Some(e) => e.1 = data,
                    None => raw.push((*b"fxrp", data)),
                }
            }
            None => raw.retain(|(k, _)| k != b"fxrp"),
        }
        // Advanced Blending channel restrictions: written from the field (in place).
        match craft_psd::tagged::channel_restrictions_data(l.excluded_channels) {
            Some(data) => match raw.iter_mut().find(|(k, _)| k == b"brst") {
                Some(e) => e.1 = data,
                None => raw.push((*b"brst", data)),
            },
            None => raw.retain(|(k, _)| k != b"brst"),
        }
        // Advanced Blending: written from the field (in place when the block was imported).
        crate::blocks::put_advanced(&l.advanced, &mut raw);
        if !matches!(l.content, LayerContent::Shape(_)) {
            self.vector_mask_block(l, &mut raw);
        }
        // The document field owns frame state, including an imported frame's removal.
        raw.retain(|(k, _)| k != b"pcFr");
        if let Some(frame) = &l.frame {
            match serde_json::to_vec(frame) {
                Ok(data) => raw.push((*b"pcFr", data)),
                Err(e) => self.warnings.push(format!("frame metadata could not be written: {e}")),
            }
        }
        // A generative layer's prompt and variations: written from the field (#17243), in the
        // format its pixel channels are written in. A block the import couldn't read (a later
        // version's) has no field and stays as it was.
        if let (Some(g), LayerContent::Raster(_)) = (&l.generative, &l.content) {
            raw.retain(|(k, _)| *k != crate::generative_map::PSD_KEY);
            match crate::generative_map::write(g, self.fmt, &self.ctl) {
                Ok(data) => raw.push((crate::generative_map::PSD_KEY, data)),
                // The save checks its interrupt again before it returns a file.
                Err(crate::generative_map::WriteError::Cancelled) => {}
                Err(crate::generative_map::WriteError::Refused(e)) => {
                    self.warnings.push(format!("layer \"{}\": its generative variations were not saved ({e}); it was saved as the pixels it shows", l.name))
                }
            }
        }
        crate::comps_map::artboard_block(&self.guides, l, &mut raw);
        if let Some((comps, last)) = &self.comps {
            // Ids are assigned to every layer before emitting.
            let id = self.layer_ids.get(&l.id).copied().unwrap_or(0);
            let in_document = !self.layer_ids.export_only.contains(&l.id);
            crate::comps_map::set_cmls(&mut raw, crate::comps_map::write_cmls(comps, last.as_ref(), l, id, in_document));
        }
        if self.timeline_deleted {
            crate::timeline_map::strip_layer_timeline(&mut raw);
        }
        self.layer_xmp_block(l, &mut raw);
        regenerated.into_iter().chain(raw).map(|(k, d)| TaggedBlock::new(k, d)).collect()
    }

    /// Writes the layer's XMP packet into its `shmd` block (created when it has none). Import
    /// takes the packet out of `shmd`, so a layer without one keeps the block as it was.
    fn layer_xmp_block(&mut self, l: &Layer, raw: &mut Vec<([u8; 4], Vec<u8>)>) {
        let Some(xmp) = l.xmp.as_deref() else { return };
        let pos = raw.iter().position(|(k, _)| k == b"shmd");
        match craft_psd::metadata::put_layer_xmp(pos.map(|i| raw[i].1.as_slice()), xmp) {
            Ok(data) => match pos {
                Some(i) => raw[i].1 = data,
                None => raw.push((*b"shmd", data)),
            },
            Err(e) => self.warnings.push(format!("layer \"{}\": its XMP metadata was not saved (its metadata block can't be read: {e})", l.name)),
        }
    }

    /// Keeps, regenerates or removes the `vmsk`/`vsms` block of a non-shape layer.
    fn vector_mask_block(&mut self, l: &Layer, raw: &mut Vec<([u8; 4], Vec<u8>)>) {
        let (w, h) = (self.canvas.width(), self.canvas.height());
        let pos = raw.iter().position(|(k, _)| k == b"vsms" || k == b"vmsk");
        match (&l.vector_mask, pos) {
            (None, Some(_)) => raw.retain(|(k, _)| k != b"vsms" && k != b"vmsk"),
            (None, None) => {}
            (Some(vm), Some(i)) if crate::vector_map::vector_mask_block_matches(&raw[i].1, vm, w, h) => {}
            (Some(vm), pos) => {
                let data = crate::vector_map::vector_mask_bytes(vm, w, h);
                match pos {
                    Some(i) => raw[i].1 = data,
                    None => raw.push((*b"vmsk", data)),
                }
            }
        }
    }

    /// Placed-layer blocks (`PlLd` + `SoLd`) of a smart object, its embedded file (`lnk2`) and
    /// filter cache (`FEid`). An imported placed layer that nothing changed is written verbatim;
    /// otherwise the blocks are regenerated (from the imported descriptor where the source is
    /// the same). Without a source that can be embedded the layer is written as pixels.
    fn smart_blocks(&mut self, l: &Layer, sm: &photocraft_doc::SmartObject, template: Option<crate::smart_map::Placed>, raw: &mut Vec<([u8; 4], Vec<u8>)>) {
        use crate::smart_map::{FilterStack, PlacedSpec, filter_fx, plld_bytes, sold_bytes, uuid_from};
        let src = match self.smart_source(sm, template.as_ref()) {
            Ok(s) => s,
            Err(e) => {
                raw.retain(|(k, _)| !matches!(k, b"SoLd" | b"PlLd" | b"SoLE"));
                self.warnings.push(format!("layer \"{}\": smart object written as pixels ({e})", l.name));
                return;
            }
        };
        self.smart.used.insert(src.uuid.clone());
        let stack = FilterStack {
            enabled: sm.filters_enabled,
            filters: sm.smart_filters.clone(),
            mask_enabled: sm.filter_mask.as_ref().is_none_or(|m| m.enabled),
            mask_linked: sm.filter_mask.as_ref().is_some_and(|m| m.linked),
        };
        let same_source = template.as_ref().filter(|t| t.idnt == src.uuid);
        let unchanged = same_source.zip(sm.psd_raw.as_ref()).is_some_and(|(t, data)| self.placed_unchanged(t, data, sm, &stack));
        // Photoshop's placed-layer data does not record the sampler (ours is in [`crate::smart_map::METHOD_KEY`]). An
        // explicit choice (including Bicubic), or a placement drawn anew with the Image Interpolation preference, here
        // or before the file was saved, supersedes the imported cache when we can resample the source. Missing links still need that cache and mask.
        let resample_source = if unchanged && !stack.filters.is_empty() && sm.interpolation.or(sm.drawn_interpolation).is_some() && sm.stack_mode.is_none() {
            self.source_composite(&src.uuid)
        } else {
            None
        };
        // Placed before the imported cache and mask are given up: a placement that fails keeps them.
        let resampled = resample_source.and_then(|(img, bounds)| match place_unfiltered(sm, &img, bounds) {
            Ok(unfiltered) => Some(unfiltered),
            Err(e) => {
                self.warnings.push(format!("layer \"{}\": the smart object was not drawn anew for PSD export, its imported pixels were kept ({e})", l.name));
                None
            }
        });
        let reuse_cache = unchanged && resampled.is_none();
        let placed = match same_source {
            Some(t) if t.placed.is_empty() && unchanged && self.smart.unplaced_owners.get(&sm.contents_id) == Some(&l.id) => String::new(),
            Some(t) if self.smart.placed_owners.get(&t.placed) == Some(&l.id) && self.smart.placed_used.insert(t.placed.clone()) => t.placed.clone(),
            _ => {
                let seed = format!("{}:{}", src.uuid, l.id.0);
                let mut suffix = 0u64;
                loop {
                    let id = uuid_from(if suffix == 0 { seed.clone() } else { format!("{seed}:{suffix}") }.as_bytes());
                    if !self.smart.placed_owners.contains_key(&id) && self.smart.placed_used.insert(id.clone()) {
                        break id;
                    }
                    suffix += 1;
                }
            }
        };
        if let (Some(t), Some(data)) = (same_source, sm.psd_raw.as_ref())
            && t.placed == placed
            && reuse_cache
        {
            let keys: &[&[u8; 4]] = if raw.iter().any(|(k, _)| k == b"SoLd") { &[b"SoLd"] } else { &[b"SoLE", b"SoLd"] };
            match keys.iter().find_map(|k| raw.iter().position(|(rk, _)| rk == *k)) {
                Some(i) => raw[i].1 = data.to_vec(),
                None => raw.push((*b"SoLd", data.to_vec())),
            }
            if !stack.filters.is_empty() {
                self.smart.keep_fx.insert(t.placed.clone());
                if masked(sm) {
                    let fmt = self.fmt;
                    if let Some(u) = self.smart.old_fx.iter().find(|i| i.id == t.placed).and_then(|i| crate::smart_map::unfiltered_from_item(i, fmt)) {
                        self.smart.unfiltered.insert(l.id, u);
                    }
                }
            }
            return;
        }
        let size = same_source.and_then(|t| crate::smart_map::stored_size(&t.descriptor)).unwrap_or(src.size);
        let size = if size.0 > 0.0 && size.1 > 0.0 { size } else { size_from_layer(sm) };
        let mut warnings = Vec::new();
        // Rebuilding the sampled pixels does not edit an unchanged filter stack. Keep its
        // imported descriptor, including parameters the typed filter does not represent.
        let fx = (!stack.filters.is_empty()).then(|| {
            same_source
                .filter(|t| t.stack.as_ref() == Some(&stack))
                .and_then(|t| blocks::get_desc(&t.descriptor, "filterFX"))
                .cloned()
                .unwrap_or_else(|| filter_fx(&stack, &l.name, &mut warnings))
        });
        let spec = PlacedSpec {
            idnt: &src.uuid,
            placed: &placed,
            transform: sm.transform,
            perspective: sm.perspective,
            size,
            dpi: src.dpi,
            warp: sm.warp.as_ref(),
            filter_fx: fx,
        };
        let sold = sold_bytes(same_source.map(|t| &t.descriptor), &spec, &mut warnings);
        let plld = plld_bytes(&spec, &mut warnings);
        warnings.dedup();
        let key = if same_source.is_some() && raw.iter().any(|(k, _)| k == b"SoLE") && !raw.iter().any(|(k, _)| k == b"SoLd") { *b"SoLE" } else { *b"SoLd" };
        raw.retain(|(k, _)| k == &key || !matches!(k, b"SoLd" | b"SoLE"));
        upsert(raw, b"PlLd", plld, Some(&key));
        upsert(raw, &key, sold, None);
        if !stack.filters.is_empty() {
            let bounds = sm.cache.as_ref().map_or(self.canvas, |c| c.content_bounds().union(&self.canvas));
            // Shared placements receive distinct IDs, but an unchanged cache needs no source
            // pixels to be decoded or rendered again (the linked source may be missing).
            let preserved = same_source.filter(|_| reuse_cache).and_then(|t| self.smart.old_fx.iter().find(|i| i.id == t.placed)).cloned();
            let item = if let Some(mut item) = preserved {
                item.id = placed.clone();
                if masked(sm)
                    && let Some(u) = crate::smart_map::unfiltered_from_item(&item, self.fmt)
                {
                    self.smart.unfiltered.insert(l.id, u);
                }
                Some(item)
            } else {
                let unfiltered = match (sm.stack_mode, resampled) {
                    (None, Some(unfiltered)) => Some(Ok(unfiltered)),
                    (None, None) => self.source_composite(&src.uuid).map(|(img, bounds)| place_unfiltered(sm, &img, bounds)),
                    _ => None,
                };
                match unfiltered {
                    Some(Ok(unfiltered)) => {
                        let item = crate::smart_map::feid_item(&placed, &unfiltered, sm.filter_mask.as_ref(), bounds, self.fmt);
                        if item.is_some() && masked(sm) {
                            let u = if unfiltered.format() == self.fmt { unfiltered } else { unfiltered.convert(self.fmt) };
                            self.smart.unfiltered.insert(l.id, u);
                        }
                        item
                    }
                    Some(Err(e)) => {
                        warnings.push(format!("smart filter mask was not re-rendered for PSD export ({e})"));
                        None
                    }
                    None => None,
                }
            };
            match item {
                Some(i) => self.smart.new_fx.push(i),
                // Without the unfiltered pixels Photoshop re-renders from the source itself; only
                // the filter mask has nowhere to go. An all-white mask with no tiles loses
                // nothing: the reader makes it again from the stack's switches (enabled and
                // unlinked, it reads as no mask, as a stored white one does).
                None if sm.filter_mask.as_ref().is_some_and(|m| m.surface.tile_count() != 0 || m.surface.default_pixel().first() != Some(&1.0)) => {
                    self.warnings.push(format!("layer \"{}\": the smart filter mask was not written to PSD", l.name));
                }
                None => {}
            }
        }
        self.warnings.extend(warnings.into_iter().map(|w| if w.starts_with("layer ") { w } else { format!("layer \"{}\": {w}", l.name) }));
    }

    /// Whether a CS2 placed layer (`PlLd` with no `SoLd`, #2465) no longer matches its record:
    /// moved, transformed, warped, filtered or given other contents. `false` for a record that
    /// can't be read (or whose warp can't), or whose file isn't embedded: its contents were never
    /// available, so it is kept.
    fn plld_edited(&self, sm: &photocraft_doc::SmartObject) -> bool {
        let Some(data) = sm.psd_raw.as_deref() else { return false };
        let Some((id, corners)) = blocks::parse_plld(data) else { return false };
        // Without its embedded file the contents were never available: keep the record as it
        // is, rather than resolve the id (bytes from the file) as a path on disk.
        if !self.smart.known.contains(&id) {
            return false;
        }
        let warp = match blocks::parse_plld_warp(data) {
            blocks::PlldWarp::Unreadable => return false,
            blocks::PlldWarp::None => None,
            blocks::PlldWarp::Warp(w) => Some(w),
        };
        if sm.source != (photocraft_doc::SmartSource::Linked { path: id.clone() })
            || sm.warp != warp
            || !sm.smart_filters.is_empty()
            || sm.filter_mask.is_some()
        {
            return true;
        }
        // Placed as the importer places it (the same source size, from the same file, and the
        // same frame: a custom warp's control-point box, #3677).
        let size = crate::linked::source_size_in_blocks(self.smart.globals.iter().map(|(_, k, d)| (k, d.as_slice())), &id, &photocraft_raster::Interrupt::NONE);
        blocks::plld_transform(&corners, size, warp.as_ref()) != (sm.transform, sm.perspective)
    }

    /// Whether an imported placed layer still says what the smart object is: transform, warp,
    /// filter stack and filter mask as stored.
    fn placed_unchanged(&self, t: &crate::smart_map::Placed, data: &[u8], sm: &photocraft_doc::SmartObject, stack: &crate::smart_map::FilterStack) -> bool {
        if t.transform != sm.transform
            || blocks::parse_smart_perspective(b"SoLd", data) != sm.perspective
            || blocks::parse_placed_warp(b"SoLd", data) != sm.warp
            || t.stack.clone().unwrap_or_default() != *stack
        {
            return false;
        }
        if stack.filters.is_empty() {
            return true;
        }
        let old = self.smart.old_fx.iter().find(|i| i.id == t.placed);
        // A missing mask skips mask decoding, but the cached colour planes still have a depth.
        if old.is_some_and(|item| item.depth != u32::from(crate::pixels::psd_depth(self.fmt.sample))) {
            return false;
        }
        match crate::smart_map::mask_from_item_preserving_switches(old, self.mask_fmt.sample, stack) {
            Ok(mask) => mask == sm.filter_mask,
            Err(_) => false,
        }
    }

    /// The `lnk2` file a smart object's source is written as: a preserved embedded file, or a new
    /// one (a `.pcraft` source becomes a PSB of the nested document; image files are embedded as
    /// they are; a linked file is read and embedded).
    fn smart_source(&mut self, sm: &photocraft_doc::SmartObject, template: Option<&crate::smart_map::Placed>) -> Result<Source, String> {
        use photocraft_doc::SmartSource;
        let preview = self.smart.vector_preview(sm).and_then(|preview| Some((preview.document.clone(), preview.frame?)));
        let mut source = match &sm.source {
            // A file of the imported document, or one its placed-layer data names (a missing
            // link stays a smart object, as in Photoshop).
            SmartSource::Linked { path } if self.smart.known.contains(path) || template.is_some_and(|t| t.idnt == *path) => {
                let stored = template.filter(|t| t.idnt == *path).and_then(|t| crate::smart_map::stored_size(&t.descriptor));
                let geometry = stored.map(|size| (size, f64::from(self.dpi))).or_else(|| {
                    let meta = photocraft_doc::Metadata { psd_global_blocks: self.smart.globals.clone(), ..Default::default() };
                    // Once per source: every smart object that shares it would otherwise import it again.
                    if let Some(known) = self.smart.geometry.get(path) {
                        return *known;
                    }
                    let f = crate::linked::find_linked_file(&meta, path)?;
                    let found = crate::linked::source_geometry(&f.file_name, &f.bytes, &self.ctl).ok();
                    if !self.ctl.cancelled() {
                        self.smart.geometry.insert(path.clone(), found);
                    }
                    found
                });
                let (size, dpi) = geometry.unwrap_or((size_from_layer(sm), f64::from(self.dpi)));
                let original = self.smart.linked_contents.entry(path.clone()).or_insert(sm.contents_id);
                // An absent Idnt is not a shared-source identity; import treats each as fresh.
                let uuid = if path.is_empty() || *original == sm.contents_id {
                    path.clone()
                } else {
                    let uuid = contents_uuid(sm.contents_id, path.as_bytes());
                    let key = (path.clone(), sm.contents_id);
                    if !self.smart.linked_copies.contains_key(&key) {
                        let copy = self
                            .smart
                            .globals
                            .iter()
                            .find_map(|(sig, k, data)| {
                                LINK_KEYS
                                    .contains(&k)
                                    .then(|| {
                                        crate::linked::copy_item_within(data, path, &uuid, |bytes| {
                                            use std::sync::atomic::Ordering::Relaxed;
                                            self.nested
                                                .copied
                                                .try_update(Relaxed, Relaxed, |n| n.checked_add(bytes).filter(|&sum| sum <= LINKED_COPY_BUDGET))
                                                .is_ok()
                                        })
                                    })
                                    .flatten()
                                    .map(|copy| copy.map(|data| (*sig, *k, std::sync::Arc::new(data))))
                            })
                            .ok_or_else(|| format!("the linked source {path} has no readable record to copy independently"))?
                            .ok_or_else(|| format!("the linked source {path} is shared by more smart objects than a save can copy it for"))?;
                        self.smart.linked_copies.insert(key, copy);
                    }
                    uuid
                };
                Ok(Source { uuid, size, dpi })
            }
            SmartSource::Linked { path } => {
                #[cfg(not(target_arch = "wasm32"))]
                {
                    if !self.read_linked_files {
                        return Err(format!("the linked file {path} is not read for this export"));
                    }
                    let file = crate::doc_path::resolve(path, self.document.as_deref()).map_err(|e| format!("the linked file {path} is not opened: {e}"))?;
                    let file = inside_document_folder(&file, self.document.as_deref()).map_err(|e| format!("the linked file {path} is not embedded: {e}"))?;
                    // Regular files only, in bounded reads: a link to a FIFO would block the save
                    // and one to a device such as `/dev/zero` would never end (#8601).
                    let bytes = photocraft_format::read_file(&file).map_err(|e| format!("the linked file {path} can't be read: {e}"))?;
                    let name = path.rsplit(['/', '\\']).next().unwrap_or(path).to_string();
                    let source = self.embed(sm.contents_id, &name, &bytes, true)?;
                    self.warnings.push(format!("the linked smart object {name} was embedded (PSD export keeps no external links)"));
                    Ok(source)
                }
                #[cfg(target_arch = "wasm32")]
                Err(format!("the linked file {path} can't be read here"))
            }
            SmartSource::Embedded { file_name, bytes } => {
                let identity = std::sync::Arc::as_ptr(bytes).addr();
                let hash = self.smart.embedded_hashes.entry(identity).or_insert_with(|| (bytes.clone(), embed_source_hash(bytes))).1;
                self.embed_hashed(sm.contents_id, file_name, bytes, false, hash)
            }
        }?;
        if let Some((preview, frame)) = preview {
            source.size = frame;
            self.smart.docs.insert(source.uuid.clone(), preview);
        }
        Ok(source)
    }

    /// The composite of the source `uuid` (an embedded file of this export or of the imported
    /// document) in the document's pixel format, its top-left at the origin; decoded once.
    fn source_composite(&mut self, uuid: &str) -> Option<(std::sync::Arc<Surface>, photocraft_geom::Rect)> {
        if let Some(c) = self.smart.composites.get(uuid) {
            return c.clone();
        }
        let doc = match self.smart.docs.get(uuid) {
            Some(d) => Some(d.clone()),
            None => {
                let file = self.smart.add.iter().find(|f| f.uuid == uuid).cloned().or_else(|| {
                    let meta = photocraft_doc::Metadata {
                        psd_global_blocks: self.smart.globals.iter().chain(self.smart.linked_copies.values()).cloned().collect(),
                        ..Default::default()
                    };
                    crate::linked::find_linked_file(&meta, uuid)
                });
                file.and_then(|f| crate::import_contents(&f.file_name, &f.bytes, &photocraft_raster::Interrupt::NONE).ok()).map(|r| r.document)
            }
        };
        let c = doc.map(|d| {
            let mut s = Surface::new(self.fmt);
            let fmt = self.fmt;
            let _ = photocraft_compose::render_bands(&d, d.bounds(), 0, |band| -> Result<(), ()> {
                let mut vals = Vec::with_capacity(band.px.len() * fmt.channels());
                let mut v = [0.0f32; 5];
                for p in &band.px {
                    let n = photocraft_raster::from_rgba_into(&fmt, *p, &mut v);
                    vals.extend_from_slice(&v[..n]);
                }
                s.write_region(band.rect, &vals);
                Ok(())
            });
            s.prune();
            (std::sync::Arc::new(s), d.bounds())
        });
        self.smart.composites.insert(uuid.to_string(), c.clone());
        c
    }

    /// Adds `bytes` as an embedded file (converted to PSB when it is a `.pcraft` bundle), once
    /// per contents identity and bytes. Equal bytes in independent objects stay independent.
    /// `linked`: the bytes were read from a path the document names, so only a file PhotoCraft
    /// can open is embedded (a link to a text or settings file is written as pixels instead).
    #[cfg(not(target_arch = "wasm32"))]
    fn embed(&mut self, contents_id: SmartContentsId, file_name: &str, bytes: &[u8], linked: bool) -> Result<Source, String> {
        self.embed_hashed(contents_id, file_name, bytes, linked, embed_source_hash(bytes))
    }

    /// Reuse conversion only for the same contents identity, actual-byte digest and linked-file policy.
    fn embed_hashed(&mut self, contents_id: SmartContentsId, file_name: &str, bytes: &[u8], linked: bool, hash: [u8; 32]) -> Result<Source, String> {
        let key = (contents_id, hash, linked, file_name.to_owned());
        if let Some(r) = self.smart.converted.get(&key) {
            return r.clone();
        }
        let r = self.convert_source(contents_id, file_name, bytes, linked, hash);
        self.smart.converted.insert(key, r.clone());
        r
    }

    fn convert_source(&mut self, contents_id: SmartContentsId, file_name: &str, bytes: &[u8], linked: bool, hash: [u8; 32]) -> Result<Source, String> {
        let (name, data, size, dpi, nested) = if photocraft_format::is_pcraft(bytes) {
            if self.smart.depth >= MAX_NESTING {
                return Err(format!("smart objects nest more than {MAX_NESTING} deep"));
            }
            // A document that contains itself, or a tree of them, is not converted over and over.
            if self.nested.ancestors.contains(&hash) {
                return Err("it contains itself".to_string());
            }
            let charge = (bytes.len() as u64).max(NESTED_MIN_CHARGE);
            if self.nested.spent.fetch_add(charge, std::sync::atomic::Ordering::Relaxed).saturating_add(charge) > NESTED_BUDGET {
                return Err("the embedded documents in it are more than a save converts".to_string());
            }
            let doc = photocraft_format::load_from_bytes(bytes).map_err(|e| format!("its contents can't be read: {e}"))?;
            let mut nested = self.nested.clone();
            nested.ancestors.push(hash);
            let (file, warnings) = document_to_psd_nested(
                &doc,
                &PsdExportOptions { force_psb: true, document_path: self.document.clone(), read_linked_files: self.read_linked_files, ..Default::default() },
                self.smart.depth + 1,
                &Interrupt::cancel_only(&|| self.ctl.cancelled()),
                nested,
            )
            .map_err(|e| format!("its annotations cannot be written: {e}"))?;
            let data = file.to_bytes().map_err(|e| format!("its contents can't be written: {e}"))?;
            let stem = file_name.rsplit_once('.').map_or(file_name, |(a, _)| a);
            self.warnings.extend(warnings.into_iter().map(|w| format!("smart object {stem}: {w}")));
            let size = (f64::from(doc.size.width), f64::from(doc.size.height));
            (format!("{stem}.psb"), data, size, f64::from(doc.resolution_dpi), Some(doc))
        } else {
            // Embedded formats we can't decode (vector PDF/AI…) are kept; their size comes from the
            // layer. A linked file we can't decode is not embedded.
            // Once per distinct source: objects that share bytes would each import them again.
            let input = (hash, file_name.to_owned());
            let geometry = match self.smart.geometry_of_bytes.get(&input) {
                Some(g) => g.clone(),
                None => {
                    let g = crate::linked::source_geometry(file_name, bytes, &self.ctl);
                    if !self.ctl.cancelled() {
                        self.smart.geometry_of_bytes.insert(input, g.clone());
                    }
                    g
                }
            };
            let (size, dpi) = match geometry {
                Ok(geometry) => geometry,
                Err(e) if linked => return Err(format!("the linked file {file_name} is not an image PhotoCraft can open: {e}")),
                Err(_) => ((0.0, 0.0), f64::from(self.dpi)),
            };
            (file_name.to_string(), bytes.to_vec(), size, dpi, None)
        };
        let uuid = contents_uuid(contents_id, &data);
        if let Some(d) = nested {
            self.smart.docs.insert(uuid.clone(), d);
        }
        if !self.smart.known.contains(&uuid) && !self.smart.add.iter().any(|f| f.uuid == uuid) {
            self.smart.add.push(crate::linked::LinkedFile { uuid: uuid.clone(), file_name: name, bytes: data });
        }
        Ok(Source { uuid, size, dpi })
    }

    /// Pixels for a fill layer: Photoshop's cached rendering while valid,
    /// otherwise our own rendering of the fill over the canvas.
    fn fill_pixels(&mut self, l: &Layer, f: &photocraft_doc::Fill) -> Surface {
        if let Some(c) = &l.fill_cache
            && c.fill == *f
        {
            return c.surface.clone();
        }
        // Our own rendering holds the canvas as float pixels, their converted samples and the
        // surface at once: admit that before any of it is allocated. A fill too large for this
        // machine is written without pixels (its fill definition stays, and readers render it),
        // with a warning, rather than exhausting memory.
        let needed = fill_working_bytes(self.canvas, self.fmt);
        if let Err(e) = merged::check_save_memory(needed.min(FILL_RENDER_BUDGET + 1), crate::memory::available()).and_then(|()| {
            if needed > FILL_RENDER_BUDGET { Err(crate::IoError::Unsupported("it is larger than a fill is rendered at".into())) } else { Ok(()) }
        }) {
            self.warnings.push(format!("layer \"{}\": its fill was saved without pixels ({e})", l.name));
            return Surface::new(self.fmt);
        }
        if self.cmyk
            && let Some(s) =
                photocraft_compose::gradient_fill::render_cmyk_fill(f, self.canvas, photocraft_compose::fill_frame(l, self.canvas), self.fmt.sample)
        {
            return s;
        }
        // In the frame the layer's masks give it, like the compositor (masks are stored apart).
        // Readers composite these pixels (ours keeps them as the fill's rendering), so a pattern
        // fill must be rendered from the document's patterns, not left transparent (#1907).
        let buf = photocraft_compose::render_fill_content_in(l, f, self.canvas, &self.patterns, self.pattern_space);
        let mut s = Surface::new(self.fmt);
        let vals: Vec<f32> = buf.px.iter().flat_map(|p| photocraft_raster::from_rgba(&self.fmt, *p)).collect();
        s.write_region(self.canvas, &vals);
        s.prune();
        s
    }

    /// Write the records of `layers` (and their groups' children). `tick` runs after each one:
    /// it reports progress and returns `false` to stop early (a cancelled save, #3389).
    fn emit(&mut self, layers: &[Layer], tick: &mut dyn FnMut() -> bool) {
        // The layers clipped to a filter layer that was left out: saved unclipped, or they would
        // clip to the layer beneath it.
        let mut released = false;
        for l in layers {
            // PSD has no filter layer: a filter there belongs to one Smart Object. The layer is
            // left out and the save says so (#11408, docs/filter-layers.md).
            if matches!(l.content, LayerContent::Filter(_)) {
                self.warnings.push(format!("layer \"{}\": filter layers are not saved in PSD; it was left out", l.name));
                // A filter layer clipped itself leaves the run it sits in as it is: released when
                // that run's base was an omitted filter layer too.
                if !l.clipped {
                    released = true;
                }
                if !tick() {
                    return;
                }
                continue;
            }
            let unclipped;
            let l = if released && l.clipped {
                self.warnings.push(format!("layer \"{}\": it was clipped to a filter layer, which is not saved in PSD; it was saved unclipped", l.name));
                let mut free = l.clone();
                free.clipped = false;
                unclipped = free;
                &unclipped
            } else {
                released = false;
                l
            };
            // Export a frame as ordinary editable groups, a vector clip and a separate border.
            // Photoshop's private native-frame metadata is deliberately not fabricated.
            let expanded;
            let l = if let (Some(frame), Some(children)) = (&l.frame, l.children()) {
                let mut clip = Layer::group("Frame Image", children.to_vec());
                clip.blend = photocraft_color::BlendMode::Normal;
                clip.mask = l.mask.clone();
                clip.vector_mask = l.vector_mask.clone();
                clip.psd_blocks.push((*b"pcFc", std::sync::Arc::new(vec![1])));
                let cid = self.fresh_id();
                self.layer_ids.insert(clip.id, cid);
                self.layer_ids.export_only.insert(clip.id);
                let mut outer = l.clone();
                outer.mask = None;
                outer.vector_mask = None;
                let mut parts = vec![clip];
                if let Some(mut shape) = frame.stroke_shape() {
                    // Readers that composite pixels see the border too, as for any shape layer.
                    shape.cache = Some(photocraft_vector::render_shape(&shape, self.fmt, self.canvas));
                    let mut border = Layer::new("Frame Stroke", LayerContent::Shape(shape));
                    border.psd_blocks.push((*b"pcFs", std::sync::Arc::new(vec![1])));
                    let bid = self.fresh_id();
                    self.layer_ids.insert(border.id, bid);
                    self.layer_ids.export_only.insert(border.id);
                    parts.push(border);
                }
                if let Some(target) = outer.children_mut() {
                    *target = parts;
                }
                // Emit this prepared group directly, retaining its typed frame for content_blocks.
                expanded = outer;
                &expanded
            } else {
                l
            };
            let extra = self.content_blocks(l);
            match &l.content {
                LayerContent::Group(g) => {
                    let id = self.fresh_id();
                    self.records.push(LayerRecord {
                        channels: self.empty_channels(),
                        blending_ranges: BlendingRanges::full(self.cc),
                        name: b"</Layer group>".to_vec(),
                        blocks: vec![
                            TaggedBlock::unicode_name("</Layer group>"),
                            TaggedBlock::layer_id(id),
                            TaggedBlock::section_divider(SectionType::BoundingDivider, None, None),
                        ],
                        ..Default::default()
                    });
                    self.emit(&g.children, tick);
                    let kind = if g.expanded { SectionType::OpenFolder } else { SectionType::ClosedFolder };
                    let lsct = TaggedBlock::section_divider(kind, Some(PsdBlend::from_key(l.blend.psd_key())), None);
                    let r = self.record(l, std::iter::once(lsct).chain(extra).collect(), None);
                    self.records.push(r);
                }
                LayerContent::Raster(s) => {
                    let written = if l.generative.is_some() { self.default_written(s, &l.name) } else { None };
                    let r = self.record(l, extra, Some(written.as_ref().unwrap_or(s)));
                    self.records.push(r);
                }
                LayerContent::Adjustment(_) => {
                    let r = self.record(l, extra, None);
                    self.records.push(r);
                }
                // Left out above.
                LayerContent::Filter(_) => {}
                LayerContent::Fill(f) => {
                    let px = self.fill_pixels(l, f);
                    let r = self.record(l, extra, Some(&px));
                    self.records.push(r);
                }
                LayerContent::Text(t) => {
                    let r = self.record(l, extra, t.cache.as_ref());
                    self.records.push(r);
                }
                LayerContent::Shape(sh) => {
                    let r = self.record(l, extra, sh.cache.as_ref());
                    self.records.push(r);
                }
                LayerContent::Smart(sm) => {
                    // Photoshop's record holds the filtered pixels without the filter mask.
                    let unmixed = match (self.smart.unfiltered.get(&l.id), sm.cache.as_ref(), sm.filter_mask.as_ref()) {
                        (Some(u), Some(c), Some(m)) if masked(sm) => Some(photocraft_compose::filter_mask::unmix(u, c, m)),
                        _ => None,
                    };
                    let r = self.record(l, extra, unmixed.as_ref().or(sm.cache.as_ref()));
                    self.records.push(r);
                }
            }
            if !tick() {
                return;
            }
        }
    }
}

#[cfg(test)]
mod merged_image_flag_tests;
#[cfg(test)]
mod tests;

#[cfg(test)]
pub(crate) use smart::EMBED_HASHED_SOURCE_BYTES;
