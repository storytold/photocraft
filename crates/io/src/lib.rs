//! # photocraft-io
//!
//! Import and export between [`photocraft_doc::Document`] and files:
//!
//! * PSD / PSB (detected by the `8BPS` signature) via `craft-psd`, with
//!   fidelity levels 1–3 (raster layers, masks, blend/opacity/fill,
//!   visibility, names, groups, clipping, adjustment and fill layers).
//!   Every layer keeps its unmodelled tagged blocks in `Layer::psd_blocks`
//!   (vector masks, blending options, original adjustment/fill blocks, text
//!   and smart-object data) and re-export writes them back; text, shape and
//!   smart-object layers also keep their pixels as the cached raster, and fill
//!   layers keep Photoshop's rendering in `Layer::fill_cache`.
//! * Camera raws (DNG, CR2, uncompressed / lossless TIFF-EP raws) via
//!   `photocraft-raw`, developed into a 16-bit ProPhoto RGB "Background"
//!   layer; unsupported raw variants fall back to the embedded JPEG preview.
//! * Layered TIFFs (Photoshop layer data in tags 37724 and 34377) open with their
//!   layers through the PSD path and are written back the same way; see `tiff_layers`.
//! * Paint.NET PDN3 documents open as editable bitmap layers (import only).
//! * OpenRaster (`.ora`) documents open and save with their layers, groups, blend modes,
//!   opacity and visibility; see `ora`.
//! * Krita (`.kra`, `.krz`) documents open with their paint layers, groups and transparency
//!   masks (import only); see `kra`.
//! * GIMP XCF (`.xcf`, `.xcf.gz`) documents open with their layers, groups, masks, blend modes,
//!   channels and selection, read only; see `xcf`.
//! * Affinity documents (`.af`, `.afdesign`, `.afphoto`, `.afpub`) open natively
//!   with no source save path, what isn't imported listed in the warnings; a file
//!   whose native data can't be read opens as its embedded preview; see `affinity`.
//! * Every other format goes through `photocraft-codecs` as a single layer
//!   (depth and Gray/RGB/CMYK model preserved): a locked "Background" when the
//!   image is opaque, a normal "Layer 0" when it has transparency.
//!
//! Exports to PSD render the merged composite with
//! `photocraft_compose::flatten`; flat exports report what is lost.
#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

pub mod abr_map;
mod adjust_map;
pub mod affinity;
pub mod annotations_map;
pub mod asl_map;
pub mod blocks;
pub mod camera_raw_xmp;
mod channel_map;
pub mod comps_map;
pub mod doc_path;
pub mod effects_map;
pub mod export_estimate;
#[cfg(any(unix, windows))]
mod exr_native;
pub mod exr_parts;
mod flat;
mod generative_map;
pub mod gradient_bake;
pub mod guides_map;
mod png_size;
mod png_steps;
pub use gradient_bake::{Method as GradientMethod, bake as bake_gradient, bake_smooth_opacity as bake_gradient_smooth_opacity};
mod duotone_map;
mod kra;
pub mod linked;
pub mod memory;
mod multichannel_map;
mod ora;
mod palette_map;
mod path_symmetry_map;
pub use ora::losses as ora_losses;
mod eps_import;
pub mod pattern_map;
mod pcraft_cache;
pub mod pdf;
#[cfg(all(feature = "pdf-editable", not(target_arch = "wasm32")))]
mod pdf_editable;
pub mod pdf_import;
mod pdf_layers;
mod pdn;
pub use pcraft_cache::PcraftExportCache;
pub mod photoshop_raw;
pub mod pixels;
pub mod psd_budget;
mod psd_export;
mod psd_gate;
mod psd_import;
pub use psd_budget::{DEFAULT_PSD_IMPORT_PIXEL_BYTES, PsdMemoryEstimate, estimate as estimate_psd_memory};
pub mod psd_thumbnail;
pub mod raw;
pub mod renderer;
pub use renderer::{BandRenderer, CpuRenderer, RenderBand, RenderError};
pub mod slices_map;
pub mod smart_map;
pub mod svg;
mod text_import;
pub mod text_styles_map;
pub mod tiff_layers;
mod timeline_map;
pub mod vector_map;
pub mod vector_preview;
mod xcf;

#[cfg(test)]
mod character_styles_no_type_layer_tests;

use craft_psd::{PsdError, PsdFile};
pub use export_estimate::{estimate_export_bytes, estimate_export_bytes_with};
use photocraft_codecs::{CodecError, EncodeOptions};
pub use photocraft_codecs::{DdsCompression, DdsOptions, DpxBits};
use photocraft_doc::{Adjustment, Document, Layer, LayerContent};

pub use adjust_map::ADJUSTMENT_KEYS;
pub use flat::{
    DDS_COMPRESSIONS, DEFAULT_LOSSY_WEBP_QUALITY, FramesImport, apply_file_encoding, dds_compression, document_to_image, document_to_image_with_renderer,
    export_flat, export_flat_with_renderer, export_png_streamed_with_renderer, export_preview_png_with_renderer, file_encoding, import_gif_frames,
    import_tiff_page, import_tiff_page_with_options, import_webp_frames, linear_light_profile, opaque_surface, tga_alpha_channel_to_transparency,
    tga_default_bits,
};
pub use pdf::{PdfOptions, PdfX, PdfXStandard, millimetres_to_points, pdf_page_size, pdf_saves, pdf_x_takes_output, pdf_x_takes_source, pdf_x_trim_box};
pub use png_steps::PngImport;
// How many pages a PDF has, without rendering them: a multi-page PDF dropped on the canvas is placed page by page.
pub use pdf_import::page_count as pdf_page_count;
// Re-exported for the `flat_open_bench` example, which times the tile-building phase of a flat open.
#[doc(hidden)]
pub use flat::image_to_document;
pub use psd_export::{PsdExportOptions, document_to_psd, document_to_psd_with, psd_always_has_merged_image};
pub use psd_import::{psd_to_document, psd_to_document_with};

/// Errors from import/export.
#[derive(Debug, thiserror::Error)]
pub enum IoError {
    /// Paint.NET document decode failure.
    #[error("PDN: {0}")]
    Pdn(String),
    /// Krita document read failure.
    #[error("Krita: {0}")]
    Kra(String),
    /// OpenRaster read failure.
    #[error("OpenRaster: {0}")]
    Ora(String),
    /// A GIMP XCF file that could not be read.
    #[error("XCF: {0}")]
    Xcf(String),
    /// PSD parse/write failure.
    #[error("PSD: {0}")]
    Psd(#[from] PsdError),
    /// The conservative PSD pixel-storage and workspace estimate exceeded its allowance.
    ///
    /// `free_memory` is the free memory measured when it set the limit (see
    /// [`memory::MemoryBudget::measured_free`]); `None` when a caller or attempt allowance, the
    /// platform cap or an unknown capacity set it.
    #[error("PSD import needs an estimated {required} bytes of pixel memory; limit is {limit} bytes{advice}", advice = crate::memory::low_memory_advice(.free_memory))]
    PsdImportBudget { required: u64, limit: u64, free_memory: Option<u64> },
    /// PSD pixel-storage estimate exceeds the automatic soft limit, but is within the hard limit.
    /// Explicit approval is required to proceed.
    #[error(
        "PSD import needs an estimated {required} bytes of pixel memory (soft limit {soft_limit} bytes, hard limit {hard_limit} bytes); explicit approval required"
    )]
    PsdApprovalRequired { required: u64, soft_limit: u64, hard_limit: u64, available_ram: Option<u64> },
    /// The file behind the opened handle is not the one whose memory estimate was approved: it
    /// was replaced, rewritten or resized since it was checked. Nothing was decoded.
    #[error("the file changed since it was checked; approve it again to open the new file")]
    SourceChanged,
    /// A pixel buffer could not be allocated while reading a file: the file may be fine, but
    /// this machine has no memory for it.
    #[error("not enough memory: {0}")]
    OutOfMemory(String),
    /// A file over one of PhotoCraft's size limits; the message names the limit.
    #[error("{0}")]
    OverLimit(String),
    /// Codec failure.
    #[error("codec: {0}")]
    Codec(#[from] CodecError),
    /// The file type could not be determined.
    #[error("unknown file format: {0}")]
    UnknownFormat(String),
    /// The requested conversion is not possible.
    #[error("unsupported: {0}")]
    Unsupported(String),
    /// Native `.pcraft` bundle failure.
    #[error("pcraft: {0}")]
    Pcraft(#[from] photocraft_format::FormatError),
    /// Camera raw decode failure.
    #[error("{0}")]
    Raw(#[from] photocraft_raw::RawError),
    /// An SVG that does not parse (or is too large to rasterise).
    #[error("SVG: {0}")]
    Svg(String),
    /// A PDF that can't be read or rasterised (see [`pdf_import`]).
    #[error("PDF: {0}")]
    Pdf(String),
    /// An interactive file open paused before decoding to ask for page or image choices.
    #[error("PDF import options required")]
    PdfOptionsRequired(Box<pdf_import::PdfSnapshot>),
    /// The file could not be read.
    #[error("{0}")]
    Read(String),
    /// A background import or save was cancelled ([`import_with`], [`export_with`]).
    #[error("cancelled")]
    Cancelled,
    /// A band renderer failed to produce pixels.
    #[error("renderer error: {0}")]
    Render(RenderError),
}

impl From<RenderError> for IoError {
    fn from(e: RenderError) -> Self {
        match e {
            RenderError::Cancelled => IoError::Cancelled,
            RenderError::Sink(io) => *io,
            other => IoError::Render(other),
        }
    }
}

/// Result of [`import`].
#[derive(Debug, Clone)]
pub struct ImportResult {
    /// The imported document.
    pub document: Document,
    /// Human-readable notes about anything approximated or dropped.
    pub warnings: Vec<String>,
    /// Save must not write back to an import-only source, such as Affinity or Paint.NET.
    pub source_read_only: bool,
    /// Only a stand-in picture of the file (an Affinity document whose native data couldn't be
    /// read): Open shows it with its warning; Place and other auxiliary imports refuse it.
    pub preview_only: bool,
}

/// Identity of the file behind an opened handle, read from that handle.
///
/// A one-shot high-memory approval is bound to a file, not to a path: the importer opens the
/// path once, takes this identity from the handle and refuses to decode unless it is the file the
/// estimate was approved for (`import_file_for_open_verified`). The Unix form includes the
/// device, inode, modification time and change time with nanoseconds, so a same-size rewrite
/// cannot hide behind a restored modification timestamp. The identity fails closed when any of
/// these cannot be read (see [`Self::of_handle`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileIdentity {
    /// File length in bytes.
    pub len: u64,
    /// Last modification time.
    pub modified: std::time::SystemTime,
    /// Device holding the file (Unix).
    #[cfg(unix)]
    pub dev: u64,
    /// Inode of the file (Unix).
    #[cfg(unix)]
    pub ino: u64,
    /// Inode change time, seconds since the Unix epoch (Unix).
    #[cfg(unix)]
    pub ctime_secs: i64,
    /// Nanosecond part of [`Self::ctime_secs`] (Unix).
    #[cfg(unix)]
    pub ctime_nanos: i64,
    /// Volume serial number and file index, when available on the Windows handle.
    #[cfg(windows)]
    pub windows_file_id: Option<(u64, u64)>,
}

impl FileIdentity {
    /// Identity of an open file handle.
    ///
    /// Reads the handle's own metadata, never the path, so replacing the path cannot change what
    /// this describes. Required metadata fields must be readable. On Windows the optional file ID
    /// also lets a caller require a physical identity before admitting the file.
    pub fn of_handle(file: &std::fs::File) -> std::io::Result<Self> {
        let metadata = file.metadata()?;
        if !metadata.is_file() {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "not a regular file"));
        }
        #[cfg(windows)]
        {
            let windows_file_id =
                winapi_util::file::information(file).ok().filter(|info| info.file_index() != 0).map(|info| (info.volume_serial_number(), info.file_index()));
            Ok(Self { len: metadata.len(), modified: metadata.modified()?, windows_file_id })
        }
        #[cfg(not(windows))]
        Self::of_metadata(&metadata)
    }

    /// Identity of the file currently at `path`.
    ///
    /// For discovery only (a fingerprint kept while an estimate is made). The decode path must
    /// open the file and compare the identity of that handle, since the path can change between
    /// this call and the open.
    pub fn of_path(path: &std::path::Path) -> std::io::Result<Self> {
        #[cfg(windows)]
        return Self::of_handle(&std::fs::File::open(path)?);
        #[cfg(not(windows))]
        Self::of_metadata(&std::fs::metadata(path)?)
    }

    /// Builds an identity from metadata already read from an open handle or path.
    ///
    /// Unix adds the device, inode and inode-change time so a same-size rewrite with a restored
    /// modification time is still detected. Windows uses the open handle for file IDs.
    #[cfg(not(windows))]
    fn of_metadata(metadata: &std::fs::Metadata) -> std::io::Result<Self> {
        let len = metadata.len();
        let modified = metadata.modified()?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            Ok(Self { len, modified, dev: metadata.dev(), ino: metadata.ino(), ctime_secs: metadata.ctime(), ctime_nanos: metadata.ctime_nsec() })
        }
        #[cfg(not(unix))]
        {
            Ok(Self { len, modified })
        }
    }
}

/// Metadata handle pinned to the physical file an ordinary Windows save wrote.
#[cfg(windows)]
pub struct FilePublication {
    observer: std::fs::File,
    written: FileIdentity,
}

#[cfg(windows)]
impl FilePublication {
    /// Capture the staging file's identity from the writer and retain only an attribute handle.
    /// The writer closes before Windows can carry the old file's metadata through ReplaceFile.
    pub fn observe(staging: &std::path::Path, writer: std::fs::File) -> Option<Self> {
        use std::os::windows::fs::OpenOptionsExt;

        let writing = FileIdentity::of_handle(&writer).ok()?;
        let file_id = writing.windows_file_id?;
        let observer = std::fs::OpenOptions::new().access_mode(0).open(staging).ok()?;
        let before_close = FileIdentity::of_handle(&observer).ok()?;
        if before_close.windows_file_id != Some(file_id) {
            return None;
        }
        drop(writer);
        let written = FileIdentity::of_handle(&observer).ok()?;
        if written.windows_file_id != Some(file_id) || written.len != writing.len {
            return None;
        }
        Some(Self { observer, written })
    }

    /// Verify that the destination names the physical file pinned by the writer. The final
    /// metadata comes from that same handle after Windows finishes the replacement.
    pub fn verify(self, path: &std::path::Path) -> Option<FileIdentity> {
        let published = FileIdentity::of_handle(&self.observer).ok()?;
        if published.windows_file_id != self.written.windows_file_id || published.len != self.written.len {
            return None;
        }
        (FileIdentity::of_path(path).ok()? == published).then_some(published)
    }
}

/// The import note for a file whose horizontal and vertical resolutions (`x`, `y`, in pixels per
/// inch) differ: a document has one resolution, so it keeps the horizontal one and saves it on
/// both axes (#1018). Differences under 0.01 ppi are below what the warning can show.
pub(crate) fn unequal_resolution_warning(x: f64, y: f64) -> Option<String> {
    ((x - y).abs() >= 0.01)
        .then(|| format!("the vertical resolution ({y:.2} ppi) differs from the horizontal ({x:.2} ppi); the document keeps {x:.2} ppi for both"))
}

