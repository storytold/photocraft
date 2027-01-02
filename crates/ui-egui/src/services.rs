#[cfg(target_arch = "wasm32")]
use super::FileDialogFn;
use super::{Document, OsEvent, Value, dds_options_ui, jobs_ui, jpeg_options_ui, monitor_status, targa_options_ui, tiff_options_ui};

/// The error a save gets while another save waits on its format prompt.
pub(crate) const SAVE_OPTIONS_OPEN: &str = "Answer the TIFF, Targa, DDS, JPEG or PDF options or the Save As ICC Profile question before starting another save";

/// The format answers a save takes instead of asking: PDF spot plates (`"pdfSpotPlates"`),
/// the Targa bits per pixel (`"tgaBits"`),
/// the DDS options (`"ddsCompression"`, `"ddsMipmaps"`), JPEG Options (`"quality"` 0–12,
/// `"jpegFormat"`), TIFF Options (`"tiffCompression"`, `"tiffTransparency"`, `"tiffPyramid"`,
/// `"tiffLayers"`), the PDF standard, output condition and bleed (`"pdfStandard"`,
/// `"pdfOutputProfile"`, `"pdfBleedMm"`, `"pdfConvert"`), PSD/PSB Maximize Compatibility (`"maximizeCompatibility"`),
/// and the Save As ICC Profile option (`"embedProfile"` on `file.saveAs` and `file.save`).
/// With `None`, Save As asks. Automation uses the defaults. A plain Save keeps the PSD compatibility setting
/// from the file. Other saves use the File Handling preference. The default embeds the ICC profile.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FormatChoices {
    pub tga_bits: Option<photocraft_io::TgaBits>,
    pub dds: Option<photocraft_io::DdsOptions>,
    pub jpeg: Option<jpeg_options_ui::JpegChoice>,
    pub tiff: Option<tiff_options_ui::TiffChoice>,
    pub maximize_compatibility: Option<bool>,
    pub pdf_spot_plates: Option<bool>,
    /// Save As › ICC Profile: `Some(false)` writes the file without the document's profile; the
    /// open document keeps it (#26063).
    pub embed_profile: Option<bool>,
    /// Resolved against the document saved by [`PhotocraftApp::with_pdf_choice`], not by [`Self::apply`].
    pub pdf: Option<photocraft_engine::file_cmds::PdfParams>,
}

impl FormatChoices {
    /// The answers in command or control call `cmd`'s params; a bad value is an error.
    pub fn from_params(params: &Value, cmd: &str) -> Result<Self, String> {
        Ok(FormatChoices {
            tga_bits: targa_options_ui::bits_param(params, cmd)?,
            dds: dds_options_ui::options_param(params, cmd)?,
            jpeg: jpeg_options_ui::choice_param(params, cmd)?,
            pdf: crate::pdf_options_ui::choice_param(params, cmd)?,
            tiff: tiff_options_ui::choice_param(params, cmd)?,
            maximize_compatibility: maximize_param(params, cmd)?,
            pdf_spot_plates: pdf_spot_plates_param(params, cmd)?,
            embed_profile: embed_profile_param(params, cmd)?,
        })
    }

    /// The answers in a recorded save step, read as leniently as the engine command that may have
    /// recorded it (see [`jpeg_options_ui::recorded_choice`]).
    pub(crate) fn from_step(params: &Value, cmd: &str) -> Result<Self, String> {
        Ok(FormatChoices {
            tga_bits: targa_options_ui::bits_param(params, cmd)?,
            dds: dds_options_ui::options_param(params, cmd)?,
            jpeg: jpeg_options_ui::recorded_choice(params, cmd)?,
            pdf: crate::pdf_options_ui::choice_param(params, cmd)?,
            tiff: tiff_options_ui::choice_param(params, cmd)?,
            maximize_compatibility: maximize_param(params, cmd)?,
            pdf_spot_plates: pdf_spot_plates_param(params, cmd)?,
            embed_profile: embed_profile_param(params, cmd)?,
        })
    }

    /// The export settings with these answers applied, all but the PDF's.
    pub fn apply(&self, settings: ExportSettings) -> ExportSettings {
        let settings = ExportSettings {
            tga_bits: self.tga_bits.or(settings.tga_bits),
            dds: self.dds.unwrap_or(settings.dds),
            psd_maximize_compatibility: self.maximize_compatibility.unwrap_or(settings.psd_maximize_compatibility),
            pdf_spot_plates: self.pdf_spot_plates.unwrap_or(settings.pdf_spot_plates),
            embed_icc: self.embed_profile.unwrap_or(settings.embed_icc),
            ..settings
        };
        let settings = match self.tiff {
            Some(t) => t.apply(settings),
            None => settings,
        };
        match self.jpeg {
            Some(j) => j.apply(settings),
            None => settings,
        }
    }

    /// Adds the answers to a recorded save step.
    pub(crate) fn record(&self, step: &mut Value) {
        if let Some(bits) = self.tga_bits {
            step["tgaBits"] = bits.bits().into();
        }
        if let Some(dds) = self.dds {
            dds_options_ui::record(dds, step);
        }
        if let Some(j) = self.jpeg {
            j.record(step);
        }
        if let Some(t) = self.tiff {
            t.record(step);
        }
        if let Some(maximize) = self.maximize_compatibility {
            step["maximizeCompatibility"] = maximize.into();
        }
        if let Some(spot_plates) = self.pdf_spot_plates {
            step["pdfSpotPlates"] = spot_plates.into();
        }
        if let Some(embed) = self.embed_profile {
            step["embedProfile"] = embed.into();
        }
        if let Some(pdf) = &self.pdf {
            pdf.record(step);
        }
    }
}

/// `"embedProfile"` of a `file.saveAs` call: Save As › ICC Profile (#26063). A `file.save` takes
/// it too: File › Save that asked for a file name shows the same box, and its recorded step keeps
/// the answer. A Save that writes a file straight back (flat or layered) asks nothing and drops the
/// key (`menus::invoke`); Save a Copy and the automation saves keep embedding the profile, so other
/// commands ignore the key. Only a missing key means the default (embedded): an explicit `null`,
/// like any other value that is not a bool, is an error.
fn embed_profile_param(params: &Value, cmd: &str) -> Result<Option<bool>, String> {
    if cmd != "file.saveAs" && cmd != "file.save" {
        return Ok(None);
    }
    match params.get("embedProfile") {
        None => Ok(None),
        Some(Value::Bool(embed)) => Ok(Some(*embed)),
        Some(other) => Err(format!("{cmd}: `embedProfile` must be true or false, got {other}")),
    }
}