/// Warnings about a loaded document's layers that render without their stored effect, for
/// sources that carry no import warnings of their own (a crafted `.pcraft`): a Color Lookup
/// whose table can't be applied silently renders as the identity instead (#1763).
pub fn open_warnings(doc: &Document) -> Vec<String> {
    let mut out = Vec::new();
    // Iterative, so no document's nesting can make this recurse.
    let mut stack: Vec<&Layer> = doc.layers.iter().rev().collect();
    while let Some(l) = stack.pop() {
        if let LayerContent::Adjustment(Adjustment::ColorLookup { name: _, size, lut, .. }) = &l.content {
            match lut.as_deref().zip(photocraft_doc::adjust::lut3d_len(*size)) {
                Some((table, len)) if table.len() >= len => {}
                Some((table, len)) => out.push(format!(
                    "layer \"{}\": its Color Lookup table has {} values, but a {size}³ lookup needs {len}; the layer renders without the lookup",
                    l.name,
                    table.len()
                )),
                None => {
                    out.push(format!("layer \"{}\": its Color Lookup has no usable table for a {size}³ lookup; the layer renders without the lookup", l.name))
                }
            }
        }
        if let Some(children) = l.children() {
            stack.extend(children.iter().rev());
        }
    }
    out
}

/// Result of [`export`].
#[derive(Debug, Clone)]
pub struct ExportResult {
    /// Encoded file.
    pub bytes: Vec<u8>,
    /// Human-readable notes about anything approximated or dropped.
    pub warnings: Vec<String>,
}

/// What [`encode_with`] produced: the file's bytes, or for PSD/PSB the file model, which
/// [`Encoded::write_to`] serializes straight into the file, so a save never holds the whole
/// encoded file next to the model (#6607). Either way the bytes are exactly [`export`]'s.
#[derive(Debug, Clone)]
pub enum Encoded {
    /// The encoded file.
    Bytes(Vec<u8>),
    /// A PSD/PSB file, serialized when written.
    Psd(Box<PsdFile>),
}

impl Encoded {
    /// The file's bytes, serializing a PSD/PSB model in memory.
    pub fn into_bytes(self) -> Result<Vec<u8>, IoError> {
        match self {
            Encoded::Bytes(b) => Ok(b),
            Encoded::Psd(file) => Ok(file.to_bytes()?),
        }
    }

    /// [`Self::into_bytes`] without giving up the model.
    pub fn bytes(&self) -> Result<std::borrow::Cow<'_, [u8]>, IoError> {
        match self {
            Encoded::Bytes(b) => Ok(std::borrow::Cow::Borrowed(b)),
            Encoded::Psd(file) => Ok(std::borrow::Cow::Owned(file.to_bytes()?)),
        }
    }

    /// The exact length [`Self::write_to`] writes. Fails, as the write would, for a PSD/PSB
    /// model its writer refuses.
    pub fn encoded_len(&self) -> Result<u64, IoError> {
        match self {
            Encoded::Bytes(b) => Ok(b.len() as u64),
            Encoded::Psd(file) => Ok(file.encoded_len()?),
        }
    }

    /// Writes the file into `w` from its current position (PSD/PSB seeks back to patch lengths).
    /// A PSD/PSB serializer error comes back as `InvalidData`.
    pub fn write_to<W: std::io::Write + std::io::Seek + ?Sized>(&self, w: &mut W) -> std::io::Result<()> {
        match self {
            Encoded::Bytes(b) => w.write_all(b),
            Encoded::Psd(file) => file.write_to(w),
        }
    }
}

/// Result of [`encode_with`].
#[derive(Debug, Clone)]
pub struct EncodedExport {
    /// The file, ready to write.
    pub encoded: Encoded,
    /// Human-readable notes about anything approximated or dropped.
    pub warnings: Vec<String>,
}

impl From<ExportResult> for EncodedExport {
    fn from(r: ExportResult) -> Self {
        EncodedExport { encoded: Encoded::Bytes(r.bytes), warnings: r.warnings }
    }
}

/// Which part of the document's XMP packet and free-form text a flat export embeds.
/// PSD/PSB always keep XMP; `.pcraft` keeps both. Save As and conversions keep the whole packet, as
/// Photoshop's Save As does; Export As starts at `None`, because the packet lists the text of
/// every type layer and one id per placed document (#647).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum XmpEmbed {
    /// Embed the document's whole XMP packet and free-form text.
    #[default]
    All,
    /// Leave the document's own XMP packet and free-form text out, and a PDF's notes. Metadata a
    /// format writes about the file itself, such as a PDF's spot-plate description, is still
    /// written.
    None,
    /// Export As's Copyright and Contact Info: a packet holding only the document's title,
    /// author, copyright notice and copyright URL, an empty usage-terms entry and the document and
    /// instance ids. Keywords, descriptions, layer text and document ancestors are left out, and
    /// so is the free-form text. Flat formats only; the others treat it as [`XmpEmbed::None`].
    Contact,
}

/// Export options.
#[derive(Debug, Clone)]
pub struct ExportOptions {
    /// Codec options for flat formats.
    pub encode: EncodeOptions,
    /// Write PSB even for `.psd` names when the document is small.
    pub force_psb: bool,
    /// TIFF: keep the layers (Photoshop layer data in tag 37724). Off by default, so scripted
    /// and agent saves (CLI, batch, MCP) write a flat TIFF unless they ask for layers; the app's
    /// Save As sets it from its Layers option, which keeps them as Photoshop does. `false` is
    /// Photoshop's "Discard Layers and Save a Copy".
    pub tiff_layers: bool,
    /// TIFF: Photoshop's "Save Transparency" for the composite (the merged image other readers
    /// see; each layer of a layered TIFF keeps its own transparency either way). `Some(true)`
    /// stores the transparency as the first extra sample (unassociated alpha), ahead of any
    /// alpha and spot channels; `Some(false)` composites the image over white and stores no
    /// transparency. `None`, the default, keeps it unless the document has alpha or spot
    /// channels, which are then written as with it off.
    pub tiff_transparency: Option<bool>,
    /// Protect RGB 24-bit Targa alpha and flat TIFF composite transparency during in-place
    /// Batch saves. Other encoder losses retain their existing policies and warnings.
    pub preserve_alpha: bool,
    /// Which part of the document's XMP packet and free-form text a flat export embeds.
    /// PSD/PSB always keep XMP; `.pcraft` keeps both. Everything by default, as Save As does;
    /// Export As offers None.
    pub xmp: XmpEmbed,
    /// Leave EXIF out of a flat raster export. Resolution is kept when the encoder can
    /// store it outside EXIF. Pixel orientation and the ICC profile follow the usual rules.
    pub strip_exif: bool,
    /// Targa: bits per pixel of an RGB file. `None` writes 32 when the document has an alpha
    /// channel or transparency, else 24; Save As asks, starting at [`tga_default_bits`].
    pub tga_bits: Option<TgaBits>,
    /// BMP: bits per pixel of an RGB file. `None` writes 32 when the composite has transparency,
    /// else 24; `Some(24)` composites over white, `Some(32)` adds an opaque alpha to an opaque
    /// image. 16 bits is refused as unsupported: the encoder writes 24 and 32 only.
    pub bmp_bits: Option<BmpBits>,
    /// PSD/PSB: embed the thumbnail image resource (1036), Preferences › File Handling › Image
    /// Previews. On by default, as Photoshop's Always Save.
    pub image_previews: bool,
    /// PSD/PSB: write the real merged image, Preferences › File Handling › Maximize PSD and PSB
    /// File Compatibility (see [`PsdExportOptions::maximize_compatibility`]). On by default, as
    /// Photoshop's Always.
    pub psd_maximize_compatibility: bool,
    /// PSD/PSB: write layer, mask and merged-image channels raw, Preferences › File Handling ›
    /// Disable Compression of PSD and PSB Files. Off by default.
    pub psd_disable_compression: bool,
    /// The path of the document's own file, which linked smart objects that PSD/PSB and layered
    /// TIFF embed are resolved against ([`doc_path::resolve`]).
    pub document_path: Option<std::path::PathBuf>,
    /// Reuse one cache per open document for native saves; other formats ignore it.
    pub pcraft_cache: Option<PcraftExportCache>,
    /// PSD/PSB and layered TIFF: read and embed the files linked smart objects name (see
    /// [`PsdExportOptions::read_linked_files`]). On by default; automation turns it off.
    pub read_linked_files: bool,
    /// PDF: write the document's spot channels as overprinting `/Separation` plates after the
    /// flattened image, and a Multichannel document as its plates alone (FILE-215-17). On by
    /// default; `false` (`"pdfSpotPlates": false`) writes the flattened image only, so an RGB,
    /// Grayscale or CMYK document loses its plates and a Multichannel document, which has no
    /// image to write, is refused.
    pub pdf_spot_plates: bool,
    /// PDF: a plain PDF, or PDF/X for a print shop ([`PdfOptions::x`]), which is always one
    /// flattened page without spot plates or the document's own XMP.
    pub pdf: PdfOptions,
    /// `.pcraft`: request the flattened document at its canvas size as `composite/full.png`
    /// (Preferences › File Handling › Save Full-Size Composite in .pcraft Files). The save may
    /// omit it; check the manifest's `full_composite` member ([`photocraft_format::read_full_composite`]
    /// reads it). Off by default.
    pub pcraft_full_composite: bool,
    /// A document save (File › Save, Save As), not an export or Save a Copy: a document with Content Credentials on gets
    /// [`CONTENT_CREDENTIALS_NOT_ATTACHED`] among the warnings (#16838). Off by default, so exports are unchanged.
    pub document_save: bool,
    /// A flat export of a single layer (Layer › Export As and Quick Export as PNG, #14816): keep
    /// the alpha channel even when every pixel turns out opaque. The document such a caller passes
    /// already stores the area its layer never painted as white with a zero alpha, decided where the
    /// layer is known (#14990: `layer_document` in the engine), not by the exporter. Off by default:
    /// a whole-document export drops the alpha of an opaque composite, which is what File › Export As
    /// keeps doing, and formats without an alpha channel are unaffected.
    pub layer_alpha: bool,
}

impl Default for ExportOptions {
    fn default() -> Self {
        ExportOptions {
            encode: EncodeOptions::default(),
            force_psb: false,
            tiff_layers: false,
            tiff_transparency: None,
            preserve_alpha: false,
            xmp: XmpEmbed::All,
            strip_exif: false,
            tga_bits: None,
            bmp_bits: None,
            image_previews: true,
            psd_maximize_compatibility: true,
            psd_disable_compression: false,
            document_path: None,
            pcraft_cache: None,
            read_linked_files: true,
            pdf_spot_plates: true,
            pdf: PdfOptions::default(),
            pcraft_full_composite: false,
            document_save: false,
            layer_alpha: false,
        }
    }
}

/// Bits per pixel of an RGB Targa (Photoshop's Targa Options › Resolution).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TgaBits {
    /// The colours alone, no alpha.
    Bits24,
    /// The colours and an 8-bit alpha: the document's alpha channel, or its transparency.
    Bits32,
}

impl TgaBits {
    /// `24` or `32` as [`TgaBits`]; any other number is `None`.
    pub fn from_bits(bits: u64) -> Option<Self> {
        match bits {
            24 => Some(TgaBits::Bits24),
            32 => Some(TgaBits::Bits32),
            _ => None,
        }
    }

    /// The bits per pixel.
    pub fn bits(self) -> u8 {
        match self {
            TgaBits::Bits24 => 24,
            TgaBits::Bits32 => 32,
        }
    }
}

/// Bits per pixel of an RGB BMP (the Depth of Artboards to Files' BMP options).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BmpBits {
    /// 5 bits per colour.
    Bits16,
    /// The colours alone, no alpha.
    Bits24,
    /// The colours and an 8-bit alpha.
    Bits32,
}

impl BmpBits {
    /// `16`, `24` or `32` as [`BmpBits`]; any other number is `None`.
    pub fn from_bits(bits: u64) -> Option<Self> {
        match bits {
            16 => Some(BmpBits::Bits16),
            24 => Some(BmpBits::Bits24),
            32 => Some(BmpBits::Bits32),
            _ => None,
        }
    }

    /// The bits per pixel.
    pub fn bits(self) -> u8 {
        match self {
            BmpBits::Bits16 => 16,
            BmpBits::Bits24 => 24,
            BmpBits::Bits32 => 32,
        }
    }
}

/// `true` if `bytes` start with the PSD/PSB signature.
pub fn is_psd(bytes: &[u8]) -> bool {
    craft_psd::head::sniff(bytes)
}

/// PSD/PSB/PSDT by magic, or by a declared Photoshop extension when no other raster
/// signature is present. A PNG/JPEG/TIFF downloaded as `.psd` still opens from its bytes
/// (#5258 review).
#[cfg(test)]
fn is_psd_input(name: &str, bytes: &[u8]) -> bool {
    photocraft_formats::detect(name, bytes) == Some(photocraft_formats::Format::Psd)
}

/// How an import bounds its pixel memory before decoding pixels, for a caller that must fit
/// several imports into one memory budget.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImportPreflight {
    /// PSD/PSB: the import's own layer/mask/merged preflight, lowered by
    /// [`ImportOptions::psd_max_pixel_bytes`].
    Psd,
    /// TIFF: a layered page uses [`ImportOptions::psd_max_pixel_bytes`]; a flat page is decoded
    /// in bands, so the caller bounds its whole canvas from the page's header
    /// ([`photocraft_codecs::tiff_info`]).
    Tiff,
    /// A flat raster decoded into one image, bounded by
    /// [`ImportOptions::flat_max_pixel_bytes`].
    Flat,
    /// Affinity, OpenRaster, Krita, XCF, PDN, SVG, camera raw, PDF and `.pcraft` files: this
    /// build has no header-only estimate of their pixel memory before decoding.
    Unbounded,
}

/// Which [`ImportPreflight`] applies to importing `name` and `bytes`.
///
/// The order matches [`import_stages`]; keep the two in step.
pub fn import_preflight(name: &str, bytes: &[u8]) -> ImportPreflight {
    match photocraft_formats::detect(name, bytes) {
        Some(photocraft_formats::Format::Psd) => ImportPreflight::Psd,
        Some(photocraft_formats::Format::Tiff) => ImportPreflight::Tiff,
        Some(
            photocraft_formats::Format::Pcraft
            | photocraft_formats::Format::Affinity
            | photocraft_formats::Format::Ora
            | photocraft_formats::Format::Kra
            | photocraft_formats::Format::Xcf
            | photocraft_formats::Format::Pdn
            | photocraft_formats::Format::Raw
            | photocraft_formats::Format::Svg
            | photocraft_formats::Format::Svgz
            | photocraft_formats::Format::Pdf
            | photocraft_formats::Format::Eps
            | photocraft_formats::Format::Illustrator,
        ) => ImportPreflight::Unbounded,
        _ if is_pdf_input(name, bytes) => ImportPreflight::Unbounded,
        _ => ImportPreflight::Flat,
    }
}

/// Imports a file. PSD/PSB, Affinity containers, PDFs and camera raws are detected by magic;
/// everything else is decoded with `photocraft-codecs`.
pub fn import(name: &str, bytes: &[u8]) -> Result<ImportResult, IoError> {
    import_with_svg_group_depth(name, bytes, photocraft_doc::MAX_GROUP_DEPTH)
}

/// [`import`] for a background open: checks `ctl` between stages (and per layer for PSD/PSB) and
/// reports progress. A cancelled import fails with [`IoError::Cancelled`].
pub fn import_with(name: &str, bytes: &[u8], ctl: &photocraft_raster::Interrupt) -> Result<ImportResult, IoError> {
    import_with_svg_group_depth_and_interrupt(name, bytes, photocraft_doc::MAX_GROUP_DEPTH, ctl)
}

/// Imports a file with a configurable SVG editability threshold. SVG groups deeper than this are
/// rasterised during conversion; the XML parser safety cap and document nesting limit stay fixed.
pub fn import_with_svg_group_depth(name: &str, bytes: &[u8], max_group_depth: usize) -> Result<ImportResult, IoError> {
    import_with_svg_group_depth_and_interrupt(name, bytes, max_group_depth, &photocraft_raster::Interrupt::NONE)
}

/// [`import_with`] with the SVG editable-group threshold selected by the user.
pub fn import_with_svg_group_depth_and_interrupt(
    name: &str,
    bytes: &[u8],
    max_group_depth: usize,
    ctl: &photocraft_raster::Interrupt,
) -> Result<ImportResult, IoError> {
    import_with_options_and_interrupt(name, bytes, &ImportOptions { max_group_depth, ..Default::default() }, ctl)
}

/// [`import_with`] for a smart object's contents: an SVG keeps one pixel to each unit
/// ([`ImportOptions::svg_unit_pixels`]), the size smart objects measure and render it at, and a PDF page
/// renders at [`ImportOptions::pdf_dpi`] whoever saved it ([`ImportOptions::pdf_own_flat`] is off).
pub(crate) fn import_contents(name: &str, bytes: &[u8], ctl: &photocraft_raster::Interrupt) -> Result<ImportResult, IoError> {
    import_with_options_and_interrupt(name, bytes, &ImportOptions { svg_unit_pixels: true, pdf_own_flat: false, ..Default::default() }, ctl)
}

/// The user's settings that shape an import.
#[derive(Clone, Debug, PartialEq)]
pub struct ImportOptions {
    /// SVG groups nested deeper than this are rasterised.
    pub max_group_depth: usize,
    /// The demosaic method camera raws are developed with.
    pub demosaic: raw::Demosaic,
    /// Keep a developed raw's sensor data for its open-time Camera Raw dialog
    /// ([`raw::preview_decode`]) instead of decoding the file again there.
    pub keep_raw: bool,
    pub camera_matching: Option<std::sync::Arc<raw::CameraMatching>>,
    /// PSD layer/mask/merged pixel allowance, including conversion workspace, and the
    /// equivalent allowance for a layered TIFF's composite and retained decoded image. May
    /// lower the default cap; 0 uses the adaptive budget. Does not cover metadata or
    /// smart-filter caches.
    pub psd_max_pixel_bytes: u64,
    /// Decoded-pixel allowance for a flat raster (the buffer a codec decodes into). May lower
    /// the codec's default cap; 0 uses it. PSD/PSB and layered TIFF use `psd_max_pixel_bytes`.
    pub flat_max_pixel_bytes: u64,
    /// Resolution (dots per inch) PDF pages are rendered at on import; the document keeps it so
    /// the page's print size is preserved. Defaults to 300.
    pub pdf_dpi: f32,
    /// The 1-based, inclusive page range to import; `None` imports every page (up to the cap).
    pub pdf_pages: Option<(u32, u32)>,
    /// Import PDF painted paths and embedded-font text as editable [`photocraft_doc::ShapeLayer`]s
    /// and text layers instead of a page raster (experimental). Images, complex clips/masks,
    /// patterns, non-normal blends and unembedded/Type 3 text make that page fall back to the
    /// raster importer with a warning. Text that uses fonts embedded in the PDF may change font
    /// when edited or reopened, because the document format does not carry the font bytes. Off by
    /// default.
    pub pdf_editable: bool,
    /// Explicit one-shot authorization for imports that exceed the soft budget but fit within the hard budget.
    pub psd_high_memory_approved: bool,
    /// Optional estimate limit for high-memory approval. When set, approval only applies if
    /// the fresh preflight estimate does not exceed this amount.
    pub psd_approved_estimate: Option<u64>,
    /// An SVG opens at this × its drawing's own size (1; File › Open asks, #8910).
    pub svg_scale: f32,
    /// Open a flat image as its pixels are stored, without turning it by its EXIF orientation
    /// (Preferences › File Handling › Ignore Rotation Metadata). JPEG, PNG (an animated one
    /// included) and still WebP open as stored; an animated WebP opened as a document, flat TIFF, JPEG XL,
    /// HEIF, AVIF and camera raws are still turned upright, and a layered TIFF keeps its stored orientation,
    /// as it always did.
    pub ignore_rotation: bool,
    /// Explicit Import PDF page or image choices. Without them, open as artboards or,
    /// for a single scan with no page settings, as the original image.
    pub pdf: Option<pdf_import::PdfOpenOptions>,
    /// An interactive open can pause at Import PDF instead of decoding artboards.
    pub ask_pdf: bool,
    /// Import an SVG with one pixel to each unit of the drawing, also when its page is given in inches or another
    /// physical unit, which otherwise opens at 72 pixels to the inch. A smart object measures its SVG source so,
    /// and placing one keeps that size.
    pub svg_unit_pixels: bool,
    /// Open a one-page flat PDF that PhotoCraft saved at its saved pixel size, resolution and colour mode
    /// instead of rendering the page at [`Self::pdf_dpi`]. Off for a file that becomes the contents of a
    /// smart object or is placed into another document: those measure a PDF by its page at the import
    /// resolution, as for a PDF from any other program. On by default (File › Open, Revert).
    pub pdf_own_flat: bool,
}

impl ImportOptions {
    /// Only a plain open can extract a scan. PhotoCraft's own flat files have a separate reader.
    pub fn opens_pdf_as_image(&self, bytes: &[u8], ctl: &photocraft_raster::Interrupt) -> bool {
        self.pdf.is_none()
            && self.pdf_pages.is_none()
            && !self.pdf_editable
            && self.pdf_dpi == pdf_import::DEFAULT_RESOLUTION
            && pdf_import::opens_as_scan(bytes, ctl)
    }
}

impl Default for ImportOptions {
    /// Uses the standard SVG depth and demosaic defaults, adaptive pixel budgets, and no high-memory approval or PDF override.
    fn default() -> Self {
        ImportOptions {
            max_group_depth: photocraft_doc::MAX_GROUP_DEPTH,
            demosaic: raw::Demosaic::default(),
            keep_raw: false,
            camera_matching: None,
            psd_max_pixel_bytes: 0,
            flat_max_pixel_bytes: 0,
            pdf_dpi: pdf_import::DEFAULT_RESOLUTION,
            pdf_pages: None,
            pdf_editable: false,
            psd_high_memory_approved: false,
            psd_approved_estimate: None,
            svg_scale: 1.0,
            ignore_rotation: false,
            pdf: None,
            ask_pdf: false,
            svg_unit_pixels: false,
            pdf_own_flat: true,
        }
    }
}

/// [`import`] with the user's import settings.
pub fn import_with_options(name: &str, bytes: &[u8], opts: &ImportOptions) -> Result<ImportResult, IoError> {
    import_with_options_and_interrupt(name, bytes, opts, &photocraft_raster::Interrupt::NONE)
}

/// [`import_with_options`] forcing the decoder named by `as_ext` when provided (`File › Open As`).
pub fn import_with_options_as(name: &str, bytes: &[u8], as_ext: Option<&str>, opts: &ImportOptions) -> Result<ImportResult, IoError> {
    import_for_open_with_as(name, bytes, as_ext, opts, &photocraft_raster::Interrupt::NONE).map(|(result, _)| result)
}

/// [`import_with`] with the user's import settings.
pub fn import_with_options_and_interrupt(name: &str, bytes: &[u8], opts: &ImportOptions, ctl: &photocraft_raster::Interrupt) -> Result<ImportResult, IoError> {
    import_for_open_with(name, bytes, opts, ctl).map(|(result, _)| result)
}

/// The ordinary import result plus whether PSD/PSB decoding encountered damaged data.
/// Interactive callers can ask whether to continue before adding the document. This is
/// information, not a save policy: accepting it opens an ordinary, writable document.
/// Non-interactive callers keep using [`import`], which still returns readable content
/// and warnings without requiring confirmation.
///
/// The flag is independent of the wording of `warnings`. An ordinary compatibility
/// warning does not set it. No file is decoded a second time to obtain this information.
pub fn import_for_open(name: &str, bytes: &[u8], opts: &ImportOptions) -> Result<(ImportResult, bool), IoError> {
    import_for_open_with(name, bytes, opts, &photocraft_raster::Interrupt::NONE)
}

/// [`import_for_open`] with cancellation and progress, shared with [`import_with_options_and_interrupt`].
pub fn import_for_open_with(name: &str, bytes: &[u8], opts: &ImportOptions, ctl: &photocraft_raster::Interrupt) -> Result<(ImportResult, bool), IoError> {
    import_for_open_with_as(name, bytes, None, opts, ctl)
}

fn import_for_open_with_as(
    name: &str,
    bytes: &[u8],
    as_ext: Option<&str>,
    opts: &ImportOptions,
    ctl: &photocraft_raster::Interrupt,
) -> Result<(ImportResult, bool), IoError> {
    photocraft_compose::discard_unreadable_pixel_caches();
    let scratch_generation = photocraft_raster::spill::read_error_generation();
    ctl.check().map_err(|_| IoError::Cancelled)?;
    let mut damaged = false;
    let result = import_stages(name, bytes, as_ext, ctl, opts, &mut damaged)?;
    ctl.check().map_err(|_| IoError::Cancelled)?;
    ctl.progress(1.0);
    // The imported document's own tiles, and anything that failed or recovered meanwhile.
    photocraft_raster::spill::check_since(scratch_generation).map_err(IoError::Unsupported)?;
    result.document.scratch_health().map_err(IoError::Unsupported)?;
    Ok((result, damaged))
}

/// Admits a PSD-shaped layer source before any pixel or pattern decoding.
pub(crate) fn admit_psd(
    est: &psd_budget::PsdMemoryEstimate,
    ctl: &photocraft_raster::Interrupt,
    opts: &ImportOptions,
) -> Result<psd_gate::AdmissionGuard, IoError> {
    ctl.check().map_err(|_| IoError::Cancelled)?;
    if psd_gate::is_holding_admission() {
        memory::nested_import_local_bound(est.total_bytes, opts.psd_max_pixel_bytes, opts.psd_approved_estimate)?;
        let guard = psd_gate::acquire_decode_admission(ctl)?;
        psd_gate::consume_attempt_allowance(est.total_bytes)?;
        return Ok(guard);
    }
    // Refuse before waiting, then recheck fresh capacity after acquiring the decode gate.
    let evaluate = || {
        memory::evaluate_psd_admission(
            est.total_bytes,
            est.tile_bytes,
            opts.psd_max_pixel_bytes,
            opts.psd_high_memory_approved,
            opts.psd_approved_estimate,
            memory::MemorySnapshot::current(),
        )
    };
    evaluate()?;
    let guard = psd_gate::acquire_decode_admission(ctl)?;
    let outcome = evaluate()?;
    psd_gate::set_active_attempt_budget(outcome.authorized_total.saturating_sub(est.total_bytes));
    Ok(guard)
}

/// The PSD/PSB part of an import, from a parse that takes [`PsdFile::from_bytes_and_merged_recovering`]'s
/// `want` and `recover`: of the file's bytes, or of the file itself ([`import_file_for_open_with`]).
fn import_psd(
    name: &str,
    ctl: &photocraft_raster::Interrupt,
    damaged: &mut bool,
    opts: &ImportOptions,
    parse: impl FnOnce(&dyn Fn(&PsdFile) -> craft_psd::Result<bool>, &dyn Fn(&PsdFile) -> bool) -> craft_psd::Result<(PsdFile, Option<craft_psd::Result<Vec<u8>>>)>,
) -> Result<ImportResult, IoError> {
    let preflight_error = std::cell::RefCell::new(None);
    let admission_guard: std::cell::RefCell<Option<psd_gate::AdmissionGuard>> = std::cell::RefCell::new(None);
    // A file read while another import holds admission (a file embedded in the one being opened)
    // keeps no merged image (#4089): the copy is optional, and the enclosing import's allowance
    // is left for the pixels it has to read.
    let nested = std::cell::Cell::new(false);

    let parsed = parse(
        &|file| {
            // Only an import that keeps the layer tree is bound by the group nesting cap.
            let depth = if psd_import::can_recover_layers(file) { psd_import::check_group_depth(file) } else { Ok(()) };
            let preflight_check: Result<bool, IoError> = (|| {
                depth?;
                let est = psd_budget::estimate(file)?;

                if psd_gate::in_enclosing_attempt() {
                    // Nested import: it spends the enclosing attempt's remaining allowance and
                    // never resets or re-charges the parent. Cancellation is checked before the
                    // charge, and admission is reentrant here, so a cancelled or refused nested
                    // import leaves the parent's allowance untouched. The caller's explicit
                    // bounds (a lower allowance and a one-shot estimate) still apply before the
                    // parent is charged.
                    nested.set(true);
                    ctl.check().map_err(|_| IoError::Cancelled)?;
                    memory::nested_import_local_bound(est.total_bytes, opts.psd_max_pixel_bytes, opts.psd_approved_estimate)?;
                    let guard = psd_gate::acquire_decode_admission(ctl)?;
                    psd_gate::consume_attempt_allowance(est.total_bytes)?;
                    *admission_guard.borrow_mut() = Some(guard);
                    return Ok(psd_import::merged_needed(file));
                }

                // 1. Initial admission check BEFORE waiting on or acquiring the gate.
                // Invalid or unapproved files fail fast without blocking other decodes or acquiring gate.
                memory::evaluate_psd_admission(
                    est.total_bytes,
                    est.tile_bytes,
                    opts.psd_max_pixel_bytes,
                    opts.psd_high_memory_approved,
                    opts.psd_approved_estimate,
                    memory::MemorySnapshot::current(),
                )?;

                // 2. Cancellation-aware gate acquisition BEFORE any merged or layer pixel decoding/inflation.
                let guard = psd_gate::acquire_decode_admission(ctl)?;

                // 3. Re-evaluate adaptive budget immediately after gate acquisition.
                // If available memory dropped while waiting for gate, this returns Err,
                // guard is dropped (releasing gate immediately), and error is returned before prompting.
                let outcome = memory::evaluate_psd_admission(
                    est.total_bytes,
                    est.tile_bytes,
                    opts.psd_max_pixel_bytes,
                    opts.psd_high_memory_approved,
                    opts.psd_approved_estimate,
                    memory::MemorySnapshot::current(),
                )?;

                // Initialize enclosing attempt allowance for any nested decodes.
                psd_gate::set_active_attempt_budget(outcome.authorized_total.saturating_sub(est.total_bytes));

                // Retain guard across parse and conversion
                *admission_guard.borrow_mut() = Some(guard);
                Ok(psd_import::merged_needed(file))
            })();

            match preflight_check {
                Ok(want_merged) => Ok(want_merged),
                Err(error) => {
                    *preflight_error.borrow_mut() = Some(error);
                    Err(PsdError::LimitExceeded("PSD import preflight refused the file"))
                }
            }
        },
        &psd_import::can_recover_layers,
    );

    if let Some(error) = preflight_error.into_inner() {
        return Err(error);
    }
    let (file, merged) = parsed.map_err(|error| match error {
        PsdError::Read(message) => IoError::Read(message),
        PsdError::OutOfMemory(message) => IoError::OutOfMemory(message.to_string()),
        error => error.into(),
    })?;
    ctl.check().map_err(|_| IoError::Cancelled)?;
    ctl.progress(0.05);

    // Read before the conversion, which moves the global blocks into the document.
    let txt2 = file.global_blocks.iter().find(|b| &b.key == b"Txt2").and_then(|b| photocraft_text::psd::parse_txt2(&b.data));
    // Charged to what this import's allowance has left, while its admission is still held.
    let keep_merged = if nested.get() { None } else { psd_import::merged_to_keep(&file, ctl)? };
    let (mut document, warnings, psd_damaged, fatal_error) = psd_import::psd_to_document_owned(file, ctl, merged).ok_or(IoError::Cancelled)?;
    // Source reads and allocation failures fail the entire open; partial layers are discarded.
    if let Some(e) = fatal_error {
        return Err(e);
    }
    *damaged = psd_damaged;
    document.name = name.to_string();
    text_import::prepare(&mut document, txt2.as_ref(), ctl).map_err(|_| IoError::Cancelled)?;
    // The file's merged image shows its layers as they were read; a file whose layers were not
    // all read shows something the document does not have.
    if let Some(keep) = keep_merged.filter(|_| !psd_damaged) {
        document.metadata.psd_merged = Some(std::sync::Arc::new(keep(&document)));
    }
    Ok(ImportResult { document, warnings, source_read_only: false, preview_only: false })
}