/// Refuses a PDF/X save that would write the document's profile although Save As's ICC Profile box is off
/// (`embed_profile` is `Some(false)`, #26063): a PDF/X-3 or PDF/X-4 that keeps the document's colour tags it with
/// that profile, and the standard has no untagged form of such colour. Colour converted to the output condition,
/// and CMYK or gray numbers kept as the output condition's, carry no document profile and are written.
pub(crate) fn check_pdf_x_profile(embed_profile: Option<bool>, settings: &ExportSettings, mode: photocraft_doc::ColorMode) -> Result<(), String> {
    use photocraft_doc::ColorMode;
    let Some(x) = settings.pdf.x.as_ref().filter(|_| embed_profile == Some(false)) else { return Ok(()) };
    let keeps_numbers = matches!(mode, ColorMode::Cmyk | ColorMode::Grayscale) && x.source.is_none();
    if keeps_numbers || x.convert || !x.standard.keeps_icc_colour() {
        return Ok(());
    }
    Err(crate::i18n::fmt(
        tl!(
            "ICC Profile is off for this save, and a {standard} file that keeps the document's color embeds its profile. Convert the color to the destination, or save with ICC Profile on."
        ),
        &[("standard", x.standard.name())],
    ))
}

/// `"maximizeCompatibility"` in command or control call `cmd`'s params, read as the engine reads it.
fn maximize_param(params: &Value, cmd: &str) -> Result<Option<bool>, String> {
    photocraft_engine::file_cmds::maximize_compatibility_param(params, cmd).map_err(|e| e.to_string())
}

/// An explicit PDF plate choice in a save command, otherwise the exporter keeps its default.
fn pdf_spot_plates_param(params: &Value, cmd: &str) -> Result<Option<bool>, String> {
    if matches!(params.get("pdfSpotPlates"), None | Some(Value::Null)) {
        return Ok(None);
    }
    photocraft_engine::file_cmds::pdf_spot_plates_param(params, cmd).map(Some).map_err(|e| e.to_string())
}

/// Decode a file: (document, warnings about anything approximated or dropped).
pub type ImportFn = Box<dyn Fn(&str, &[u8], &photocraft_io::ImportOptions) -> Result<(Document, Vec<String>), String>>;

/// Encoder settings chosen in Export As (the file format comes from the name's extension).
#[derive(Clone, Debug, PartialEq)]
pub struct ExportSettings {
    /// JPEG quality 1–100 (None = codec default).
    pub jpeg_quality: Option<u8>,
    /// JPEG chroma sampling: `true` is 4:2:0, `false` keeps full 4:4:4 colour detail.
    /// Export As keeps full chroma at Quality steps 5 to 7 so saturated text and graphics stay sharp.
    pub jpeg_chroma_subsampling: bool,
    /// The JPEG quantisation tables to write in place of the ones [`Self::jpeg_quality`] scales
    /// (None = the quality-scaled tables). Export As names them for its Quality step 6.
    pub jpeg_quantisation_tables: Option<photocraft_codecs::JpegQuantisationTables>,
    /// JPEG Options › Format Options: baseline, baseline optimized or progressive.
    pub jpeg_format: photocraft_codecs::JpegFormat,
    /// WebP: lossless (VP8L) rather than lossy (VP8 at [`Self::webp_quality`]).
    pub webp_lossless: bool,
    /// Lossy WebP quality 1–100 (None = codec default).
    pub webp_quality: Option<u8>,
    /// TIFF: keep the layers (Photoshop layer data); `false` is "Discard Layers and Save a Copy".
    pub tiff_layers: bool,
    /// TIFF Options › Image Compression.
    pub tiff_compression: photocraft_codecs::TiffCompression,
    /// TIFF Options › Save Transparency (`None`: kept unless the document has alpha or spot
    /// channels; see [`photocraft_io::ExportOptions::tiff_transparency`]).
    pub tiff_transparency: Option<bool>,
    /// TIFF Options › Save Image Pyramid.
    pub tiff_pyramid: bool,
    /// Embed the document's whole XMP packet. `true` by default (Save As keeps the metadata);
    /// Export As starts at Metadata: None, since the packet can carry the text of every type
    /// layer and one id per placed document (#647).
    pub xmp_all: bool,
    /// Export As's Metadata: Copyright and Contact Info. Without `xmp_all`, embeds only the
    /// packet's copyright and contact fields ([`photocraft_io::XmpEmbed::Contact`]).
    pub xmp_contact: bool,
    /// Targa: bits per pixel from Targa Options or Export As (`None`: 32 with an alpha channel or
    /// transparency, else 24).
    pub tga_bits: Option<photocraft_io::TgaBits>,
    /// DDS: the compression and mip chain from DDS Options (uncompressed without mipmaps unless
    /// chosen).
    pub dds: photocraft_io::DdsOptions,
    /// PSD/PSB: embed a thumbnail (Preferences › File Handling › Image Previews; see
    /// [`PhotocraftApp::save_settings`]).
    pub image_previews: bool,
    /// PSD/PSB: write the real merged image (Preferences › File Handling › Maximize PSD and PSB
    /// File Compatibility; see [`PhotocraftApp::save_settings`]).
    pub psd_maximize_compatibility: bool,
    /// PSD/PSB: write the channels uncompressed (Preferences › File Handling › Disable Compression
    /// of PSD and PSB Files; see [`PhotocraftApp::save_settings`]).
    pub psd_disable_compression: bool,
    /// PDF: include spot channels as overprinting Separation plates.
    pub pdf_spot_plates: bool,
    /// PDF: the PDF/X standard with its output condition and bleed; a plain PDF without one.
    pub pdf: photocraft_io::PdfOptions,
    /// `.pcraft`: also write the full-size composite (Preferences › File Handling › Save Full-Size
    /// Composite in .pcraft Files; see [`PhotocraftApp::save_settings`]). Off by default.
    pub pcraft_full_composite: bool,
    /// Embed the document's ICC profile when the format supports it. On for Save As and, unless
    /// Export As turns it off, for export.
    pub embed_icc: bool,
    /// Embed EXIF and other non-XMP metadata when the format supports it. Export As turns this off
    /// for Metadata: None; Save As leaves it on. JPEG, PNG and TIFF keep the resolution either way.
    pub embed_metadata: bool,
    /// The path of the document's own file, which linked smart objects that PSD/PSB embed are
    /// resolved against ([`photocraft_io::ExportOptions::document_path`]).
    pub document_path: Option<std::path::PathBuf>,
    /// Native save cache owned by the open document; exports without one remain one-shot.
    pub pcraft_cache: Option<photocraft_io::PcraftExportCache>,
    /// Read and embed the files linked smart objects name ([`photocraft_io::ExportOptions::read_linked_files`]).
    /// Off for automation saves, which are granted only their target.
    pub read_linked_files: bool,
    /// A document save, not an export ([`photocraft_io::ExportOptions::document_save`]): on from
    /// [`PhotocraftApp::save_settings`]; Save a Copy (also parked) and `app.save {documentSave: false}` turn it off.
    pub document_save: bool,
    /// A flat export of a single layer (Layer › Export As and Quick Export as PNG, #14816): always
    /// keep the alpha channel. The layer document these exports build already stores the area it
    /// never painted as white with a zero alpha, from the layer's own geometry (#14990). Off for
    /// whole-document exports, which keep their RGB file for an opaque composite.
    pub layer_alpha: bool,
}