/// [`import_for_open_with`] for the file at `path`. A PSD/PSB is parsed from the open file
/// ([`PsdFile::from_source`]) rather than read whole: its channel data is read layer by layer as
/// it is decoded, so opening it needs memory for the document, not for the document plus the
/// file. A read that fails meanwhile (the file is truncated or rewritten, its drive goes away)
/// fails the open. A single-part flat scanline EXR is decoded one compression block at a time
/// into tiles, so its size is bounded by the tile budget (or the scratch disk), not by a
/// whole-file buffer and a decoded image. Other formats are read whole.
#[cfg(any(unix, windows))]
pub fn import_file_for_open_with(
    name: &str,
    path: &std::path::Path,
    opts: &ImportOptions,
    ctl: &photocraft_raster::Interrupt,
) -> Result<(ImportResult, bool), IoError> {
    let mut identity = None;
    import_file_for_open_verified(name, path, None, opts, ctl, &mut identity)
}

/// [`import_file_for_open_with`] bound to the identity of the file handle it decodes.
///
/// The path is opened exactly once. `identity_out` is set from that handle before any pixel is
/// read; a PSD/PSB is then streamed from the same handle (not read whole), anything else is read
/// from it within `photocraft_format::MAX_OPEN_BYTES`. When `expected` is given, the import
/// refuses with [`IoError::SourceChanged`] unless the opened file is that one. When the parse
/// stops for a high-memory approval, the identity is read again from a duplicate of the same
/// handle: a file rewritten in place while its estimate was checked is refused, so the approval
/// always refers to the bytes that will be decoded.
/// A successful ordinary decode only supplies an identity if the same handle still
/// reports it after decoding.
///
/// A missing or unreadable metadata field fails the open instead of decoding under an identity
/// that cannot be verified.
#[cfg(any(unix, windows))]
pub fn import_file_for_open_verified(
    name: &str,
    path: &std::path::Path,
    expected: Option<&FileIdentity>,
    opts: &ImportOptions,
    ctl: &photocraft_raster::Interrupt,
    identity_out: &mut Option<FileIdentity>,
) -> Result<(ImportResult, bool), IoError> {
    import_verified_with_raw_source(name, path, expected, opts, ctl, identity_out, None)
}

/// Like the verified open, optionally transferring the bytes of a developed RAW to the caller
/// so a later development pass cannot accidentally read a replacement file.
#[cfg(not(target_arch = "wasm32"))]
pub fn import_verified_with_raw_source(
    name: &str,
    path: &std::path::Path,
    expected: Option<&FileIdentity>,
    opts: &ImportOptions,
    ctl: &photocraft_raster::Interrupt,
    identity_out: &mut Option<FileIdentity>,
    raw_source: Option<&mut Option<Vec<u8>>>,
) -> Result<(ImportResult, bool), IoError> {
    import_verified_file(name, path, expected, opts, ctl, FileImportReadback { identity_out, content_digest: None, raw_source })
}

/// Opens the claimed file with the native document decoder. The claim must include the Windows
/// file ID, and the identity is checked on the same handle before and after reading.
#[cfg(windows)]
pub fn import_claimed_native_document(
    name: &str,
    path: &std::path::Path,
    claim: &FileIdentity,
    opts: &ImportOptions,
    ctl: &photocraft_raster::Interrupt,
    content_digest: &mut Option<String>,
) -> Result<(ImportResult, bool), IoError> {
    if claim.windows_file_id.is_none() {
        return Err(IoError::SourceChanged);
    }
    import_verified_file(
        name,
        path,
        Some(claim),
        opts,
        ctl,
        FileImportReadback { identity_out: &mut None, content_digest: Some(content_digest), raw_source: None },
    )
}

/// Open from one file handle and retain its bytes only for a developed RAW. This lets callers
/// apply sensor-stage adjustments without reopening the path or buffering a streamed PSD.
#[cfg(any(unix, windows))]
pub fn import_file_with_raw_source(
    name: &str,
    path: &std::path::Path,
    opts: &ImportOptions,
    ctl: &photocraft_raster::Interrupt,
) -> Result<(ImportResult, Option<Vec<u8>>), IoError> {
    let mut raw_source = None;
    let (imported, _) = import_verified_file(
        name,
        path,
        None,
        opts,
        ctl,
        FileImportReadback { identity_out: &mut None, content_digest: None, raw_source: Some(&mut raw_source) },
    )?;
    Ok((imported, raw_source))
}

#[cfg(any(unix, windows))]
struct FileImportReadback<'a> {
    identity_out: &'a mut Option<FileIdentity>,
    content_digest: Option<&'a mut Option<String>>,
    raw_source: Option<&'a mut Option<Vec<u8>>>,
}

/// Keep the bounded file reader's allocation policy, checking cancellation between reads.
#[cfg(any(unix, windows))]
struct OpenReader<'a, 'b> {
    file: &'a std::fs::File,
    ctl: &'a photocraft_raster::Interrupt<'b>,
}

#[cfg(any(unix, windows))]
impl std::io::Read for OpenReader<'_, '_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.ctl.cancelled() {
            return Err(std::io::Error::other("open cancelled"));
        }
        self.file.read(buf)
    }
}

#[cfg(any(unix, windows))]
fn import_verified_file(
    name: &str,
    path: &std::path::Path,
    expected: Option<&FileIdentity>,
    opts: &ImportOptions,
    ctl: &photocraft_raster::Interrupt,
    readback: FileImportReadback<'_>,
) -> Result<(ImportResult, bool), IoError> {
    let FileImportReadback { identity_out, content_digest, raw_source } = readback;
    let read_failed = |e: std::io::Error| IoError::Read(format!("{}: {e}", path.display()));
    ctl.check().map_err(|_| IoError::Cancelled)?;
    let source = craft_psd::FileSource::open(path).map_err(read_failed)?;
    let identity = FileIdentity::of_handle(source.file()).map_err(read_failed)?;
    *identity_out = Some(identity.clone());
    if expected.is_some_and(|expected| expected != &identity) {
        return Err(IoError::SourceChanged);
    }
    // A duplicate of the same open file (not a fresh path lookup): the approval pause re-reads
    // the identity from it after parsing, and never from a path that may point elsewhere now.
    let watch = source.file().try_clone().map_err(read_failed)?;
    let mut magic = [0u8; 4];
    let psd = content_digest.is_none()
        && !has_extension(name, photocraft_format::EXTENSION)
        && craft_psd::ReadAt::read_at(&source, 0, &mut magic).is_ok()
        && is_psd(&magic);
    let mut result = if let Some(content_digest) = content_digest {
        let bytes = photocraft_format::read::read_all(&mut source.file(), craft_psd::ReadAt::len(&source)).map_err(read_failed)?;
        *content_digest = Some(blake3::hash(&bytes).to_hex().to_string());
        import_for_open_with_as(name, &bytes, Some(photocraft_format::EXTENSION), opts, ctl)
    } else if psd {
        import_source_with_options(name, craft_psd::Source::new(source), ctl, opts)
    } else {
        // Read from the handle that was just identified, not by opening the path again.
        let mut file = source.file();
        // Windows seek_read advances this handle during the format probe.
        // Rewind the same verified handle before reading a non-PSD file.
        std::io::Seek::rewind(&mut file).map_err(read_failed)?;
        // A flat scanline EXR is decoded block by block straight into tiles; other EXR
        // layouts, and EXR headers the band decoder refuses, are read whole below.
        let mut streamed = None;
        let format_name = path.file_name().and_then(|name| name.to_str()).unwrap_or(name);
        if photocraft_formats::detect(format_name, &magic) == Some(photocraft_formats::Format::OpenExr) {
            let before = photocraft_raster::spill::read_error_generation();
            if let Some(mut result) = exr_native::import(&mut file, ctl)? {
                // A rewrite in place while the blocks were read must not become the document.
                if FileIdentity::of_handle(&watch).map_err(read_failed)? != identity {
                    return Err(IoError::Read(format!("{}: the file changed while it was being opened; open it again", path.display())));
                }
                photocraft_raster::spill::check_since(before).map_err(IoError::Read)?;
                ctl.check().map_err(|_| IoError::Cancelled)?;
                result.document.name = name.to_string();
                streamed = Some(result);
            } else {
                std::io::Seek::rewind(&mut file).map_err(read_failed)?;
            }
        }
        match streamed {
            Some(result) => Ok((result, false)),
            None => {
                let read = photocraft_format::read::read_all(&mut OpenReader { file, ctl }, craft_psd::ReadAt::len(&source));
                ctl.check().map_err(|_| IoError::Cancelled)?;
                let bytes = read.map_err(read_failed)?;
                if opts.ask_pdf && opts.pdf.is_none() && imports_as_pdf(name, &bytes) {
                    let bytes = std::sync::Arc::new(bytes);
                    match pdf_import::dialog_snapshot(&bytes, ctl)? {
                        Some(file) => Err(IoError::PdfOptionsRequired(Box::new(file))),
                        None => import_for_open_with(name, &bytes, opts, ctl),
                    }
                } else {
                    let result = import_for_open_with(name, &bytes, opts, ctl);
                    if let Some(raw_source) = raw_source
                        && result.as_ref().is_ok_and(|(imported, _)| imported.warnings.iter().any(|warning| warning.contains(raw::DEVELOPED_NOTE)))
                    {
                        *raw_source = Some(bytes);
                    }
                    result
                }
            }
        }
    };
    // An approval pause must describe a file that still has the identity it was estimated with;
    // an approved resume must have decoded that file, not a rewrite that raced the decode.
    if expected.is_some() || matches!(&result, Err(IoError::PsdApprovalRequired { .. } | IoError::PdfOptionsRequired(_))) {
        let after = FileIdentity::of_handle(&watch).map_err(read_failed)?;
        if after != identity {
            return Err(IoError::SourceChanged);
        }
        *identity_out = Some(after);
    } else if let Ok((imported, _)) = &mut result {
        *identity_out = FileIdentity::of_handle(&watch).ok().filter(|after| after == &identity);
        // A file that changed while it was read may have given its merged image and its layers
        // from different versions, so the kept merged image may not show the document's layers
        // (#4089): keep none, and a save renders it from the layers.
        if identity_out.is_none() {
            imported.document.metadata.psd_merged = None;
        }
    }
    result
}

/// [`import_file_for_open_with`] for a PSD/PSB in any [`craft_psd::ReadAt`] source.
pub fn import_source_for_open_with(name: &str, source: craft_psd::Source, ctl: &photocraft_raster::Interrupt) -> Result<(ImportResult, bool), IoError> {
    import_source_with_options(name, source, ctl, &ImportOptions::default())
}

/// [`import_source_for_open_with`] with custom import options.
pub fn import_source_with_options(
    name: &str,
    source: craft_psd::Source,
    ctl: &photocraft_raster::Interrupt,
    opts: &ImportOptions,
) -> Result<(ImportResult, bool), IoError> {
    ctl.check().map_err(|_| IoError::Cancelled)?;
    let mut damaged = false;
    let r = import_psd(name, ctl, &mut damaged, opts, |want, recover| PsdFile::from_source_and_merged_preflight(source, want, recover))?;
    ctl.check().map_err(|_| IoError::Cancelled)?;
    ctl.progress(1.0);
    Ok((r, damaged))
}

/// [`import_source_with_options`] with an explicit PSD pixel limit, for tests that exercise
/// admission without the default allowance.
#[cfg(test)]
pub(crate) fn import_source_with_limit(
    name: &str,
    source: craft_psd::Source,
    ctl: &photocraft_raster::Interrupt,
    pixel_limit: u64,
) -> Result<(ImportResult, bool), IoError> {
    let opts = ImportOptions { psd_max_pixel_bytes: pixel_limit, ..Default::default() };
    import_source_with_options(name, source, ctl, &opts)
}

/// [`import_file_for_open_with`] without the damage flag.
#[cfg(any(unix, windows))]
pub fn import_file(name: &str, path: &std::path::Path, opts: &ImportOptions, ctl: &photocraft_raster::Interrupt) -> Result<ImportResult, IoError> {
    import_file_for_open_with(name, path, opts, ctl).map(|(result, _)| result)
}

/// The importer a file goes to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Route {
    Pcraft,
    Psd,
    Affinity,
    Ora,
    Kra,
    Xcf,
    GzippedXcf,
    Pdn,
    Raw,
    /// A PDF, through the Import PDF options.
    Pdf,
    Svg,
    /// A `.psd`/`.psb`/`.psdt` with no raster signature.
    NamedPsd,
    /// A flat raster format, through the codecs.
    Flat,
}

/// Which importer takes the file `name` holding `bytes`. The checks run in this order.
pub(crate) fn route(name: &str, bytes: &[u8]) -> Route {
    detected_route(name, bytes, photocraft_formats::detect(name, bytes))
}

fn detected_route(name: &str, bytes: &[u8], format: Option<photocraft_formats::Format>) -> Route {
    match format {
        Some(photocraft_formats::Format::Pcraft) => Route::Pcraft,
        Some(photocraft_formats::Format::Psd) if is_psd(bytes) => Route::Psd,
        Some(photocraft_formats::Format::Psd) => Route::NamedPsd,
        Some(photocraft_formats::Format::Affinity) => Route::Affinity,
        Some(photocraft_formats::Format::Ora) => Route::Ora,
        Some(photocraft_formats::Format::Kra) => Route::Kra,
        Some(photocraft_formats::Format::Xcf) if xcf::is_gzipped_xcf(name, bytes) => Route::GzippedXcf,
        Some(photocraft_formats::Format::Xcf) => Route::Xcf,
        Some(photocraft_formats::Format::Pdn) => Route::Pdn,
        Some(photocraft_formats::Format::Raw) => Route::Raw,
        Some(photocraft_formats::Format::Pdf) => Route::Pdf,
        Some(photocraft_formats::Format::Svg | photocraft_formats::Format::Svgz) => Route::Svg,
        _ if is_pdf_input(name, bytes) => Route::Pdf,
        _ => Route::Flat,
    }
}