impl Default for ExportSettings {
    fn default() -> Self {
        ExportSettings {
            jpeg_quality: None,
            jpeg_chroma_subsampling: true,
            jpeg_quantisation_tables: None,
            jpeg_format: photocraft_codecs::JpegFormat::Baseline,
            webp_lossless: true,
            webp_quality: None,
            tiff_layers: true,
            tiff_compression: photocraft_codecs::TiffCompression::None,
            tiff_transparency: None,
            tiff_pyramid: false,
            xmp_all: true,
            xmp_contact: false,
            tga_bits: None,
            dds: photocraft_io::DdsOptions::default(),
            image_previews: true,
            psd_maximize_compatibility: true,
            psd_disable_compression: false,
            pdf_spot_plates: true,
            pdf: photocraft_io::PdfOptions::default(),
            pcraft_full_composite: false,
            embed_icc: true,
            embed_metadata: true,
            document_path: None,
            pcraft_cache: None,
            read_linked_files: true,
            document_save: false,
            layer_alpha: false,
        }
    }
}

impl ExportSettings {
    /// The IO export options these encoder settings select. Save As and Export As share this so
    /// a profile or metadata choice cannot be applied in one and forgotten in the other.
    pub fn io_options(&self) -> photocraft_io::ExportOptions {
        let mut opts = photocraft_io::ExportOptions::default();
        if let Some(q) = self.jpeg_quality {
            opts.encode.jpeg_quality = q;
        }
        opts.encode.jpeg_chroma_subsampling = self.jpeg_chroma_subsampling;
        opts.encode.jpeg_quantisation_tables = self.jpeg_quantisation_tables;
        opts.encode.jpeg_format = self.jpeg_format;
        opts.encode.webp_lossless = self.webp_lossless;
        if let Some(q) = self.webp_quality {
            opts.encode.webp_quality = q;
        }
        opts.encode.embed_icc = self.embed_icc;
        opts.encode.embed_metadata = self.embed_metadata;
        opts.tiff_layers = self.tiff_layers;
        opts.tiff_transparency = self.tiff_transparency;
        opts.encode.tiff_compression = self.tiff_compression;
        opts.encode.tiff_pyramid = self.tiff_pyramid;
        opts.xmp = match (self.xmp_all, self.xmp_contact) {
            (true, _) => photocraft_io::XmpEmbed::All,
            (false, true) => photocraft_io::XmpEmbed::Contact,
            (false, false) => photocraft_io::XmpEmbed::None,
        };
        opts.tga_bits = self.tga_bits;
        opts.encode.dds = self.dds;
        opts.image_previews = self.image_previews;
        opts.psd_maximize_compatibility = self.psd_maximize_compatibility;
        opts.psd_disable_compression = self.psd_disable_compression;
        opts.pdf_spot_plates = self.pdf_spot_plates;
        opts.pdf = self.pdf.clone();
        opts.pcraft_full_composite = self.pcraft_full_composite;
        opts.document_path = self.document_path.clone();
        opts.pcraft_cache = self.pcraft_cache.clone();
        opts.read_linked_files = self.read_linked_files;
        opts.document_save = self.document_save;
        opts.layer_alpha = self.layer_alpha;
        opts
    }
}

/// Whether File › Save writes straight back to `path`, the flat file (JPEG, PNG, TIFF…) the
/// document came from, as Photoshop's Save does (#5733): only while that file keeps everything,
/// i.e. the document is one plain raster layer ([`plain_raster`]) with no extra channels, in RGB
/// or Grayscale at a depth (and, for Grayscale, a gray layout) the format stores, and either the
/// format keeps transparency or the layer is opaque (the Background, or a layer made from it with
/// no pixels deleted, as checked in Photoshop, #2223). Content Credentials must be off, as no
/// flat file stores the setting (#16838). The file itself must have held only
/// this one image (not an animation, a multi-page TIFF or a multi-size icon), and its encoder
/// must not quantise (GIF's palette and on/off transparency); a JPEG is rewritten at its own
/// quality (#4032). An embedded colour profile needs a format that keeps one, except the linear
/// profile a float map opens with, which its samples imply. Anything else still
/// goes through Save As, so the original is never overwritten with less than the document has.
pub(crate) fn saves_flat_in_place(doc: &Document, path: &str) -> bool {
    let Some(layer) = plain_raster(doc) else { return false };
    let Some(format) = photocraft_engine::file_cmds::extension(path).and_then(|e| photocraft_formats::from_extension(&e)) else {
        return false;
    };
    let Some(codec_format) = format.raster_codec() else { return false };
    let caps = codec_format.caps();
    // Transparency is kept where the format's plan writes alpha for this document: DPX has no
    // gray + alpha, and float PNM (PFM) no alpha at all.
    let float_map = format == photocraft_formats::Format::Pnm && doc.depth == photocraft_color::SampleType::F32;
    let keeps_alpha = caps.alpha && !(format == photocraft_formats::Format::Dpx && doc.mode == photocraft_doc::ColorMode::Grayscale) && !float_map;
    // A float map opens with the linear profile that its samples imply, so the file loses nothing without it.
    let keeps_profile = caps.icc || doc.icc_profile.is_none() || (float_map && doc.icc_profile == photocraft_io::linear_light_profile(doc.mode));
    !photocraft_engine::file_cmds::saves_in_place(path)
        && !doc.content_credentials
        && doc.file_encoding.source_images.is_none()
        && (!caps.lossy || format == photocraft_formats::Format::Jpeg)
        && (doc.mode != photocraft_doc::ColorMode::Grayscale || caps.layouts.iter().any(|l| l.is_gray()))
        && caps.write
        && caps.depths.contains(&match doc.depth {
            photocraft_color::SampleType::U8 => photocraft_codecs::SampleType::U8,
            photocraft_color::SampleType::U16 => photocraft_codecs::SampleType::U16,
            photocraft_color::SampleType::F32 => photocraft_codecs::SampleType::F32,
        })
        && keeps_profile
        && doc.channels.is_empty()
        && matches!(doc.mode, photocraft_doc::ColorMode::Rgb | photocraft_doc::ColorMode::Grayscale)
        // Last: it may read every tile.
        && (keeps_alpha || doc.is_background(layer.id) || opaque_layer(doc, layer))
}

/// Whether `layer` is fully opaque over the canvas, so a format without transparency (JPEG)
/// keeps all of it. Read from its tiles, stopping at the first transparent pixel (#2223).
pub(crate) fn opaque_layer(doc: &Document, layer: &photocraft_doc::Layer) -> bool {
    layer.surface().is_some_and(|s| !s.format().alpha || photocraft_io::opaque_surface(s, doc.bounds()))
}