fn route_forced(ext: &str) -> Route {
    let ext = ext.trim_start_matches('.').to_ascii_lowercase();
    if ext == photocraft_format::EXTENSION {
        Route::Pcraft
    } else if matches!(ext.as_str(), "psd" | "psb" | "psdt") {
        Route::Psd
    } else if affinity::EXTENSIONS.contains(&ext.as_str()) {
        Route::Affinity
    } else if ext == "ora" {
        Route::Ora
    } else if kra::EXTENSIONS.contains(&ext.as_str()) {
        Route::Kra
    } else if ext == "xcf" {
        Route::Xcf
    } else if matches!(ext.as_str(), "xcf.gz" | "xcfgz") {
        Route::GzippedXcf
    } else if ext == "pdn" {
        Route::Pdn
    } else if ext == "raw" || raw::EXTENSIONS.contains(&ext.as_str()) {
        Route::Raw
    } else if matches!(ext.as_str(), "pdf" | "ai") {
        Route::Pdf
    } else if matches!(ext.as_str(), "svg" | "svgz") {
        Route::Svg
    } else {
        Route::Flat
    }
}

/// Dispatches format-specific importers and propagates a structured PSD damage
/// flag alongside the ordinary best-effort import result.
fn import_stages(
    name: &str,
    bytes: &[u8],
    as_ext: Option<&str>,
    ctl: &photocraft_raster::Interrupt,
    opts: &ImportOptions,
    damaged: &mut bool,
) -> Result<ImportResult, IoError> {
    let selected = if let Some(ext) = as_ext {
        let ext = ext.trim_start_matches('.').to_ascii_lowercase();
        // An `.ai` saved without PDF compatibility is PostScript: it takes the EPS importer.
        if ext == "eps" || (ext == "ai" && !bytes.starts_with(b"%PDF-")) {
            return eps_import::import(name, bytes, opts, ctl);
        }
        route_forced(&ext)
    } else {
        match open_route(name, bytes) {
            Some(route) => route,
            None => return eps_import::import(name, bytes, opts, ctl),
        }
    };
    match selected {
        Route::Pcraft => {
            let mut document = photocraft_format::load_from_bytes(bytes)?;
            // The file's own name, as every other format gives it: a renamed or copied bundle
            // still carries the name it was saved under (#13412).
            if let Some(file) = opened_file_name(name) {
                document.name = file.to_string();
            }
            Ok(ImportResult { warnings: open_warnings(&document), document, source_read_only: false, preview_only: false })
        }
        Route::Psd | Route::NamedPsd => import_psd(name, ctl, damaged, opts, |want, recover| PsdFile::from_bytes_and_merged_preflight(bytes, want, recover)),
        Route::Affinity => affinity::import(name, bytes, ctl),
        Route::Ora => ora::import(name, bytes, ctl),
        Route::Kra => kra::import(name, bytes, ctl),
        Route::Xcf => xcf::import(name, bytes, ctl),
        Route::GzippedXcf => xcf::import(name, &xcf::gunzip(bytes)?, ctl),
        Route::Pdn => pdn::import(name, bytes, ctl),
        Route::Raw => raw::import_raw_matching(name, bytes, opts.demosaic, opts.keep_raw, opts.camera_matching.as_deref()),
        Route::Pdf => {
            // Explicit Import PDF answers always take precedence over both direct image paths.
            let Some(chosen) = opts.pdf.as_ref() else {
                if opts.opens_pdf_as_image(bytes, ctl) {
                    return pdf_import::import_pdf(name, bytes, &pdf_import::PdfOpenOptions::default(), ctl);
                }
                // Rasterised pages stay untitled, so Save can't replace the PDF with them, and
                // are named after the file (`name` may be its path).
                let mut r = pdf_import::import(name, bytes, opts, ctl)?;
                if r.source_read_only {
                    r.document.name = pdf_import::page_name(name, None, 1, 1);
                }
                return Ok(r);
            };
            pdf_import::import_pdf_inner(name, bytes, chosen, ctl, false)
        }
        Route::Svg => svg::import_svg_with_options(name, bytes, opts),
        // A `.tx` texture opens as its first MIP level, read-only.
        Route::Flat if is_tx_texture(name, bytes) => flat::import_tx(name, bytes, opts, ctl),
        Route::Flat => flat::import_flat_with_options(name, bytes, opts, ctl),
    }
}

/// Whether `name`'s `bytes` open as a PDF: a file that starts with `%PDF-`, or one with the marker
/// later in its first kilobyte (after a byte-order mark or a shell line, as the specification
/// allows) that the SVG and raster importers don't take (an SVG may mention `%PDF-1.4` in a
/// comment near its start). A `.pdf` name with no other signature is a PDF too, so a damaged one
/// gets the PDF importer's error. `.ai` files that start with `%PDF-` are PDFs.
pub fn is_pdf_input(name: &str, bytes: &[u8]) -> bool {
    bytes.starts_with(b"%PDF-")
        || ((pdf_import::is_pdf(bytes) || has_extension(name, "pdf")) && !is_svg_input(name, bytes) && photocraft_codecs::detect(bytes).is_none())
}

/// Decode Smart Object contents without silently accepting omitted SVG images.
/// Unlike ordinary Open, these callers cannot present partial SVG contents as a warning.
pub fn import_smart_object_source(name: &str, bytes: &[u8], max_decoded_pixels: u64) -> Result<ImportResult, IoError> {
    match try_import_smart_object_svg(name, bytes, max_decoded_pixels)? {
        Some(imported) => Ok(imported),
        None => import_contents(name, bytes, &photocraft_raster::Interrupt::NONE),
    }
}

/// Strictly decode recognized SVG/SVGZ contents, or return `None` without
/// importing another format. Hosts with stronger generic-source admission can
/// retain their existing fallback (preview-only rejection, typed budgets, etc.).
pub fn try_import_smart_object_svg(name: &str, bytes: &[u8], max_decoded_pixels: u64) -> Result<Option<ImportResult>, IoError> {
    let named_svg = matches!(
        name.rsplit(['/', '\\']).next().and_then(|base| base.rsplit_once('.')).and_then(|(_, ext)| photocraft_formats::from_extension(ext)),
        Some(photocraft_formats::Format::Svg | photocraft_formats::Format::Svgz)
    );
    if craft_svg::sniff::is_svgz(bytes) {
        // Only the explicit .af alias precedes SVGZ sniffing in the shared registry;
        // .afphoto/.afdesign/.afpub are fallback extensions after content detection.
        // Keep that priority and the existing gzip-XCF transport unchanged.
        let explicit_affinity = name.as_bytes().last_chunk::<3>().is_some_and(|suffix| suffix.eq_ignore_ascii_case(b".af"));
        if explicit_affinity || xcf::is_gzipped_xcf(name, bytes) {
            return Ok(None);
        }
        // The gzip header can occur in a non-SVG preamble. A failed speculative
        // probe only owns the error when the filename also selects SVG.
        let sniff_limit = 64 * 1024 * 1024; // Match the shared format registry.
        let limit = if named_svg { svg::MAX_INFLATED_BYTES as usize } else { sniff_limit };
        let decoded = craft_svg::svgz::inflate(bytes, limit).and_then(|plain| {
            let text = craft_svg::svgz::decode(&plain)?;
            // The outer format has already been probed. Inspect the XML root,
            // as ordinary SVGZ recognition does, without probing for other formats.
            Ok((svg::is_svg(text.as_bytes()) || named_svg).then_some(plain))
        });
        return match decoded {
            Ok(Some(plain)) => svg::import_inflated_svgz_bounded_images_strict(name, &plain, max_decoded_pixels).map(Some),
            Err(error) if named_svg => Err(IoError::Svg(error.to_string())),
            Ok(None) | Err(_) => Ok(None),
        };
    }
    if svg::is_svg(bytes) || (named_svg && is_svg_input(name, bytes)) {
        svg::import_svg_bounded_images_strict(name, bytes, max_decoded_pixels).map(Some)
    } else {
        Ok(None)
    }
}

/// Whether importing `name` and `bytes` takes the PDF importer, as [`import_stages`] decides it
/// for a file opened or placed by its name: PDF content, or a `.pdf` with no stronger signature
/// (the PDF reader finds a header that is not at the very start), and an `.ai` that starts with
/// `%PDF-`. A raster or SVG signature wins over a `.pdf` name.
pub fn imports_as_pdf(name: &str, bytes: &[u8]) -> bool {
    (pdf_import::is_pdf(bytes) || has_extension(name, "pdf")) && open_route(name, bytes) == Some(Route::Pdf)
}

/// Normal open, placement and the Import PDF dialog must agree. `None` selects PostScript.
fn open_route(name: &str, bytes: &[u8]) -> Option<Route> {
    match photocraft_formats::detect(name, bytes) {
        Some(photocraft_formats::Format::Illustrator) if bytes.starts_with(b"%PDF-") => Some(Route::Pdf),
        Some(photocraft_formats::Format::Eps | photocraft_formats::Format::Illustrator) => None,
        format => Some(detected_route(name, bytes, format)),
    }
}

/// Extension names can be wrong (for example, an image downloaded as WebP and renamed `.svg`).
/// Valid plain SVG is recognized by its XML content; an otherwise unknown `.svg` is passed to the
/// SVG parser for a useful malformed-file error, and `.svgz` disambiguates gzip streams.
pub fn is_svg_input(name: &str, bytes: &[u8]) -> bool {
    matches!(photocraft_formats::detect(name, bytes), Some(photocraft_formats::Format::Svg | photocraft_formats::Format::Svgz))
}

/// The format [`export`] reads in a file name, path or bare extension, in lower case.
pub fn extension(name_or_ext: &str) -> String {
    name_or_ext.rsplit(['.', '/', '\\']).next().unwrap_or(name_or_ext).to_ascii_lowercase()
}

/// Whether `name` and `bytes` are a `.tx` render texture (a TIFF named `.tx`), which opens
/// read-only (see [`import`]). For open paths that don't get the importer's
/// [`ImportResult::source_read_only`], such as the app's inline and automation opens.
pub fn is_tx_texture(name: &str, bytes: &[u8]) -> bool {
    has_extension(name, "tx") && photocraft_codecs::detect(bytes) == Some(photocraft_codecs::Format::Tiff)
}

fn has_extension(name: &str, expected: &str) -> bool {
    name.rsplit(['/', '\\']).next().and_then(|name| name.rsplit_once('.')).is_some_and(|(base, ext)| !base.is_empty() && ext.eq_ignore_ascii_case(expected))
}

/// The document as it is written to `name` (a file name, path or bare extension): a copy whose
/// name is that file's own, so a `.pcraft` manifest reports the file it lives in — the name the
/// session adopts on the save that wrote it, and the name every other format gives the document
/// when it is opened (#3312). A bare extension ("pcraft") names no file and changes nothing.
pub fn named_for_file<'a>(doc: &'a Document, name: &str) -> std::borrow::Cow<'a, Document> {
    match file_name_of(name) {
        Some(file) if doc.name != file => {
            let mut owned = (*doc).clone();
            owned.name = file.to_string();
            std::borrow::Cow::Owned(owned)
        }
        _ => std::borrow::Cow::Borrowed(doc),
    }
}

/// The file name in `name` (a file name, path or bare extension); `None` for a bare extension.
fn file_name_of(name: &str) -> Option<&str> {
    let file = name.contains(['/', '\\', '.']).then(|| name.rsplit(['/', '\\']).next().unwrap_or(name))?;
    (!file.is_empty()).then_some(file)
}

/// The file name of an opened bundle. Unlike `file_name_of`, a name without any '.' or separator
/// is a file name too (a bundle renamed to `Y`), unless it is the bare extension `pcraft`.
fn opened_file_name(name: &str) -> Option<&str> {
    if name.eq_ignore_ascii_case("pcraft") {
        return None;
    }
    // The platform's own separators: on Unix a backslash is part of a file name.
    std::path::Path::new(name).file_name()?.to_str().filter(|file| !file.is_empty())
}

/// Exports `doc` to the format named by `name_or_ext` (a file name, path or
/// bare extension).
pub fn export(doc: &Document, name_or_ext: &str, opts: &ExportOptions) -> Result<ExportResult, IoError> {
    export_with(doc, name_or_ext, opts, &photocraft_raster::Interrupt::NONE)
}

/// [`export`] for a background save (#3389): reports how far encoding has got through `ctl`
/// (monotonic, `1.0` once the bytes are ready; per layer and per composite band for PSD/PSB and
/// layered TIFF, in coarse steps for the other formats) and checks it between stages. A cancelled
/// export fails with [`IoError::Cancelled`]; otherwise the bytes are exactly [`export`]'s.
pub fn export_with(doc: &Document, name_or_ext: &str, opts: &ExportOptions, ctl: &photocraft_raster::Interrupt) -> Result<ExportResult, IoError> {
    export_with_renderer(doc, name_or_ext, opts, ctl, None)
}

/// [`export_with`] with an optional custom [`BandRenderer`] for flat formats.
pub fn export_with_renderer(
    doc: &Document,
    name_or_ext: &str,
    opts: &ExportOptions,
    ctl: &photocraft_raster::Interrupt,
    renderer: Option<&mut dyn BandRenderer>,
) -> Result<ExportResult, IoError> {
    let r = checked_stages(doc, name_or_ext, opts, ctl, renderer)?;
    let bytes = r.encoded.into_bytes()?;
    ctl.check().map_err(|_| IoError::Cancelled)?;
    ctl.progress(1.0);
    Ok(ExportResult { bytes, warnings: r.warnings })
}

/// [`export_with`] up to the point where the file can be written: PSD/PSB stop at the file model,
/// which [`Encoded::write_to`] serializes into the file as it goes (#6607); every other format is
/// encoded. Every pixel is read from the document (scratch included, and checked as
/// [`export_with`] checks it) before this returns: the model holds the encoded channels, never a
/// reference to the document's tiles. Reports progress up to `1.0` once the result is ready.
pub fn encode_with(doc: &Document, name_or_ext: &str, opts: &ExportOptions, ctl: &photocraft_raster::Interrupt) -> Result<EncodedExport, IoError> {
    let r = checked_stages(doc, name_or_ext, opts, ctl, None)?;
    ctl.check().map_err(|_| IoError::Cancelled)?;
    ctl.progress(1.0);
    Ok(r)
}