/// The document's lone layer when it is a plain raster a flat file keeps: visible, at full
/// opacity, in Normal mode, with no masks, effects, clipping, advanced blending, blending
/// restrictions or video frames (#2234).
pub(crate) fn plain_raster(doc: &Document) -> Option<&photocraft_doc::Layer> {
    match doc.layers.as_slice() {
        [layer]
            if matches!(layer.content, photocraft_doc::LayerContent::Raster(_))
                && layer.visible
                && layer.opacity >= 1.0
                && layer.fill_opacity >= 1.0
                && layer.mask.is_none()
                && layer.vector_mask.is_none()
                && layer.effects.items.is_empty()
                && layer.effects.psd_raw.is_none()
                && matches!(layer.blend, photocraft_color::BlendMode::Normal | photocraft_color::BlendMode::PassThrough)
                && photocraft_compose::channel_weights(layer, doc.mode).is_none()
                && !photocraft_compose::blend_if_active(layer, doc.mode)
                && !layer.clipped
                && layer.advanced.is_default()
                && layer.video.is_none() =>
        {
            Some(layer)
        }
        _ => None,
    }
}

/// Encode a document: (file bytes, warnings about anything approximated or dropped).
pub type ExportFn = Box<dyn Fn(&Document, &str, &ExportSettings) -> Result<(Vec<u8>, Vec<String>), String>>;

pub type WriteFn = Box<dyn FnMut(&str, &[u8]) -> Result<(), String>>;

/// Move the file at a path to the system's trash, where the user can put it back; an error leaves
/// it where it is. Never deletes a file for good.
pub type TrashFn = Box<dyn FnMut(&str) -> Result<(), String>>;

/// What a file on disk looked like when a document last read or wrote it: File › Save asks
/// before replacing a file another app changed since (#6596).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileStamp {
    pub len: u64,
    pub modified: Option<std::time::SystemTime>,
}

/// The [`FileStamp`] of the file at a path, `None` when it can't be read.
pub type FileStampFn = Box<dyn Fn(&str) -> Option<FileStamp>>;

/// Whether two paths name one entry in one folder on disk; false when either can't be read.
pub type SameFileFn = Box<dyn Fn(&str, &str) -> bool>;

/// Encode a document and write it to a path, reporting the stage to the job; returns the export
/// warnings. Runs on a worker thread (see [`Services::save_file`]). It must call
/// [`jobs_ui::SaveCtl::commit`] right before replacing the file, and write nothing if that fails.
pub type SaveFileFn = std::sync::Arc<dyn Fn(&Document, &str, &ExportSettings, &jobs_ui::SaveCtl) -> Result<Vec<String>, String> + Send + Sync>;
/// Save through the desktop automation write capability while retaining filesystem errors.
pub type AutomationSaveFn = std::sync::Arc<dyn Fn(&Document, &str, &ExportSettings, &jobs_ui::SaveCtl) -> photocraft_engine::Result<Vec<String>> + Send + Sync>;

/// The revision a document counts as saved at after `written` went to its writer: that one when
/// the writer confirms the bytes were stored, else still `previous`, so the document stays
/// unsaved. A browser download is only a request the user can cancel (#4962).
pub(crate) fn saved_revision_after_write(confirmed: bool, written: u64, previous: u64) -> u64 {
    if confirmed { written } else { previous }
}

/// Who a finished save serves.
#[derive(Clone, Copy)]
pub(crate) enum SaveKind {
    /// Interactive: arm the document's file and fire user-configured hooks.
    User,
    /// Automation: flat formats stay copies (#2579) and hooks never fire.
    Automation,
}

/// Bytes and save provenance selected together by the automation read capability.
pub struct AutomationReadResult {
    pub name: String,
    pub bytes: Vec<u8>,
    /// None means an explicit Save As is required, even for a layered document.
    pub save_path: Option<String>,
}
/// Read bytes through the desktop control session's authorized read roots.
pub type AutomationReadFn = Box<dyn FnMut(&str) -> photocraft_engine::Result<AutomationReadResult>>;
/// Imports authorized bytes while retaining a memory refusal's byte counts for control clients.
pub type AutomationImportFn = fn(&str, &[u8], &photocraft_io::ImportOptions) -> photocraft_engine::Result<(Document, Vec<String>)>;

/// Write bytes through the desktop control session's authorized write root.
pub type AutomationWriteFn = Box<dyn FnMut(&str, &[u8]) -> photocraft_engine::Result<()>>;

/// Load a directory-form `.pcraft` through the authorized read root, returning its display
/// name (the file name) and the loaded document. `Ok(None)` marks a regular file: the
/// caller falls back to the bytes path for the zip form.
pub type AutomationOpenPcraftFn = Box<dyn FnMut(&str) -> photocraft_engine::Result<Option<(String, Document)>>>;

/// Where a path an automation read opened is on disk (absolute), for Open Recent: the person
/// reopens it outside automation, where a root-relative request path names nothing. `None`
/// when no read root holds it.
pub type AutomationLocateFn = Box<dyn Fn(&str) -> Option<String>>;

/// Reject engine commands which still perform ambient filesystem I/O.
pub type AutomationCommandFn = Box<dyn Fn(&str, &Value) -> photocraft_engine::Result<()>>;
/// Same policy as [`AutomationCommandFn`] for each step a command runs (`actions.play`).
pub type AutomationAuthorizeFn = fn(&str, &Value) -> photocraft_engine::Result<()>;

/// The automation half of [`Services`]: what control and MCP requests may read, write and run.
/// Replaced as a whole when the agent link starts, stops or its folders change
/// ([`Services::set_automation`], `prefs_ui::agents::sync_agent_link`).
#[derive(Default)]
pub struct AutomationServices {
    pub read: Option<AutomationReadFn>,
    pub write: Option<AutomationWriteFn>,
    pub open_pcraft: Option<AutomationOpenPcraftFn>,
    pub locate: Option<AutomationLocateFn>,
    /// Where a write of a path lands below the write root ([`Services::automation_write_location`]).
    pub write_location: Option<AutomationLocateFn>,
    pub replaces_file: Option<SameFileFn>,
    pub save: Option<AutomationSaveFn>,
    pub command: Option<AutomationCommandFn>,
    pub authorize: Option<AutomationAuthorizeFn>,
}

/// Starts answering an agent thread's tool calls ([`AgentToolsService::serve`]).
#[cfg(not(target_arch = "wasm32"))]
pub type AgentServeFn = Box<dyn Fn(craft::agent::bridge::Bridge, &craft::automation::agents::AgentSettings)>;

/// The in-app agent's tools (`Services::agent_tools`): the app's MCP tool set, answered on a thread of
/// their own so a call can wait for the window.
#[cfg(not(target_arch = "wasm32"))]
pub struct AgentToolsService {
    /// Answers the calls of the agent thread behind `bridge` on a thread of its own, confined to the
    /// agent folders of the settings given (as the agent link applies them), until that agent thread
    /// is gone.
    pub serve: AgentServeFn,
    /// What the agent is told about the tools when it connects (the MCP server's instructions).
    pub instructions: &'static str,
}

/// What agent requests may read, write and run with the agent settings' folders, and why a folder
/// is not used (`None`: every folder is). The app's policy, installed while the agent link runs
/// (`prefs_ui::agents::sync_agent_link`).
#[cfg(not(target_arch = "wasm32"))]
pub type AgentAutomationFn = Box<dyn Fn(&craft::automation::agents::AgentSettings) -> (AutomationServices, Option<String>)>;

/// Open a URL in the system browser (native) — reliable cross-platform, unlike `ctx.open_url`.
pub type OpenUrlFn = Box<dyn Fn(&str) -> Result<(), String>>;

/// Put an RGBA8 image (width, height, pixels) on the OS clipboard.
pub type ClipboardSetFn = Box<dyn FnMut(u32, u32, &[u8]) -> Result<(), String>>;

/// Read an RGBA8 image from the OS clipboard. `Ok(None)` means no image is available;
/// `Err` means the contents could not be read and must not invalidate the internal copy.
pub type ClipboardGetFn = Box<dyn FnMut() -> Result<Option<(u32, u32, Vec<u8>)>, String>>;

/// Read original SVG markup for an explicit Paste As. A read error preserves the internal copy.
pub type ClipboardGetSvgFn = Box<dyn FnMut() -> Result<Option<Vec<u8>>, String>>;

/// Read plain text from the OS clipboard: for an explicit paste action, and for a type-edit paste that no window paste
/// reply answers (automation). `Ok(None)`: no text there.
pub type ClipboardGetTextFn = Box<dyn FnMut() -> Result<Option<String>, String>>;

/// A dedicated clipboard for Type selections. The character styles stay in the editor.
/// An ordinary copy, even of the same text, must invalidate ownership.
pub trait TypeClipboard {
    /// Return false to leave the normal plain-text copy to the window.
    fn copy(&mut self, text: &str) -> bool;
    /// True only when the paste belongs to the last successful Type copy or cut.
    fn owns_paste(&mut self) -> bool;
}

/// Whether the last clipboard read found no way to reach the OS clipboard at all.
pub type ClipboardUnreadableFn = Box<dyn Fn() -> bool>;

/// Whether the OS clipboard currently holds pasteable content of a given kind (#18253).
pub type ClipboardHasFn = Box<dyn Fn() -> bool>;

/// An editor selected by the user, never an executable supplied by document metadata.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ExternalSvgEditor {
    /// A known VectorCraft installation, found by the desktop shell.
    VectorCraft,
    /// A known Adobe Illustrator installation (offered where the shell can discover one).
    Illustrator,
    /// The absolute path the user chose with "Other application": an executable, or on macOS
    /// an application bundle. The shell validates it before starting anything.
    Program(String),
}

/// An immutable saved source and optional display-only preview of those exact bytes.
#[derive(Debug)]
pub struct ExternalVectorSave {
    /// The saved file in its original format (SVG, AI, PDF or EPS).
    pub bytes: Vec<u8>,
    /// For AI/PDF/EPS, an SVG rendering of `bytes` used only for display; `None` for SVG.
    pub preview_svg: Option<Vec<u8>>,
}

/// A native editing session supplies stable saved source snapshots without blocking the UI.
pub trait ExternalSvgSession {
    /// Take the next settled save (its bytes) or error, if one is ready; never blocks.
    fn poll(&mut self) -> Option<Result<Vec<u8>, String>>;
    /// SVG-only services remain compatible; native services return source and preview together.
    fn poll_vector(&mut self) -> Option<Result<ExternalVectorSave, String>> {
        self.poll().map(|result| result.map(|bytes| ExternalVectorSave { bytes, preview_svg: None }))
    }
    /// No more snapshots can arrive, for example after the desktop chooser was cancelled.
    fn finished(&self) -> bool {
        false
    }
}

/// An immutable embedded source. The shell keeps the original format in its owned working directory.
#[derive(Clone)]
pub struct ExternalVectorSource {
    /// The embedded file, shared rather than copied.
    pub bytes: std::sync::Arc<Vec<u8>>,
    /// Its whitelisted format: `svg`, `ai`, `pdf` or `eps`.
    pub extension: String,
    /// The placed object's source-pixel frame, which a converted preview is fitted to.
    pub size: Option<(f64, f64)>,
}

pub type OpenExternalSvgFn = Box<dyn FnMut(ExternalSvgEditor, ExternalVectorSource) -> Result<Box<dyn ExternalSvgSession>, String>>;
/// Shared queue of (file name, bytes) delivered asynchronously.
pub type Inbox = std::sync::Arc<std::sync::Mutex<Vec<(String, Vec<u8>)>>>;
/// Shared queue of browser canvas drops with the document and artboard target captured at the drop event.
pub type PlaceInbox = std::sync::Arc<std::sync::Mutex<Vec<(photocraft_doc::DocId, String, Vec<u8>, Option<crate::file_open::CanvasDropTarget>)>>>;

/// Read the saved preferences text (`None` when there is none yet).
pub type LoadTextFn = Box<dyn FnMut() -> Option<String>>;

/// Persist the preferences text.
pub type SaveTextFn = Box<dyn FnMut(&str) -> Result<(), String>>;

/// Platform appearance when egui cannot detect it (for example, Wayland without a theme event).
pub type SystemThemeFn = Box<dyn Fn(&egui::Context) -> Option<egui::Theme>>;

/// Autosave a document snapshot for crash recovery: (snapshot, revision, original path).
pub type AutosaveFn = Box<dyn FnMut(&std::sync::Arc<Document>, u64, Option<&str>) -> Result<(), String>>;

/// Poll successful or failed background writes: (document id, revision, result).
pub type AutosaveResultsFn = Box<dyn FnMut() -> Vec<(u64, u64, Result<(), String>)>>;

/// Drop the recovery data of a document (by `DocId` value) once it is saved or closed.
pub type DiscardAutosaveFn = Box<dyn FnMut(u64)>;

/// List recoverable documents without decoding them. Their data stays until the documents are
/// saved or closed; the shell runs each entry's loader on a background worker.
pub type RecoverFn = Box<dyn FnMut() -> Vec<Recoverable>>;

/// Photoshop's own keyboard shortcut set on this machine, as (source path, `.kys` XML text):
/// the newest install's live `Keyboard Shortcuts.psp` on the desktop, `None` without one.
pub type PhotoshopShortcutsFn = Box<dyn FnMut() -> Option<(String, String)>>;

/// A recovered document (by `DocId` value, once open) takes over its recovery entry (by key):
/// its autosaves replace the entry, and saving or closing it drops the entry.
pub type AdoptAutosaveFn = Box<dyn FnMut(u64, &str)>;