/// [`export_stages_with_renderer`] refused when the document's scratch was, or became, unreadable
/// while its pixels were read (previews included): their placeholders must never be saved.
fn checked_stages(
    doc: &Document,
    name_or_ext: &str,
    opts: &ExportOptions,
    ctl: &photocraft_raster::Interrupt,
    renderer: Option<&mut dyn BandRenderer>,
) -> Result<EncodedExport, IoError> {
    ctl.check().map_err(|_| IoError::Cancelled)?;
    photocraft_compose::discard_unreadable_pixel_caches();
    doc.scratch_health().map_err(IoError::Unsupported)?;
    let scratch_generation = photocraft_raster::spill::read_error_generation();
    let mut renderer = renderer;
    // `as_deref_mut` would tie the trait object's lifetime to this function's; the closure shortens it.
    #[allow(clippy::option_as_ref_deref)]
    let mut r = export_stages_with_renderer(doc, name_or_ext, opts, ctl, renderer.as_mut().map(|r| -> &mut dyn BandRenderer { &mut **r }))?;
    if opts.document_save && doc.content_credentials && extension(name_or_ext) != photocraft_format::EXTENSION {
        r.warnings.push(CONTENT_CREDENTIALS_NOT_ATTACHED.to_string());
    }
    if let Err(e) = photocraft_raster::spill::check_since(scratch_generation)
        .map_err(IoError::Unsupported)
        .and_then(|()| doc.scratch_health().map_err(IoError::Unsupported))
    {
        // The provisional result is discarded: queue its renderer notes (fallback reasons, CPU-only
        // formats) back on the renderer so the caller can still report them next to the error.
        if let Some(renderer) = renderer {
            for w in r.warnings.iter().filter(|w| w.starts_with("custom renderer") || w.contains("CPU compositor")) {
                renderer.push_diagnostic(w.clone());
            }
        }
        return Err(e);
    }
    ctl.check().map_err(|_| IoError::Cancelled)?;
    Ok(r)
}

/// The warning of a document save ([`ExportOptions::document_save`]) whose document has Content Credentials on
/// (#16838): PhotoCraft cannot write the C2PA manifest yet (#1050), so the file is written without them and the save
/// says so. A `.pcraft` file keeps the document's flag itself and gets no warning; exports get none either.
pub const CONTENT_CREDENTIALS_NOT_ATTACHED: &str =
    "Content Credentials could not be attached: PhotoCraft cannot write them yet, so the file was saved without them.";

/// Run `f` with an interrupt whose progress `0..=1` fills `lo..=hi` of `ctl`'s (same cancellation).
pub(crate) fn with_span<R>(ctl: &photocraft_raster::Interrupt, lo: f32, hi: f32, f: impl FnOnce(&photocraft_raster::Interrupt) -> R) -> R {
    let cancelled = || ctl.cancelled();
    let progress = |p: f32| ctl.progress(lo + (hi - lo) * p.clamp(0.0, 1.0));
    f(&photocraft_raster::Interrupt::new(&cancelled, &progress))
}

/// Where a .pcraft save's progress stands once its thumbnail, then its 1024 px composite preview,
/// then its full-size composite when [`ExportOptions::pcraft_full_composite`] asks for one, are
/// rendered (the bundle itself is written after them).
const PCRAFT_THUMBNAIL_DONE: f32 = 0.15;
const PCRAFT_PREVIEWS_DONE: f32 = 0.4;
const PCRAFT_FULL_COMPOSITE_DONE: f32 = 0.6;
/// Bounds the optional full-size RGBA8 composite to 256 MiB before PNG and ZIP encoding.
const PCRAFT_FULL_COMPOSITE_PIXELS: u64 = 1 << 26;
/// The share of a PSD/PSB export spent converting the document (layers, then the composite)
/// before its bytes are assembled: about 2.7 s of 3.0 s for a 24 MP, 5-layer RGB/8 document.
const PSD_MODEL_DONE: f32 = 0.9;

/// Prepare the requested output; the caller checks scratch health before and after these stages.
/// Native previews retain compositor RGB samples and embed the profile describing those samples.
fn export_stages_with_renderer(
    doc: &Document,
    name_or_ext: &str,
    opts: &ExportOptions,
    ctl: &photocraft_raster::Interrupt,
    renderer: Option<&mut dyn BandRenderer>,
) -> Result<EncodedExport, IoError> {
    let ext = extension(name_or_ext);
    if opts.strip_exif && (ext == photocraft_format::EXTENSION || matches!(ext.as_str(), "ora" | "pdf" | "psd" | "psb")) {
        return Err(IoError::Unsupported("EXIF removal requires a flat raster output format".into()));
    }
    if ext == "pdn" {
        return Err(IoError::Unsupported("PDN is import-only; save as .pcraft to preserve all layers and blend modes".into()));
    }
    if affinity::EXTENSIONS.contains(&ext.as_str()) {
        return Err(IoError::Unsupported("Affinity export is not implemented; save a new PSD, PNG or .pcraft copy".into()));
    }
    if kra::EXTENSIONS.contains(&ext.as_str()) {
        return Err(IoError::Unsupported("Krita files are import-only; save as .ora to open the layers in Krita, or .pcraft to keep everything".into()));
    }
    if ext == "xcf" {
        return Err(IoError::Unsupported(
            "XCF is GIMP's own format and PhotoCraft only opens it; save as .pcraft to keep the layers, or export a flat image".into(),
        ));
    }
    if ext == "ora" {
        let mut res = ora::export(doc)?;
        if let Some(r) = renderer {
            res.warnings.push("OpenRaster export uses CPU compositor; GPU rendering applies to flat formats".into());
            res.warnings.extend(r.drain_diagnostics());
        }
        return Ok(res.into());
    }
    if ext == "pdf" {
        let xmp = if opts.xmp == XmpEmbed::All { doc.metadata.xmp.as_deref() } else { None };
        let mut res = match &opts.pdf.x {
            Some(x) => {
                let mut res = pdf::pdfx::export(doc, x, ctl)?;
                if !doc.notes.is_empty() {
                    res.warnings.push("notes were not written: a PDF/X file keeps no notes".into());
                }
                res
            }
            None => {
                // Notes carry text, author names and dates: a save that leaves metadata out has none.
                let without_notes = (opts.xmp != XmpEmbed::All && !doc.notes.is_empty()).then(|| {
                    let mut copy = doc.clone();
                    copy.notes.clear();
                    copy
                });
                let mut res = pdf::export_with_icc(without_notes.as_ref().unwrap_or(doc), opts.pdf_spot_plates, xmp, opts.encode.embed_icc, ctl)?;
                if without_notes.is_some() {
                    res.warnings.push("notes were not written: document metadata was left out".into());
                }
                res
            }
        };
        if let Some(r) = renderer {
            res.warnings.push("PDF export uses CPU compositor; GPU rendering applies to flat formats".into());
            res.warnings.extend(r.drain_diagnostics());
        }
        return Ok(res.into());
    }
    if ext == photocraft_format::EXTENSION {
        let source = named_for_file(doc, name_or_ext);
        // Saved without its profile (Save As › ICC Profile unticked): the file holds none, like the other formats.
        // The previews are then tagged with the profile an untagged document's composite gets, so their pixels are
        // converted to it from the profile the file leaves out: a viewer shows the colours the document has.
        // They are still rendered from the document with its profile, which the compositor reads its pixels through
        // (a CMYK document's inks, a gray document's patterns).
        let mut doc = std::borrow::Cow::Borrowed(source.as_ref());
        let mut retag = None;
        if !opts.encode.embed_icc && doc.icc_profile.is_some() {
            let from = psd_thumbnail::composite_profile(source.as_ref());
            doc.to_mut().icc_profile = None;
            retag = Some(PreviewRetag::new(&from, &pcraft_full_composite_icc(doc.as_ref())));
        }
        let retagged = |mut image: photocraft_raster::Rgba8Image| {
            if let Some(retag) = &retag {
                retag.convert(&mut image);
            }
            image
        };
        let thumbnail = Some(retagged(photocraft_compose::thumbnail(source.as_ref(), 256)));
        ctl.check().map_err(|_| IoError::Cancelled)?;
        ctl.progress(PCRAFT_THUMBNAIL_DONE);
        let composite = Some(retagged(photocraft_compose::thumbnail(source.as_ref(), 1024)));
        ctl.check().map_err(|_| IoError::Cancelled)?;
        ctl.progress(PCRAFT_PREVIEWS_DONE);
        let mut full_composite = None;
        if opts.pcraft_full_composite {
            full_composite =
                with_span(ctl, PCRAFT_PREVIEWS_DONE, PCRAFT_FULL_COMPOSITE_DONE, |ctl| pcraft_full_composite_with(source.as_ref(), ctl))?.map(retagged);
            ctl.check().map_err(|_| IoError::Cancelled)?;
            ctl.progress(PCRAFT_FULL_COMPOSITE_DONE);
        }
        let full_composite_icc = full_composite.as_ref().map(|_| pcraft_full_composite_icc(doc.as_ref()));
        let preview_icc = Some(std::sync::Arc::new(pcraft_full_composite_icc(doc.as_ref())));
        let previews = photocraft_format::SaveOptions { thumbnail, composite, preview_icc, full_composite, full_composite_icc };
        let bytes = match &opts.pcraft_cache {
            Some(cache) => cache.encode(doc.as_ref(), &previews)?,
            None => photocraft_format::save_to_bytes(doc.as_ref(), &previews)?,
        };
        let warnings = retag.and_then(PreviewRetag::warning).into_iter().collect();
        return Ok(ExportResult { bytes, warnings }.into());
    }
    if ext == "psd" || ext == "psb" {
        let o = PsdExportOptions {
            force_psb: opts.force_psb || ext == "psb",
            maximize_compatibility: opts.psd_maximize_compatibility,
            uncompressed_channels: opts.psd_disable_compression,
            merged_compression: if opts.psd_disable_compression { craft_psd::Compression::Raw } else { PsdExportOptions::default().merged_compression },
            document_path: opts.document_path.clone(),
            read_linked_files: opts.read_linked_files,
            stage_on_scratch_from: Some(psd_export::STAGE_DOCUMENTS_FROM),
            embed_icc: opts.encode.embed_icc,
            ..Default::default()
        };
        // The preview is rendered first, while only the document is in memory: its full-size
        // render would otherwise come on top of the finished file model (#6607).
        let preview = opts.image_previews.then(|| psd_thumbnail::resource(doc));
        let (mut file, mut warnings) = with_span(ctl, 0.0, PSD_MODEL_DONE, |ctl| psd_export::document_to_psd_interruptible(doc, &o, ctl))?;
        // A cancelled conversion stops early with an incomplete model: never write it.
        ctl.check().map_err(|_| IoError::Cancelled)?;
        if !doc.metadata.text.is_empty() {
            warnings.push("free-form text metadata is not supported by PSD/PSB; it will be dropped".into());
        }
        warnings.extend(tiff_layers::strip_foreign_order_blocks(&mut file));
        if let Some(preview) = preview {
            match preview {
                // Beside the other resources Photoshop writes ahead of the version info.
                Ok(r) => {
                    let at = file.resources.iter().position(|r| r.id == craft_psd::resources::ids::VERSION_INFO).unwrap_or(file.resources.len());
                    file.resources.insert(at, r);
                }
                Err(e) => warnings.push(format!("image preview not saved: {e}")),
            }
        }
        // Never write a header the reader would refuse (e.g. a zero-sized canvas).
        file.header.validate()?;
        if let Some(warning) = psd_reopen_memory_warning(&file) {
            warnings.push(warning);
        }
        if let Some(r) = renderer {
            warnings.push("PSD/PSB layered export uses CPU compositor; GPU rendering applies to flat formats".into());
            warnings.extend(r.drain_diagnostics());
        }
        return Ok(EncodedExport { encoded: Encoded::Psd(Box::new(file)), warnings });
    }
    let format = photocraft_formats::from_extension(&ext)
        .and_then(photocraft_formats::Format::raster_codec)
        .ok_or_else(|| IoError::UnknownFormat(name_or_ext.to_string()))?;
    if format == photocraft_codecs::Format::Tiff && opts.tiff_layers && tiff_layers::would_write_layers(doc) {
        if opts.strip_exif {
            return Err(IoError::Unsupported("EXIF removal requires a flat TIFF output; turn off layers".into()));
        }
        let mut res = tiff_layers::export_layered(doc, opts, ctl)?;
        if let Some(r) = renderer {
            res.warnings.push("TIFF layered export uses CPU compositor; GPU rendering applies to flat formats".into());
            res.warnings.extend(r.drain_diagnostics());
        }
        return Ok(res.into());
    }
    flat::export_flat_with_renderer(doc, format, opts, ctl, renderer).map(EncodedExport::from)
}

/// The colour conversion of a `.pcraft` file's previews when the file is saved without the document's profile
/// (#26063): from the profile the document's composite is in to the one the previews are tagged with.
struct PreviewRetag {
    /// `None` when both profiles hold the same colours: the pixels stay as they are.
    transform: Option<craft_cms::Transform>,
    /// Why the pixels could not be converted, if they could not.
    refused: std::cell::RefCell<Option<String>>,
}

impl PreviewRetag {
    fn new(from: &craft_cms::Profile, tagged: &[u8]) -> Self {
        let transform = craft_cms::Profile::parse(tagged).map_err(|e| e.to_string()).and_then(|to| {
            if from.same_colors(&to) {
                return Ok(None);
            }
            craft_cms::Transform::new(from, &to, craft_cms::Intent::RelativeColorimetric, true).map(Some).map_err(|e| e.to_string())
        });
        match transform {
            Ok(transform) => Self { transform, refused: None.into() },
            Err(e) => Self { transform: None, refused: Some(e).into() },
        }
    }

    /// Converts `image`'s straight-alpha pixels in place, a block at a time so a full-size composite is not held twice.
    fn convert(&self, image: &mut photocraft_raster::Rgba8Image) {
        const BLOCK: usize = 4 << 16;
        let Some(transform) = &self.transform else { return };
        let mut source = Vec::with_capacity(BLOCK.min(image.pixels.len()));
        for block in image.pixels.chunks_mut(BLOCK) {
            source.clear();
            source.extend_from_slice(block);
            if let Err(e) = transform.convert_u8(&source, 4, block, 4, true) {
                *self.refused.borrow_mut() = Some(e.to_string());
                return;
            }
        }
    }

    /// The save's warning when the previews kept the document's colour values under the other profile's tag.
    fn warning(self) -> Option<String> {
        self.refused
            .into_inner()
            .map(|e| format!("the file's previews could not be converted for a save without the profile, so their colours are approximate: {e}"))
    }
}

/// Warns when the saved PSD/PSB's preflight pixel memory estimate exceeds PhotoCraft's import
/// admission budget on this machine (#11697), so a caller is told before a later reopen asks for
/// high-memory approval or refuses the file.
fn psd_reopen_memory_warning(file: &craft_psd::PsdFile) -> Option<String> {
    let kind = if file.written_version().is_psb() { "PSB" } else { "PSD" };
    let Ok(est) = psd_budget::estimate_reopen(file) else {
        return Some(format!("reopening this {kind} may exceed PhotoCraft's pixel memory limit"));
    };
    let budget = memory::resolve_budget_with_scratch(memory::MemorySnapshot::current(), None, est.tile_bytes.min(est.total_bytes));
    match budget.decide(est.total_bytes) {
        memory::BudgetDecision::Automatic => None,
        memory::BudgetDecision::RequiresApproval => Some(format!(
            "reopening this {kind} needs an estimated {} of pixel memory, over PhotoCraft's {} automatic limit (reopening will require high-memory approval)",
            memory::size_text(est.total_bytes),
            memory::size_text(budget.soft_limit),
        )),
        memory::BudgetDecision::Refused => Some(format!(
            "reopening this {kind} needs an estimated {} of pixel memory, over PhotoCraft's {} import limit on this machine",
            memory::size_text(est.total_bytes),
            memory::size_text(budget.hard_limit),
        )),
    }
}

/// The flattened document at its canvas size, in 8-bit RGBA like a `.pcraft` file's two previews,
/// for the bundle's `composite/full.png`. `None` for a canvas past
/// 2^26 pixels, or when its pixels cannot be allocated.
pub fn pcraft_full_composite(doc: &Document) -> Option<photocraft_raster::Rgba8Image> {
    pcraft_full_composite_with(doc, &photocraft_raster::Interrupt::NONE).ok().flatten()
}

/// The ICC profile of the compositor's RGB pixels, including [`pcraft_full_composite`] and
/// native reduced previews: an RGB document's own profile as stored,
/// a gray document's gray profile as RGB, and sRGB for CMYK, Lab and documents without a usable
/// profile ([`psd_thumbnail::composite_profile`]).
///
/// A gray document's RGB view gets an invertible colorant matrix ([`neutral_rgb_matrix`]), so
/// viewers that invert the matrix accept the profile; `(v, v, v)` keeps the color of gray `v`.
pub fn pcraft_full_composite_icc(doc: &Document) -> Vec<u8> {
    let own = doc.icc_profile.as_ref().filter(|bytes| {
        doc.mode == photocraft_color::ColorMode::Rgb && craft_cms::Profile::parse(bytes).is_ok_and(|p| p.color_space == craft_cms::ColorSpace::Rgb)
    });
    match own {
        Some(bytes) => bytes.to_vec(),
        None => {
            let mut profile = psd_thumbnail::composite_profile(doc);
            if profile.matrix.is_some_and(|m| craft_cms::math::invert(&m).is_none()) {
                profile.matrix = Some(neutral_rgb_matrix());
            }
            profile.to_bytes().to_vec()
        }
    }
}

/// The built-in sRGB colorant matrix with each row scaled to sum to the PCS white (D50), so
/// `(v, v, v)` maps to `v` times the white, as the gray-as-RGB matrix does.
fn neutral_rgb_matrix() -> craft_cms::math::Mat3 {
    let white = craft_cms::math::D50;
    let mut m = craft_cms::Builtin::Srgb.profile().matrix.unwrap_or(craft_cms::math::IDENTITY);
    for (row, w) in m.iter_mut().zip(white) {
        let sum: f64 = row.iter().sum();
        if sum.abs() > f64::EPSILON {
            row.iter_mut().for_each(|v| *v *= w / sum);
        }
    }
    m
}

/// [`pcraft_full_composite`] rendered in bands: `ctl` gets the fraction of rows done, and a
/// cancelled render fails with [`IoError::Cancelled`].
fn pcraft_full_composite_with(doc: &Document, ctl: &photocraft_raster::Interrupt) -> Result<Option<photocraft_raster::Rgba8Image>, IoError> {
    let canvas = doc.bounds();
    if canvas.is_empty() || u64::from(canvas.width()) * u64::from(canvas.height()) > PCRAFT_FULL_COMPOSITE_PIXELS {
        return Ok(None);
    }
    let Ok(len) = usize::try_from(u64::from(canvas.width()) * u64::from(canvas.height()) * 4) else { return Ok(None) };
    let mut pixels = Vec::new();
    if pixels.try_reserve_exact(len).is_err() {
        return Ok(None);
    }
    pixels.resize(len, 0);
    let mut image = photocraft_raster::Rgba8Image { width: canvas.width(), height: canvas.height(), pixels };
    let row = canvas.width() as usize * 4;
    let rows = canvas.height() as f32;
    photocraft_compose::render_bands(doc, canvas, 0, |band| -> Result<(), IoError> {
        ctl.check().map_err(|_| IoError::Cancelled)?;
        let start = (band.rect.y0 - canvas.y0) as usize * row;
        let pixels = band.to_rgba8().pixels;
        if let Some(dst) = image.pixels.get_mut(start..start + pixels.len()) {
            dst.copy_from_slice(&pixels);
        }
        ctl.progress((band.rect.y1 - canvas.y0) as f32 / rows);
        Ok(())
    })?;
    Ok(Some(image))
}

/// The PSD's merged composite as straight RGBA floats (row-major), converted
/// with the document pixel model and un-matted from white (Photoshop mattes
/// the merged image of transparent documents). Used as the compositing oracle.
pub fn merged_composite(file: &PsdFile) -> Result<Vec<[f32; 4]>, IoError> {
    let h = &file.header;
    h.validate()?;
    if h.color_mode == craft_psd::ColorMode::Rgb && file.merged_has_alpha() {
        // Preserve native sample precision before removing the white matte.
        let raw = file.decode_merged()?;
        let plane = raw.len() / usize::from(h.channels);
        if plane == 0 {
            return Err(PsdError::Invalid("empty RGB composite".into()).into());
        }
        let planes = raw
            .chunks_exact(plane)
            .take(4)
            .map(|bytes| match h.depth {
                32 => Ok(craft_psd::pixels::samples_f32(bytes)),
                16 => Ok(craft_psd::pixels::samples_u16(bytes).into_iter().map(|v| f32::from(v) / 65535.0).collect()),
                _ => craft_psd::pixels::plane_to_u8(bytes, h.depth, h.width as usize, h.height as usize)
                    .map(|values| values.into_iter().map(|v| f32::from(v) / 255.0).collect()),
            })
            .collect::<Result<Vec<_>, _>>()?;
        let [r, g, b, a] = planes.as_slice() else { return Err(PsdError::Invalid("missing RGB composite channels".into()).into()) };
        return Ok(r
            .iter()
            .zip(g)
            .zip(b)
            .zip(a)
            .map(|(((&r, &g), &b), &a)| {
                let mut pixel = [r, g, b, a];
                let alpha = pixel[3];
                for c in pixel.iter_mut().take(3) {
                    *c = pixels::unmatte(*c, alpha, 1.0);
                    if h.depth != 32 {
                        *c = c.clamp(0.0, 1.0);
                    }
                }
                pixel
            })
            .collect());
    }
    // The RGBA8 preview clips signed/HDR values. Decode float merged images at their
    // original depth through the model path below; they are the rendering oracle.
    let img = if h.depth == 32 { None } else { file.composite_rgba8().ok() };
    // CMYK goes through the colour-managed model conversion (the PSD crate's RGBA preview is a
    // naive, profile-free conversion).
    if let (Some(img), false) = (img, matches!(h.color_mode, craft_psd::ColorMode::Lab | craft_psd::ColorMode::Cmyk)) {
        // The shared decoder already removes the white matte from 8- and 16-bit grayscale.
        // RGB with alpha returned through the native-precision path above.
        let unmatte = file.merged_has_alpha() && !(h.color_mode == craft_psd::ColorMode::Grayscale && matches!(h.depth, 8 | 16));
        return Ok(img
            .data
            .as_chunks::<4>()
            .0
            .iter()
            .map(|p| {
                let mut v: [f32; 4] = std::array::from_fn(|i| f32::from(p[i]) / 255.0);
                if unmatte {
                    for c in 0..3 {
                        v[c] = pixels::unmatte(v[c], v[3], 1.0).clamp(0.0, 1.0);
                    }
                }
                v
            })
            .collect());
    }
    // Generic path (Lab, CMYK and others) via the raster model conversion.
    // Keep the merged-alpha marker while discarding layers: otherwise an extra
    // spot/alpha channel in an opaque composite is mistaken for transparency.
    let layer_info = Some(craft_psd::LayerInfo { merged_alpha: file.merged_has_alpha(), layers: Vec::new(), padding: None });
    let (doc, _) = psd_to_document(&PsdFile { layer_info, ..file.clone() });
    // Multichannel documents keep their channels apart (no layer): composite them.
    if doc.layers.is_empty() && doc.mode == photocraft_color::ColorMode::Multichannel {
        return Ok(photocraft_compose::flatten(&doc).into_px());
    }
    let l = doc.layers.first().ok_or_else(|| IoError::Unsupported("no merged image".into()))?;
    let s = l.surface().ok_or_else(|| IoError::Unsupported("no merged image".into()))?;
    // CMYK reads through the file's own profile, as the compositor reads its layers, so a tagged
    // file's merged image and its composite are compared in the same colours.
    let cmyk = photocraft_compose::cmyk_space(&doc);
    Ok(photocraft_color::convert::with_cmyk_space(cmyk.as_ref(), || photocraft_compose::surface_to_buffer(s, doc.bounds()).into_px()))
}

#[cfg(test)]
mod character_styles_empty_round_trip_tests;

#[cfg(test)]
mod paragraph_styles_character_attributes_round_trip_tests;

#[cfg(test)]
mod tests {
    use super::{ImportOptions, ImportPreflight, import, import_for_open, import_preflight, is_psd_input, is_svg_input};
    use craft_psd::{Compression, Version, testgen};