/// A recovery entry [`RecoverFn`] found; its loader owns only the data it needs to read.
pub struct Recoverable {
    /// The recovery entry to adopt once loading succeeds (see [`AdoptAutosaveFn`]).
    pub key: String,
    pub name: String,
    /// Where the user last saved it, if anywhere.
    pub path: Option<String>,
    pub load: Box<dyn FnOnce() -> Result<Document, String> + Send + 'static>,
}

/// Append text to a file (History Log).
pub type AppendTextFn = Box<dyn FnMut(&str, &str) -> Result<(), String>>;

/// Requests from the operating system since the last call (see [`OsEvent`]).
pub type OsEventsFn = Box<dyn FnMut() -> Vec<OsEvent>>;

/// What a new PhotoCraft needs to carry on where one stopped when the window's graphics device
/// was lost (see [`Services::restart_after_window_loss`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WindowRestart {
    /// Why the device was lost: one line of the driver's or wgpu's message.
    pub reason: String,
    /// Files of the documents without unsaved changes, to open again. The unsaved ones come back
    /// from crash recovery instead.
    pub reopen: Vec<String>,
    /// How many more such files didn't fit in a command line and are not reopened.
    pub left_out: usize,
}

/// Asks the host to start PhotoCraft again once this process has ended (see
/// [`Services::restart_after_window_loss`]).
pub type RestartFn = Box<dyn FnMut(WindowRestart)>;

/// Where the OS pointer is now, in egui points within the window; `None` when unknown.
pub type CursorPosFn = Box<dyn FnMut(&egui::Context) -> Option<egui::Pos2>>;

/// Whether Caps Lock is toggled on, read from the OS. `None` where the platform cannot
/// report it (the web): the cursor then follows the cursor preference (#1758).
pub type CapsLockFn = Box<dyn FnMut() -> bool>;

/// Keeps an undecorated window's OS frame from offsetting its content and pointer (#2246).
/// Called once per frame; `None` when the window is decorated or the platform needs no fixing.
pub type WindowFrameFn = Box<dyn FnMut()>;

/// Corrects the window state eframe has just put in its storage, given whether the window was maximized in Standard
/// Screen Mode. Called on each of eframe's saves.
pub type SaveWindowFn = Box<dyn FnMut(&mut dyn eframe::Storage, bool)>;

/// Whether the physical primary mouse button is down now, read from the OS. A move of a floating document window by
/// its title bar runs in the OS (its hit test answers the caption), so the app never sees the press or the release;
/// the button going up ends the move (#16415).
pub type PrimaryDownFn = Box<dyn Fn() -> bool + Send + Sync>;

/// Whether the command key (Ctrl, Cmd on macOS) is down now, read from the OS, or `None` where the OS does not tell. A
/// move of a floating document window runs in the OS, which gives the app no key events until it ends (#26018).
pub type CommandDownFn = Box<dyn Fn() -> Option<bool> + Send + Sync>;

/// Physical right mouse button or stylus barrel button down (Windows; read for brush resize).
pub type RightButtonDownFn = Box<dyn Fn() -> bool + Send + Sync>;
/// What the pen's barrel button did since the last frame (Windows; see `pen_barrel`).
pub type PenBarrelFn = Box<dyn FnMut() -> crate::pen_barrel::BarrelInput>;

/// Which end of the pen is in use, `Some(true)` = eraser, `None` = no pen ([`Services::pen_end`]).
pub type PenEndFn = Box<dyn Fn() -> Option<bool> + Send + Sync>;

/// Runs once when the app leaves ([`Services::at_exit`]).
pub type AtExitFn = Box<dyn FnOnce()>;

/// Polls the platform's tablet reader before each frame's input is processed: the optional WinTab
/// packet queue into the app's stylus feed (Windows; it reads whether the window is focused, to
/// re-assert WinTab overlap priority on activation), or the Wayland tablet reader's pen moves and
/// presses into the frame's input events (Linux).
pub type TabletPollFn = Box<dyn FnMut(&egui::Context, &mut egui::RawInput)>;