    /// The callers that fit several imports into one budget choose their option from this
    /// classification, so it has to follow the same dispatch as [`super::import`].
    #[test]
    fn import_preflight_classifies_each_dispatched_format() {
        let png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR";
        assert_eq!(import_preflight("x.png", png), ImportPreflight::Flat);
        assert_eq!(import_preflight("x.psd", b"8BPS\0\0"), ImportPreflight::Psd);
        assert_eq!(import_preflight("x.tif", b"II*\0"), ImportPreflight::Tiff);
        assert_eq!(import_preflight("x.ora", b"PK\x03\x04"), ImportPreflight::Unbounded);
        assert_eq!(import_preflight("x.svg", b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>"), ImportPreflight::Unbounded);
        assert_eq!(import_preflight("x.pcraft", b"PCF1"), ImportPreflight::Unbounded);
        assert_eq!(import_preflight("x.afphoto", b"Affinity"), ImportPreflight::Unbounded);
        assert_eq!(import_preflight("x.pdf", b"%PDF-1.7"), ImportPreflight::Unbounded);
        // A Photoshop extension whose bytes are a readable flat image follows the image.
        assert_eq!(import_preflight("misnamed.psd", png), ImportPreflight::Flat);
    }

    #[test]
    fn psd_candidate_detection_uses_the_four_byte_signature() {
        assert!(super::is_psd(b"8BPS"));
        assert!(super::is_psd(b"8BPS\0\x01"));
        assert!(super::is_psd(b"8BPS\0\x02"));
        assert!(super::is_psd(b"8BPS\0\x03"));
        assert!(!super::is_psd(b"8BP"));
        assert!(!super::is_psd(b"8BPT\0\x01"));
    }

    /// Verifies a valid PSD remains editable after import.
    #[test]
    fn valid_psd_can_still_be_edited() {
        let bytes = testgen::small(Version::Psd, Compression::Raw).to_bytes().unwrap();
        let imported = import("valid.psd", &bytes).unwrap();
        assert!(!imported.source_read_only);
    }

    /// Verifies corrupt PSD channels produce warnings and an interactive damage flag
    /// without rejecting otherwise readable headless imports.
    #[test]
    fn unreadable_psd_channel_keeps_best_effort_import_and_reports_damage() {
        let mut file = testgen::small(Version::Psd, Compression::Raw);
        let channel = file.layers_mut()[0].channels.iter_mut().find(|c| c.id == 0).unwrap();
        channel.data.clear();
        let bytes = file.to_bytes().unwrap();
        let imported = import("damaged.psd", &bytes).unwrap();
        assert!(!imported.source_read_only);
        assert!(imported.warnings.iter().any(|w| w.contains("could not be decoded")));
        let (opened, damaged) = import_for_open("damaged.psd", &bytes, &ImportOptions::default()).unwrap();
        assert!(damaged);
        assert!(!opened.source_read_only);
        assert!(!opened.preview_only);
        assert_eq!(opened.warnings, imported.warnings);
        assert_eq!(opened.document.layers.len(), imported.document.layers.len());
    }

    /// Verifies healthy PSD data never requires damage confirmation.
    #[test]
    fn valid_psd_does_not_request_damage_confirmation() {
        let bytes = testgen::small(Version::Psd, Compression::Raw).to_bytes().unwrap();
        let (result, damaged) = import_for_open("valid.psd", &bytes, &ImportOptions::default()).unwrap();
        assert!(!damaged);
        assert!(!result.source_read_only);
    }

    /// A nested PSD import still enforces the caller's explicit bounds before it spends the
    /// parent's allowance, and one within those bounds is charged exactly once.
    #[cfg(not(any(target_arch = "wasm32", target_pointer_width = "32")))]
    #[test]
    fn nested_psd_import_enforces_the_callers_local_bounds_before_charging_the_parent() {
        let gb = 1u64 << 30;
        let bytes = testgen::small(Version::Psd, Compression::Raw).to_bytes().unwrap();
        let ctl = photocraft_raster::Interrupt::NONE;
        let ample = 16 * gb;
        let _parent = super::psd_gate::acquire_decode_admission(&ctl).expect("parent admission");

        // The tiny fixture plus a thread-local charge lands in the approval band; nothing near a
        // gigabyte is allocated.
        super::psd_budget::with_test_estimate_charge(5 * gb, || {
            // What the real nested import is charged, learned from one admitted run.
            super::psd_gate::set_active_attempt_budget(ample);
            super::import_with_options_and_interrupt("nested.psd", &bytes, &ImportOptions::default(), &ctl).expect("an admitted nested import");
            let required = ample - super::psd_gate::active_attempt_remaining().expect("the parent attempt keeps an allowance");
            assert!(required > 5 * gb, "the test charge is part of the estimate: {required}");

            let cases = [
                (ImportOptions { psd_max_pixel_bytes: required - 1, ..Default::default() }, "the caller's lower allowance"),
                (
                    ImportOptions { psd_high_memory_approved: true, psd_approved_estimate: Some(required - 1), ..Default::default() },
                    "the one-shot approved estimate",
                ),
            ];
            for (opts, what) in cases {
                super::psd_gate::set_active_attempt_budget(ample);
                match super::import_with_options_and_interrupt("nested.psd", &bytes, &opts, &ctl) {
                    Err(super::IoError::PsdImportBudget { required: r, limit, .. }) => {
                        assert_eq!((r, limit), (required, required - 1), "{what} must refuse with its exact fields")
                    }
                    other => panic!("expected {what} to refuse, got {:?}", other.map(|_| ())),
                }
                assert_eq!(super::psd_gate::active_attempt_remaining(), Some(ample), "{what} must not spend the parent's allowance");
            }

            super::psd_gate::set_active_attempt_budget(ample);
            let bounded =
                ImportOptions { psd_max_pixel_bytes: required, psd_high_memory_approved: true, psd_approved_estimate: Some(required), ..Default::default() };
            let opened = super::import_with_options_and_interrupt("nested.psd", &bytes, &bounded, &ctl).expect("within the caller's bounds");
            assert!(opened.document.size.area() > 0, "the bounded nested import really opened a document");
            assert_eq!(super::psd_gate::active_attempt_remaining(), Some(ample - required), "the nested import is charged once");
        });
    }

    #[test]
    fn svg_extension_does_not_override_another_format_signature() {
        let webp_header = b"RIFF\x04\0\0\0WEBP";
        assert!(!is_svg_input("Firefox_logo,_2019.svg", webp_header));
        assert!(is_svg_input("drawing.svg", b"<?xml version=\"1.0\"?><svg/>"));
        assert!(is_svg_input("drawing.svgz", &[0x1f, 0x8b, 0, 0]));
        assert!(!is_svg_input("drawing.svgz", webp_header));
    }

    #[test]
    fn photoshop_extension_reaches_the_psd_loader() {
        // A declared .psd/.PSB/.psdt must not fall through to codecs (#5258).
        for name in ["photo.psd", "dir/Photo.PSD", r"C:\w\a.PSB", "card.psdt"] {
            assert!(is_psd_input(name, b"not a signature"), "{name}");
        }
        assert!(!is_psd_input("photo.png", b"not a signature"));
        assert!(is_psd_input("renamed.png", b"8BPS"));
        let err = import("photo.psd", b"not a photoshop file").expect_err("named .psd is a PSD parse, not a codec miss");
        let msg = err.to_string();
        assert!(msg.starts_with("PSD:"), "{msg}");
        assert!(!msg.contains("unrecognized image format"), "{msg}");
        // A renamed Affinity file keeps the Affinity loader (magic before the .psd suffix).
        assert!(!super::is_psd(b"\0\xffKA"));
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn verified_path_import_reads_a_flat_file_from_its_start() {
        let dir = std::env::temp_dir().join(format!("photocraft-verified-png-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("verified.png");
        let image = photocraft_codecs::Image::from_u8(2, 3, photocraft_codecs::ChannelLayout::Rgb, vec![64; 18]).unwrap();
        let bytes = photocraft_codecs::encode(&image, photocraft_codecs::Format::Png, &Default::default()).unwrap();
        std::fs::write(&path, &bytes).unwrap();
        let mut identity = None;
        let (opened, damaged) =
            super::import_file_for_open_verified("verified.png", &path, None, &ImportOptions::default(), &photocraft_raster::Interrupt::NONE, &mut identity)
                .unwrap();
        assert_eq!((opened.document.size.width, opened.document.size.height), (2, 3));
        assert!(!damaged);
        assert_eq!(identity, Some(super::FileIdentity::of_path(&path).unwrap()));
        #[cfg(windows)]
        {
            let second = dir.join("second.png");
            std::fs::write(&second, &bytes).unwrap();
            let decoded = identity.unwrap().windows_file_id.expect("the decoded file has a Windows ID");
            let separate = super::FileIdentity::of_path(&second).unwrap().windows_file_id.expect("the separate file has a Windows ID");
            assert_ne!(decoded, separate, "separate files with equal content have separate IDs");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// The identity a verified open returns is the opened handle's, and a different inode with
    /// identical content is refused with the dedicated reason before any pixel is decoded.
    #[cfg(unix)]
    #[test]
    fn verified_import_binds_the_decoded_handle_identity() {
        let dir = std::env::temp_dir().join(format!("photocraft-io-verified-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("source.psd");
        let bytes = testgen::small(Version::Psd, Compression::Raw).to_bytes().unwrap();
        std::fs::write(&path, &bytes).unwrap();
        let expected = super::FileIdentity::of_path(&path).unwrap();
        let mut opened = None;
        let (result, _) = super::import_file_for_open_verified(
            "source.psd",
            &path,
            Some(&expected),
            &ImportOptions::default(),
            &photocraft_raster::Interrupt::NONE,
            &mut opened,
        )
        .unwrap();
        assert!(!result.document.layers.is_empty());
        assert_eq!(opened.as_ref(), Some(&expected), "the identity comes from the decoded handle");
        // Replacement with identical bytes but a different inode: not the approved file.
        let replacement = dir.join("replacement.psd");
        std::fs::write(&replacement, &bytes).unwrap();
        std::fs::rename(&replacement, &path).unwrap();
        let mut opened = None;
        let err = super::import_file_for_open_verified(
            "source.psd",
            &path,
            Some(&expected),
            &ImportOptions::default(),
            &photocraft_raster::Interrupt::NONE,
            &mut opened,
        )
        .expect_err("the path now names another file");
        assert!(matches!(&err, super::IoError::SourceChanged), "got {err:?}");
        assert!(opened.is_some(), "the refused handle's identity is still reported");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A common mislabeled download: PNG/JPEG bytes named `.psd` open from the signature,
    /// as on main and in Photoshop.
    #[test]
    fn raster_bytes_named_psd_still_open() {
        use photocraft_codecs::{ChannelLayout, EncodeOptions, Format, Image};
        let n = 8 * 8 * 3;
        let img = Image::from_u8(8, 8, ChannelLayout::Rgb, vec![180; n]).unwrap();
        let png = photocraft_codecs::encode(&img, Format::Png, &EncodeOptions::default()).unwrap();
        let jpeg = photocraft_codecs::encode(&img, Format::Jpeg, &EncodeOptions::default()).unwrap();
        for (name, bytes) in [("download.psd", png.as_slice()), ("scan.PSB", jpeg.as_slice())] {
            assert!(!is_psd_input(name, bytes), "{name}");
            let d = import(name, bytes).unwrap_or_else(|e| panic!("{name}: {e}")).document;
            assert_eq!(d.bounds().width(), 8, "{name}");
            assert_eq!(d.bounds().height(), 8, "{name}");
        }
    }

    /// A PDF named `.svg` (a save-as mistake) must reach the PDF importer, not the SVG parser;
    /// SVG content still wins over a `.pdf` suffix.
    #[test]
    fn a_pdf_named_svg_stays_a_pdf() {
        let pdf = b"%PDF-1.4\n1 0 obj\n<< /Type /Catalog >>\nendobj\ntrailer\n<< /Root 1 0 R >>\n%%EOF\n";
        assert!(!is_svg_input("drawing.svg", pdf));
        assert!(!is_svg_input("drawing.svgz", pdf));
        assert!(is_svg_input("drawing.svg", b"<svg xmlns=\"http://www.w3.org/2000/svg\"></svg>"));
        assert_eq!(crate::route("drawing.svg", pdf), crate::Route::Pdf);
    }

    /// `.ai` files that start with `%PDF-` are PDFs: both preflight and dispatch send them to the
    /// PDF importer rather than the flat decoder.
    #[test]
    fn an_ai_with_pdf_content_takes_the_pdf_importer() {
        let bytes = one_page_pdf(false);
        assert!(crate::pdf_import::is_pdf(&bytes));
        assert_eq!(import_preflight("illustration.ai", &bytes), ImportPreflight::Unbounded);
        let result = import("illustration.ai", &bytes).expect("an .ai starting with %PDF- takes the PDF importer");
        assert_eq!(result.document.artboards().len(), 1);
    }

    /// AI files saved with PDF compatibility carry `/AIPrivateData` keys, which the shared
    /// sniffer reports as an AI document rather than a PDF: they still take the PDF
    /// importer, whatever the file is named (#11631).
    #[test]
    fn a_pdf_with_ai_private_data_takes_the_pdf_importer() {
        let bytes = one_page_pdf(true);
        for name in ["illustration.ai", "contents"] {
            assert_eq!(import_preflight(name, &bytes), ImportPreflight::Unbounded, "{name}");
            let result = import(name, &bytes).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert_eq!(result.document.artboards().len(), 1, "{name}");
        }
    }

    /// A 2:1 EPS that paints its left half red.
    const EPS: &[u8] = b"%!PS-Adobe-3.0 EPSF-3.0\n%%BoundingBox: 0 0 72 36\n%%EndComments\n1 0 0 setrgbcolor\n0 0 36 36 rectfill\nshowpage\n%%EOF\n";

    fn left_red_right_clear(result: &crate::ImportResult) {
        let flat = photocraft_compose::flatten(&result.document);
        let (w, h) = ((flat.rect.x1 - flat.rect.x0) as usize, (flat.rect.y1 - flat.rect.y0) as usize);
        assert!(w > h, "the bounding box keeps its 2:1 shape: {w}x{h}");
        let (left, right) = (flat.px[h / 2 * w + w / 4], flat.px[h / 2 * w + w * 3 / 4]);
        assert!(left[0] > 0.9 && left[1] < 0.1 && left[3] > 0.9, "painted: {left:?}");
        assert!(right[3] < 0.1, "unpainted: {right:?}");
    }

    /// EPS (and PostScript-based AI documents) render through the PDF importer, by
    /// content and by an explicit `.eps`/`.ai` type (#11631).
    #[test]
    fn eps_renders_what_its_postscript_paints() {
        assert_eq!(import_preflight("art.eps", EPS), ImportPreflight::Unbounded);
        left_red_right_clear(&import("art.eps", EPS).expect("EPS by content"));
        // Opened as EPS under another format's name, the source still is not saved over.
        let misnamed = crate::import_with_options_as("art.psd", EPS, Some("eps"), &crate::ImportOptions::default()).expect("EPS named .psd");
        assert!(misnamed.source_read_only, "an EPS source is not replaced by Save");
        left_red_right_clear(&crate::import_with_options_as("contents", EPS, Some("eps"), &crate::ImportOptions::default()).expect("EPS by explicit type"));
        let legacy = [&b"%!PS-Adobe-3.0\n%AI5_FileFormat 3\n"[..], &EPS[EPS.iter().position(|&b| b == b'\n').unwrap_or(0) + 1..]].concat();
        assert_eq!(photocraft_formats::detect("old.ai", &legacy), Some(photocraft_formats::Format::Illustrator));
        left_red_right_clear(&import("old.ai", &legacy).expect("PostScript-based .ai by content"));
        left_red_right_clear(
            &crate::import_with_options_as("old", &legacy, Some("ai"), &crate::ImportOptions::default()).expect("PostScript-based .ai by explicit type"),
        );
    }

    #[test]
    fn eps_ignores_pdf_page_ranges_but_pdf_and_pdf_compatible_ai_do_not() {
        let options = crate::ImportOptions { pdf_dpi: 72.0, pdf_pages: Some((2, 2)), ..Default::default() };
        let eps = crate::import_with_options("art.eps", EPS, &options).expect("an EPS has no PDF page selection");
        assert_eq!(eps.document.artboards().len(), 1);
        assert_eq!(eps.document.size.width, 72, "the EPS still uses the configured DPI");
        left_red_right_clear(&eps);

        for (name, ai_private_data) in [("art.pdf", false), ("illustration.ai", true)] {
            let error = crate::import_with_options(name, &one_page_pdf(ai_private_data), &options).expect_err("a PDF page range still applies");
            assert!(error.to_string().contains("PDF page range starts at 2"), "{name}: {error}");
        }
    }

    /// A one-page PDF with a blue square, optionally marked as an AI save.
    fn one_page_pdf(ai_private_data: bool) -> Vec<u8> {
        use lopdf::{Document as PdfDocument, Object, Stream, dictionary};
        let mut pdf = PdfDocument::with_version("1.5");
        let pages_id = pdf.new_object_id();
        let content = b"0 0 1 rg 10 10 20 20 re f";
        let content_id = pdf.add_object(Stream::new(dictionary! {}, content.to_vec()));
        let page_id = pdf.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "MediaBox" => Object::Array(vec![Object::Real(0.0), Object::Real(0.0), Object::Real(100.0), Object::Real(100.0)]),
            "Contents" => content_id,
            "Resources" => dictionary! {},
        });
        pdf.objects.insert(
            pages_id,
            Object::Dictionary(dictionary! {
                "Type" => "Pages",
                "Kids" => Object::Array(vec![Object::Reference(page_id)]),
                "Count" => 1,
            }),
        );
        let mut catalog = dictionary! { "Type" => "Catalog", "Pages" => pages_id };
        if ai_private_data {
            catalog.set("AIPrivateData1", Object::Null);
        }
        let catalog = pdf.add_object(catalog);
        pdf.trailer.set("Root", catalog);
        let mut bytes = Vec::new();
        pdf.save_to(&mut bytes).expect("writing the .ai fixture");
        bytes
    }

    /// Saving a PSD/PSB whose reopening estimate crosses the automatic or hard import memory
    /// limit warns the caller instead of silently writing a file PhotoCraft cannot immediately
    /// reopen (#11697).
    #[cfg(not(any(target_arch = "wasm32", target_pointer_width = "32")))]
    #[test]
    fn psd_export_warns_when_reopening_exceeds_import_memory_limits() {
        let gb = 1u64 << 30;
        let doc = photocraft_doc::Document::with_background(
            "topper",
            photocraft_geom::Size::new(16, 16),
            photocraft_color::ColorMode::Rgb,
            photocraft_color::SampleType::U8,
            photocraft_color::Color::WHITE,
        );
        let opts = super::ExportOptions::default();
        // 8 GiB available RAM -> soft_limit = 4 GiB, hard_limit = 6 GiB (with mock snapshot, scratch credit is 0).
        let ram_8g = super::memory::MemorySnapshot { available_ram: Some(8 * gb), swap_free: None, commit_headroom: None };

        super::memory::with_mock_memory(ram_8g, || {
            let ok = super::export(&doc, "topper.psd", &opts).expect("small PSD exports");
            assert!(!ok.warnings.iter().any(|w| w.contains("pixel memory")), "automatic reopen stays quiet: {:?}", ok.warnings);
            assert!(super::import("topper.psd", &ok.bytes).is_ok(), "automatic reopen succeeds");

            super::psd_budget::with_test_estimate_charge(5 * gb, || {
                let approval = super::export(&doc, "topper.psd", &opts).expect("PSD export still succeeds in approval band");
                assert!(
                    approval.warnings.iter().any(|w| w.contains("pixel memory") && w.contains("approval")),
                    "must warn that reopening requires high-memory approval: {:?}",
                    approval.warnings
                );
                assert!(matches!(super::import("topper.psd", &approval.bytes), Err(super::IoError::PsdApprovalRequired { .. })));
            });

            super::psd_budget::with_test_estimate_charge(7 * gb, || {
                let refused = super::export(&doc, "topper.psd", &opts).expect("PSD export still succeeds above hard limit");
                assert!(
                    refused.warnings.iter().any(|w| w.contains("pixel memory") && w.contains("import limit")),
                    "must warn that reopening exceeds the import limit: {:?}",
                    refused.warnings
                );
                assert!(matches!(super::import("topper.psd", &refused.bytes), Err(super::IoError::PsdImportBudget { .. })));
            });
        });

        // Non-staged export keeps channel bytes in memory (`stored: None`), whereas reopening from
        // a file source assigns `stored: Some(..)` and adds encoded band-input bytes to workspace.
        // `estimate_reopen` must match the source-based reopen estimate so the warning fires
        // whenever source-based reopen crosses the automatic limit.
        let psd_file = super::psd_export::document_to_psd(&doc).expect("PSD export model");
        assert!(psd_file.layers().iter().all(|l| l.channels.iter().all(|c| c.stored.is_none())), "small export stays non-staged");
        let est_in_memory = super::psd_budget::estimate(&psd_file).expect("in-memory estimate");
        let est_reopen = super::psd_budget::estimate_reopen(&psd_file).expect("reopen estimate");
        let bytes = psd_file.to_bytes().expect("serialize PSD");
        let reopened = craft_psd::PsdFile::from_source(craft_psd::Source::new(bytes)).expect("source-based parse");
        let est_source = super::psd_budget::estimate(&reopened).expect("source-based estimate");
        assert_eq!(est_reopen, est_source, "estimate_reopen must match source-based reopen preflight");
        assert!(est_reopen.total_bytes > est_in_memory.total_bytes, "reopen estimate includes encoded band-input buffers");
    }
}

#[cfg(test)]
mod paragraph_styles_basic_round_trip_tests;