/// Platform services injected by the app binary (file dialogs, codecs), keeping this crate free of
/// I/O dependencies.
#[derive(Default)]
pub struct Services {
    /// Explicit interactive SVG smart-object editing; unavailable in browser and automation.
    pub open_external_svg: Option<OpenExternalSvgFn>,
    /// A capture source for the screen picker; `None` uses the platform capture (`ScreenPick::tick`).
    pub screen_capture: Option<std::sync::Arc<dyn Fn() -> Box<dyn craft::color_ui::ui::CaptureSource> + Send + Sync>>,
    /// The file service the app's host answers file picks with (`HostBuilder::files`); `None` in tests that install none.
    pub files: Option<std::sync::Arc<dyn craft::host::Files>>,
    /// The main-thread side of the native file panels, pumped by the app.
    #[cfg(not(target_arch = "wasm32"))]
    pub file_panels: Option<craft::dialogs::service::FilePanels>,
    /// The opened settings store and what opening it reported; `None` in the web build.
    #[cfg(not(target_arch = "wasm32"))]
    pub settings: Option<(craft::settings::SettingsStore<photocraft_engine::prefs::SavedPrefs>, craft::settings::LoadReport)>,
    /// Decode a file's bytes into a document (PSD, PNG, JPEG, …).
    pub import: Option<ImportFn>,
    /// Encode a document for a file name (format chosen by extension).
    pub export: Option<ExportFn>,
    /// Background save over the automation write authority (`app.save`, #2017): same worker
    /// contract as `save_file`, but the bytes go through the capability-scoped workspace.
    pub automation_save: Option<AutomationSaveFn>,
    /// Show an Open or Save dialog without waiting for it (see `file_dialog`). The web build's file path until
    /// the framework's web `Files` exists (FW-264).
    #[cfg(target_arch = "wasm32")]
    pub file_dialog: Option<FileDialogFn>,
    /// Write bytes to a path (native) or trigger a download (web).
    pub write: Option<WriteFn>,
    /// Publish a new file on the desktop, leaving any occupied destination intact.
    pub write_new: Option<WriteFn>,
    /// Publish a file as the entry of its name in its folder on the desktop: a link at the path is replaced, never
    /// written through (the files an export generates into a chosen folder).
    pub write_entry: Option<WriteFn>,
    /// Move a file to the system's trash (RAW Develop's Done, for raws marked for deletion; a deleted
    /// menu set's `.mnu` file); `None` on the web and in tests that install none.
    pub trash: Option<TrashFn>,
    /// Size and modification time of a file (native); `None` on the web, where Save never
    /// writes back to a file.
    pub file_stamp: Option<FileStampFn>,
    /// Whether two paths name one entry in one folder (native): a save dialog's answer and the
    /// path the save writes to after Lowercase Extension, on a file system that ignores letter
    /// case. A hard link is another entry. A save asks before replacing an entry it finds
    /// different (the save dialog's own replace question).
    pub same_file: Option<SameFileFn>,
    /// `write` only asks for the bytes to be kept (a browser download, which the user can
    /// cancel and which reports nothing back), so a save through it names the document but
    /// leaves its changes unsaved and the leave-page guard armed (#4962).
    pub write_unconfirmed: bool,
    /// Encode and write in one step on a worker thread, so a large save doesn't freeze the
    /// window (#2017). With background jobs on, saves use it instead of `export` and `write`.
    pub save_file: Option<SaveFileFn>,
    /// File access used only by control/MCP requests. Interactive dialogs keep
    /// using `file_dialog` and `write` with the user's authority.
    pub automation_read: Option<AutomationReadFn>,
    /// How often [`Self::set_automation`] installed the automation services: a reader that was
    /// refused a read learns that the authority may answer differently now.
    pub automation_generation: u64,
    pub automation_import: Option<AutomationImportFn>,
    pub automation_write: Option<AutomationWriteFn>,
    pub automation_open_pcraft: Option<AutomationOpenPcraftFn>,
    /// Where an automation open's file is on disk, for Open Recent. Without it an automation
    /// open is not listed there.
    pub automation_locate: Option<AutomationLocateFn>,
    /// Where an automation save's file is on disk (absolute, below the write root), recorded as
    /// the document's file: File › Save writes there, where a root-relative request path would
    /// name a file in the working directory (#21863). Without the service the request path is
    /// recorded. With it but without a location (none that is UTF-8), an automation save or open
    /// records no file, so File › Save asks where to save.
    pub automation_write_location: Option<AutomationLocateFn>,
    pub automation_replaces_file: Option<SameFileFn>,
    pub automation_command: Option<AutomationCommandFn>,
    /// Same policy as [`Self::automation_command`], as a function pointer the engine calls for
    /// each step of `actions.play`. Installed on the session only while a control request or
    /// an automation-driven [`PhotocraftApp::run`] runs, so a local play of a recorded `file.*` step still works.
    pub automation_authorize: Option<AutomationAuthorizeFn>,
    /// The control server agents reach the open window through while the person lets them in
    /// (Preferences › Integrations, or `--control` for the whole run). `None` on the web, in
    /// nightly builds, in tests that don't set it, and in a desktop window whose launch couldn't
    /// start a control server that only environment variables asked for (#35237).
    #[cfg(not(target_arch = "wasm32"))]
    pub agent_link: Option<craft::automation::agents::AgentLink>,
    /// Why [`Self::agent_link`] is `None` when the person can do something about it, in English
    /// (translated when shown): [`CONTROL_SERVER_FAILED`]. The Agents page and Window › Agent show
    /// it. `None` otherwise, and with a link.
    #[cfg(not(target_arch = "wasm32"))]
    pub agent_link_problem: Option<&'static str>,
    /// The ArtCraft Launcher's agents switch behind the suite's `AI-MCP` flag, watched on its own
    /// thread. `None` is no flag and no launcher (the web, tests that don't set it).
    #[cfg(not(target_arch = "wasm32"))]
    pub agent_switch: Option<craft::automation::agents::AgentSwitch>,
    /// What agent requests may use while the agent link runs ([`AgentAutomationFn`]); `None`: no
    /// file access for them.
    #[cfg(not(target_arch = "wasm32"))]
    pub agent_automation: Option<AgentAutomationFn>,
    /// The in-app agent's tools (Window › Agent, `agent_panel`); `None`: the panel can't work.
    #[cfg(not(target_arch = "wasm32"))]
    pub agent_tools: Option<AgentToolsService>,
    /// Open a URL in the system browser (native). Falls back to `ctx.open_url` (web) when unset.
    pub open_url: Option<OpenUrlFn>,
    /// Preferences ▸ General ▸ Beep When Done: the platform's default beep, played when a
    /// background job finishes successfully. `None` in the web build (and in tests).
    pub beep: Option<fn()>,
    /// The system's alert sound, played when a key does nothing in a zoom field being typed in
    /// (Tab, Alt; see `zoom_field`). No platform sets it yet, so the alert falls back to
    /// [`Self::beep`].
    pub alert: Option<fn()>,
    /// Plays pulses on a haptic mouse (desktop; see [`crate::haptics`]). `None` in the web build
    /// and in tests.
    pub haptics: Option<craft_haptics::Haptics>,
    /// Files delivered asynchronously (web drag-and-drop): drained every frame and opened as
    /// documents.
    pub inbox: Option<Inbox>,
    /// Files delivered asynchronously for a drop onto the active document's canvas (web
    /// drag-and-drop, routed by [`PhotocraftApp::dropped_on_canvas`]): placed as layers like a
    /// desktop canvas drop (Place Embedded, each in Free Transform).
    pub place_inbox: Option<PlaceInbox>,
    /// OS clipboard images: copies go out, screenshots and images from other apps come in.
    pub clipboard_set_image: Option<ClipboardSetFn>,
    pub clipboard_get_image: Option<ClipboardGetFn>,
    /// SVG text copied by another app: imported only by an explicit pixels/path/shape paste,
    /// and read after an ordinary paste too, only to remember which SVG came with that image.
    pub clipboard_get_svg: Option<ClipboardGetSvgFn>,
    /// Plain text on the OS clipboard, read only by explicit text pastes, never while drawing a menu; also by a type-edit
    /// paste that no window paste reply answers: `ui.key` Ctrl+V and `ui.menu.invoke edit.paste` under automation
    /// (#18254). `None` where the host has no reader: the type-edit paste then asks the window.
    pub clipboard_get_text: Option<ClipboardGetTextFn>,
    /// Identifies a live Type copy on hosts with a system clipboard.
    pub type_clipboard: Option<Box<dyn TypeClipboard>>,
    /// True when the last `clipboard_get_image` read had no clipboard to read, as in a Flatpak on
    /// Wayland (#5031), rather than a clipboard that holds no image. `None` where that can't happen.
    pub clipboard_unreadable: Option<ClipboardUnreadableFn>,
    /// Whether the OS clipboard holds pasteable text right now. Menu enablement uses this to tell
    /// text from image content (#18253); `None` when the host can't probe: type-edit Paste then follows what the app
    /// copied last and whether the window was away since (#18977).
    pub clipboard_has_text: Option<ClipboardHasFn>,
    /// Whether the OS clipboard holds content the image getter pastes although it also holds text (copied image
    /// files, SVG source): a `true` keeps image Paste enabled beside text. `false` or `None`: enablement falls back
    /// to `clipboard_get_image` being installed, except when [`Self::clipboard_has_text`] reports text (#18253).
    /// Both probes run when the window gains focus or the app copies, never on idle frames.
    pub clipboard_has_image: Option<ClipboardHasFn>,
    /// Preferences persistence: the platform config directory on native, browser storage on
    /// the web (see `prefs_ui`).
    #[cfg(target_arch = "wasm32")]
    pub load_prefs: Option<LoadTextFn>,
    #[cfg(target_arch = "wasm32")]
    pub save_prefs: Option<SaveTextFn>,
    /// Load/save the bounded deterministic GPU compositor failure memo (native only).
    pub load_gpu_memo: Option<LoadTextFn>,
    pub save_gpu_memo: Option<SaveTextFn>,
    /// Compiler identity included in GPU memo keys (for example `fxc` or `dxc:<path>`).
    pub shader_compiler: Option<String>,
    /// Photoshop's live keyboard shortcut set, imported once at first launch (`kys_import`).
    pub photoshop_shortcuts: Option<PhotoshopShortcutsFn>,
    /// Whether Ctrl+Alt was held as the window was created, which opens Scratch Disk Preferences (#25984); `None`
    /// where the held keys can't be read.
    pub scratch_disk_keys_held: Option<bool>,
    /// The native window is connected directly to a Wayland compositor.
    pub is_wayland: bool,
    /// On Wayland, the shell command that starts this install under XWayland, where native file
    /// drops work (#386); `None` when there is no X server to run it on.
    pub xwayland_command: Option<String>,
    /// Crash-recovery autosave (Preferences › File Handling) and recovery at launch.
    pub autosave: Option<AutosaveFn>,
    /// None for services that report synchronous success through `autosave`.
    pub autosave_results: Option<AutosaveResultsFn>,
    /// Finish every queued crash-recovery autosave and wait for it, with outcomes like
    /// `autosave_results`. For a session that ends without asking: the window's graphics device
    /// was lost (see `gpu_status::check_window`).
    pub flush_autosaves: Option<AutosaveResultsFn>,
    pub discard_autosave: Option<DiscardAutosaveFn>,
    pub recover: Option<RecoverFn>,
    pub adopt_autosave: Option<AdoptAutosaveFn>,
    /// History Log text file output.
    pub append_text: Option<AppendTextFn>,
    /// OS requests (macOS open-documents / quit Apple events), polled every frame.
    pub os_events: Option<OsEventsFn>,
    /// The pointer position read from the OS (desktop) or from the page's drag events (web):
    /// file drops carry none, and the window gets no pointer events during an OS drag (see
    /// `file_open::DropTarget`).
    pub cursor_pos: Option<CursorPosFn>,
    /// Caps Lock toggled on (desktop; `None` on the web). Read once per frame, so
    /// the canvas can show the precise crosshair for painting tools, whatever the preference.
    pub caps_lock: Option<CapsLockFn>,
    /// Keeps the undecorated window borderless, so the content and the pointer stay aligned
    /// (Windows custom title bar, #2246). Called once per frame; `None` when the window is
    /// decorated or the platform needs no fixing.
    pub window_frame: Option<WindowFrameFn>,
    /// Keeps full screen out of the saved window state, so every launch opens in Standard Screen Mode's window
    /// (desktop, #19901). `None` where eframe saves no window.
    pub save_window: Option<SaveWindowFn>,
    /// Physical right mouse button or pen barrel button currently down.
    pub right_button_down: Option<RightButtonDownFn>,
    /// The pen's barrel button, read once a frame to turn pen presses made with it into
    /// right-clicks (Windows, where winit drops it; `pen_barrel`). `None` elsewhere.
    pub pen_barrel: Option<PenBarrelFn>,
    /// Physical primary mouse button currently down (Windows): ends an OS move of a floating document window.
    pub primary_down: Option<PrimaryDownFn>,
    /// The command key (Ctrl, Cmd on macOS) currently down: reverses whether an OS move of a floating document window docks it.
    pub command_down: Option<CommandDownFn>,
    /// Which end of the pen is in use, where the platform reports it outside the stylus feed
    /// (Windows: the feed carries no pen samples there). Read for the eraser-end tool switch.
    pub pen_end: Option<PenEndFn>,
    /// Tablet poll: WinTab packets (Windows with Windows Ink disabled; see
    /// `craft_tablet::wintab`) or the Wayland pointer reader (`craft_tablet::spawn_wayland_pointer`).
    pub tablet_poll: Option<TabletPollFn>,
    /// The persistent brush preset store, loading in the background (desktop; see
    /// `photocraft_engine::preset_store`). Attached to the session once it arrives; without
    /// one, brush presets are session-only unless the shell attached a store before startup.
    pub preset_store: Option<std::sync::mpsc::Receiver<photocraft_engine::preset_store::Opened>>,
    /// Reads the displays and their ICC profiles in the background (desktop macOS; see
    /// `monitor_status`). Without one, the canvas uses the profile chosen in Color Settings, or sRGB.
    pub read_displays: Option<monitor_status::ReadDisplaysFn>,
    /// The macOS menu bar, when the desktop app installed one; the in-window menus are hidden then.
    pub native_menu: Option<craft::menu::NativeMenu>,
    /// Called once, just before the app closes itself because the window's graphics device was
    /// lost and every unsaved document is saved for recovery (`gpu_status::check_window`, #10464).
    /// egui-wgpu can't draw with a lost device and eframe can't build a new one in the same
    /// process, so the host starts PhotoCraft again after this process has ended: a new window
    /// with a new device, and the documents back from recovery. Only called when they come back
    /// (Preferences › File Handling › recover on launch, or nothing was unsaved). Without one the
    /// app just closes.
    pub restart_after_window_loss: Option<RestartFn>,
    /// The app binary's last step as the app leaves, run once at the end of `on_exit`. On macOS
    /// every quit ends the process inside AppKit's terminate (`craft::quit`), after `on_exit`, so
    /// code after `eframe::run_native` never runs there.
    pub at_exit: Option<AtExitFn>,
}

/// The [`Services::agent_link_problem`] of a launch that couldn't start the control server only
/// environment variables asked for (#35237); the startup notice says it too.
#[cfg(not(target_arch = "wasm32"))]
pub const CONTROL_SERVER_FAILED: &str = tl_en!(
    "The control server that the environment variables asked for couldn't start. Agents can connect again once you fix or remove those variables and restart PhotoCraft."
);

impl Services {
    /// The agent link's status. Without a link, its problem is [`Self::agent_link_problem`].
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn agent_link_status(&self) -> craft::automation::agents::AgentLinkStatus {
        if let Some(link) = &self.agent_link {
            return link.status().clone();
        }
        let mut status = craft::automation::agents::AgentLinkStatus::default();
        status.problem = self.agent_link_problem.map(|why| craft::automation::agents::LinkProblem::App(tl!(why).to_owned()));
        status
    }

    /// Install the automation services (see [`AutomationServices`]).
    pub fn set_automation(&mut self, a: AutomationServices) {
        self.automation_generation = self.automation_generation.wrapping_add(1);
        self.automation_read = a.read;
        self.automation_write = a.write;
        self.automation_open_pcraft = a.open_pcraft;
        self.automation_locate = a.locate;
        self.automation_write_location = a.write_location;
        self.automation_replaces_file = a.replaces_file;
        self.automation_save = a.save;
        self.automation_command = a.command;
        self.automation_authorize = a.authorize;
    }
}
