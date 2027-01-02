use std::sync::Arc;

use photocraft_color::ColorMode;
use photocraft_raster::Interrupt;

use super::paths::{same_file, write_file};
use super::{Document, EngineError, Layer, LayerContent, Result, Session, Value, check_flattenable, f64_param, flattened, json};
use crate::color_cmds::ColorExt;

/// Whether saving `doc` as a TIFF writes Photoshop layer data (anything beyond a lone
/// Background layer). The UI asks before such a save when the "ask before saving layered TIFF"
/// preference is on; see `photocraft_io::tiff_layers`.
pub fn tiff_would_write_layers(doc: &Document) -> bool {
    photocraft_io::tiff_layers::would_write_layers(doc)
}

/// What a headless save writes beyond the format: JPEG quality and format, TIFF layers, Targa
/// bits, DPX bits, DDS compression and mipmaps, PSD previews, the PSD merged image, the
/// `.pcraft` full-size composite and PDF/X.
#[derive(Debug, Clone)]
pub struct SaveOpts {
    /// Photoshop's 0–12 JPEG scale.
    pub quality: Option<f64>,
    /// JPEG Options › Format Options (`"jpegFormat"`); unset, Baseline ("Standard").
    pub jpeg_format: Option<photocraft_codecs::JpegFormat>,
    /// JPEG chroma subsampling: `Some(false)` writes full-resolution colour (1x1 sampling);
    /// unset, the codec's default (2x2).
    pub jpeg_chroma_subsampling: Option<bool>,
    /// TIFF: keep the layers. Off unless a command's params ask (`"tiffLayers": true`).
    pub tiff_layers: bool,
    /// Targa: 24 or 32 bits per pixel (`"tgaBits"`); unset, 32 with an alpha channel or
    /// transparency, else 24.
    pub tga_bits: Option<photocraft_io::TgaBits>,
    /// BMP: 16, 24 or 32 bits per pixel; unset, 32 with transparency, else 24. Set by Artboards to
    /// Files' BMP options (`"bmpBits"`).
    pub bmp_bits: Option<photocraft_io::BmpBits>,
    /// Embed the ICC profile in a flat file; unset, embed it. Artboards to Files' Include ICC
    /// Profile (`"iccProfile"`).
    pub embed_icc: Option<bool>,
    /// PNG: write it interlaced (Adam7); unset, not. Artboards to Files' PNG Interlaced
    /// (`"pngInterlaced"`).
    pub png_interlaced: Option<bool>,
    /// DPX: 8, 10, 12 or 16 bits per sample (`"dpxBits"`); unset, 8 for an 8-bit document, else 16.
    pub dpx_bits: Option<photocraft_io::DpxBits>,
    /// TIFF: the image compression (`"tiffCompression": "none" | "lzw" | "zip"`); unset, none.
    pub tiff_compression: Option<photocraft_codecs::TiffCompression>,
    /// TIFF: Save Transparency (`"tiffTransparency": bool`); unset, the transparency is kept
    /// unless the document has alpha or spot channels ([`photocraft_io::ExportOptions::tiff_transparency`]).
    pub tiff_transparency: Option<bool>,
    /// Protect RGB Targa24 alpha and flat-TIFF transparency for Save and Close; not a user option.
    pub preserve_alpha: bool,
    /// Save and Close is a document save: it says when Content Credentials were left out; not a user option (#27779).
    pub document_save: bool,
    /// TIFF: Save Image Pyramid (`"tiffPyramid": bool`); unset, off.
    pub tiff_pyramid: bool,
    /// DDS: the compression and whether to write the mip chain (`"ddsCompression"`,
    /// `"ddsMipmaps"`); unset, uncompressed without mipmaps.
    pub dds: photocraft_io::DdsOptions,
    /// PDF: spot channels as overprinting Separation plates (`"pdfSpotPlates"`); on unless the
    /// params say `false`.
    pub pdf_spot_plates: bool,
    /// PSD/PSB: embed the thumbnail resource (Preferences › File Handling › Image Previews).
    pub image_previews: bool,
    /// PSD/PSB: write the real merged image (Preferences › File Handling › Maximize PSD and PSB
    /// File Compatibility).
    pub psd_maximize_compatibility: bool,
    /// PSD/PSB: write the channels uncompressed (Preferences › File Handling › Disable
    /// Compression of PSD and PSB Files).
    pub psd_disable_compression: bool,
    /// PSD: a plain Save, which keeps the merged image the document's file has or lacks
    /// ([`photocraft_doc::FileEncoding::psd_merged_image`]) over the field above.
    pub keep_merged_image: bool,
    /// `.pcraft`: request the full-size composite (`"pcraftFullComposite"`; unset, Preferences ›
    /// File Handling › Save Full-Size Composite in .pcraft Files, off by default). The save may
    /// omit it; check the manifest's `full_composite` member.
    pub pcraft_full_composite: bool,
    /// PDF: PDF/X-1a, PDF/X-3 or PDF/X-4 (`"pdfStandard"`), its profiles resolved in the session.
    /// A profile that didn't resolve is kept as its error, raised only when the target is a PDF:
    /// another format never reads these options.
    pub pdf: Option<std::result::Result<PdfRequest, String>>,
    /// PDF: the open and permissions passwords and the limits (#31009; see
    /// [`super::pdf_security`]). Only a PDF target reads it.
    pub pdf_security: Option<photocraft_io::PdfSecurity>,
}

impl Default for SaveOpts {
    fn default() -> Self {
        SaveOpts {
            quality: None,
            jpeg_format: None,
            jpeg_chroma_subsampling: None,
            tiff_layers: false,
            tga_bits: None,
            bmp_bits: None,
            embed_icc: None,
            png_interlaced: None,
            dpx_bits: None,
            tiff_compression: None,
            tiff_transparency: None,
            preserve_alpha: false,
            document_save: false,
            tiff_pyramid: false,
            dds: photocraft_io::DdsOptions::default(),
            pdf_spot_plates: true,
            image_previews: true,
            psd_maximize_compatibility: true,
            psd_disable_compression: false,
            keep_merged_image: false,
            pcraft_full_composite: false,
            pdf: None,
            pdf_security: None,
        }
    }
}

impl SaveOpts {
    /// `quality`, `jpegFormat`, `tiffLayers` and `tgaBits` from command `cmd`'s params (a
    /// `jpegFormat` it doesn't name or a `tgaBits` other than 24 or 32 is an error); the image
    /// previews and the PSD merged image from the session's File Handling preferences (Ask When
    /// Saving has no dialog here, so it saves them, as Photoshop's Save As checkbox and its
    /// Maximize Compatibility checkbox both start on); `maximizeCompatibility` decides the merged
    /// image for this save instead. The `.pcraft` full-size composite comes from
    /// `pcraftFullComposite`, or without it from the File Handling preference.
    pub fn from_params(s: &Session, p: &Value, cmd: &str) -> Result<Self> {
        let file_handling = &s.prefs().file_handling;
        // Only a PDF reads the passwords (#31009): a save that names another format ignores them, as it ignores the
        // other PDF choices. One that names no file may write back a PDF, so it reads them, and so does a Batch whose
        // `format` is "same": it keeps each input's own format, which may be PDF, so the refusal below applies.
        // A Save a Copy writes to its `path` when it has one, so that name alone decides.
        let name = |k: &str| p.get(k).and_then(Value::as_str);
        let copy_path = if cmd == "file.saveACopy" { name("path").filter(|path| !path.is_empty()) } else { None };
        let named: Vec<&str> = match copy_path {
            Some(path) => vec![path],
            None => ["path", "format", "extension"].iter().filter_map(|k| name(k)).collect(),
        };
        let keeps_format = copy_path.is_none() && name("format") == Some("same");
        let pdf = if named.is_empty() || keeps_format || named.iter().any(|name| photocraft_io::extension(name) == "pdf") {
            pdf_params(p, cmd)?
        } else {
            let mut others = p.clone();
            super::pdf_security::strip(&mut others);
            pdf_params(&others, cmd)?
        };
        let pdf_security = pdf.as_ref().and_then(|pdf| pdf.security.clone());
        // Only Save a Copy protects a PDF here: Batch, the Image Processor and the other file commands refuse the
        // passwords rather than write protected files that no recorded step can repeat.
        if pdf_security.is_some() && cmd != "file.saveACopy" {
            return Err(EngineError::BadParams { cmd: cmd.into(), msg: "PDF passwords are taken only by file.saveACopy and file.saveAs".into() });
        }
        Ok(SaveOpts {
            quality: f64_param(p, "quality"),
            jpeg_format: jpeg_format_param(p, cmd)?,
            jpeg_chroma_subsampling: None,
            tiff_layers: p.get("tiffLayers").and_then(Value::as_bool).unwrap_or(false),
            tga_bits: tga_bits_param(p, cmd)?,
            bmp_bits: None,
            embed_icc: None,
            png_interlaced: None,
            dpx_bits: dpx_bits_param(p, cmd)?,
            tiff_compression: tiff_compression_param(p, cmd)?,
            tiff_transparency: tiff_bool_param(p, "tiffTransparency", cmd)?,
            preserve_alpha: false,
            document_save: false,
            tiff_pyramid: tiff_bool_param(p, "tiffPyramid", cmd)?.unwrap_or(false),
            dds: dds_param(p, cmd)?.unwrap_or_default(),
            pdf_spot_plates: pdf_spot_plates_param(p, cmd)?,
            image_previews: file_handling.image_previews != crate::prefs::Ask::Never,
            psd_maximize_compatibility: maximize_compatibility_param(p, cmd)?.unwrap_or(file_handling.maximize_psd_compatibility != crate::prefs::Ask::Never),
            psd_disable_compression: file_handling.disable_psd_compression,
            keep_merged_image: false,
            pcraft_full_composite: pcraft_full_composite_param(p, cmd)?.unwrap_or(file_handling.pcraft_full_composite),
            pdf: match pdf {
                Some(pdf) => PdfRequest::resolve(s.color(), &pdf).map_err(|e| e.to_string()).transpose(),
                None => None,
            },
            pdf_security,
        })
    }

    pub(crate) fn or_quality(mut self, q: f64) -> Self {
        self.quality = self.quality.or(Some(q));
        self
    }
}

impl From<Option<f64>> for SaveOpts {
    fn from(quality: Option<f64>) -> Self {
        SaveOpts { quality, ..Default::default() }
    }
}

/// Whether a PDF save in `p` writes spot plates (`"pdfSpotPlates": bool`; absent or null: yes).
/// Anything else is a bad parameter of command `cmd`.
pub fn pdf_spot_plates_param(p: &Value, cmd: &str) -> Result<bool> {
    match p.get("pdfSpotPlates") {
        None | Some(Value::Null) => Ok(true),
        Some(v) => v.as_bool().ok_or_else(|| EngineError::BadParams { cmd: cmd.into(), msg: format!("`pdfSpotPlates` must be true or false, got {v}") }),
    }
}

/// The Targa bits per pixel in `p` (`"tgaBits": 24 | 32`; absent or null: the automatic choice).
/// Anything else is a bad parameter of command `cmd`. Shared by every save that takes it (the
/// engine's commands, the app's Save As and control channel, the headless server).
pub fn tga_bits_param(p: &Value, cmd: &str) -> Result<Option<photocraft_io::TgaBits>> {
    match p.get("tgaBits") {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v
            .as_u64()
            .and_then(photocraft_io::TgaBits::from_bits)
            .map(Some)
            .ok_or_else(|| EngineError::BadParams { cmd: cmd.into(), msg: format!("`tgaBits` must be 24 or 32, got {v}") }),
    }
}

/// Whether `p` asks a `.pcraft` save for the full-size composite (`"pcraftFullComposite": bool`;
/// absent or null: `None`, the caller's default). Anything else is a bad parameter of command `cmd`.
pub fn pcraft_full_composite_param(p: &Value, cmd: &str) -> Result<Option<bool>> {
    match p.get("pcraftFullComposite") {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v
            .as_bool()
            .map(Some)
            .ok_or_else(|| EngineError::BadParams { cmd: cmd.into(), msg: format!("`pcraftFullComposite` must be true or false, got {v}") }),
    }
}

/// One save's Maximize Compatibility in `p` (`"maximizeCompatibility": bool`, Photoshop's checkbox
/// when saving a PSD/PSB; absent or null: a plain Save keeps what the PSD has,
/// otherwise the File Handling preference decides). Anything else is
/// a bad parameter of command `cmd` (#8064).
pub fn maximize_compatibility_param(p: &Value, cmd: &str) -> Result<Option<bool>> {
    match p.get("maximizeCompatibility") {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v
            .as_bool()
            .map(Some)
            .ok_or_else(|| EngineError::BadParams { cmd: cmd.into(), msg: format!("`maximizeCompatibility` must be true or false, got {v}") }),
    }
}

/// The TIFF compression in `p` (`"tiffCompression": "none" | "lzw" | "zip"`, Photoshop's TIFF
/// Options; absent or null: none). Anything else is a bad parameter of command `cmd` (#5301).
pub fn tiff_compression_param(p: &Value, cmd: &str) -> Result<Option<photocraft_codecs::TiffCompression>> {
    use photocraft_codecs::TiffCompression;
    match p.get("tiffCompression") {
        None | Some(Value::Null) => Ok(None),
        Some(v) => match v.as_str() {
            Some("none") => Ok(Some(TiffCompression::None)),
            Some("lzw") => Ok(Some(TiffCompression::Lzw)),
            Some("zip") => Ok(Some(TiffCompression::Deflate)),
            _ => Err(EngineError::BadParams { cmd: cmd.into(), msg: format!("`tiffCompression` must be \"none\", \"lzw\" or \"zip\", got {v}") }),
        },
    }
}

/// A TIFF Options checkbox in `p`: `"tiffTransparency"` (Save Transparency) or `"tiffPyramid"`
/// (Save Image Pyramid), `true` or `false`; absent or null: unset. Anything else is a bad
/// parameter of command `cmd` (#8827).
pub fn tiff_bool_param(p: &Value, key: &str, cmd: &str) -> Result<Option<bool>> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Bool(b)) => Ok(Some(*b)),
        Some(v) => Err(EngineError::BadParams { cmd: cmd.into(), msg: format!("`{key}` must be true or false, got {v}") }),
    }
}

/// The JPEG format in `p` (`"jpegFormat": "baseline" | "optimized" | "progressive"`; absent or
/// null: Baseline). Anything else is a bad parameter of command `cmd`. Shared like
/// [`tga_bits_param`].
pub fn jpeg_format_param(p: &Value, cmd: &str) -> Result<Option<photocraft_codecs::JpegFormat>> {
    match p.get("jpegFormat") {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v.as_str().and_then(photocraft_codecs::JpegFormat::parse).map(Some).ok_or_else(|| EngineError::BadParams {
            cmd: cmd.into(),
            msg: format!("`jpegFormat` must be \"baseline\", \"optimized\" or \"progressive\", got {v}"),
        }),
    }
}

/// Photoshop's 0–12 JPEG quality as the encoder's 1–100 (0 → 1, 12 → 100, linear between; out of
/// range is clamped, and NaN or infinite is 100).
pub fn jpeg_quality(q: f64) -> u8 {
    if q.is_finite() { (q.clamp(0.0, 12.0) / 12.0 * 99.0 + 1.0).round() as u8 } else { 100 }
}

/// The DPX bits per sample in `p` (`"dpxBits": 8 | 10 | 12 | 16`; absent or null: the document's
/// depth). Anything else is a bad parameter of command `cmd`.
pub fn dpx_bits_param(p: &Value, cmd: &str) -> Result<Option<photocraft_io::DpxBits>> {
    match p.get("dpxBits") {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v
            .as_u64()
            .and_then(photocraft_io::DpxBits::from_bits)
            .map(Some)
            .ok_or_else(|| EngineError::BadParams { cmd: cmd.into(), msg: format!("`dpxBits` must be 8, 10, 12 or 16, got {v}") }),
    }
}

/// The DDS options in `p`: `"ddsCompression": "none" | "bc1" | "bc2" | "bc3"` (or the DXT names)
/// and `"ddsMipmaps": bool`. `None` when neither is given (Save As then asks); either alone
/// leaves the other at its default (uncompressed, no mipmaps). Anything else is a bad parameter
/// of command `cmd`.
pub fn dds_param(p: &Value, cmd: &str) -> Result<Option<photocraft_io::DdsOptions>> {
    let bad = |msg: String| EngineError::BadParams { cmd: cmd.into(), msg };
    let compression = match p.get("ddsCompression") {
        None | Some(Value::Null) => None,
        Some(v) => Some(
            v.as_str()
                .and_then(photocraft_io::dds_compression)
                .ok_or_else(|| bad(format!("`ddsCompression` must be \"none\", \"bc1\", \"bc2\" or \"bc3\", got {v}")))?,
        ),
    };
    let mipmaps = match p.get("ddsMipmaps") {
        None | Some(Value::Null) => None,
        Some(v) => Some(v.as_bool().ok_or_else(|| bad(format!("`ddsMipmaps` must be true or false, got {v}")))?),
    };
    if compression.is_none() && mipmaps.is_none() {
        return Ok(None);
    }
    Ok(Some(photocraft_io::DdsOptions { compression: compression.unwrap_or_default(), mipmaps: mipmaps.unwrap_or(false) }))
}

/// The PDF a save's params ask for, before its profile is resolved: `"pdfStandard"` (`"none"`,
/// or a [`photocraft_io::PdfXStandard`] id: `"x1a2001"`, `"x3-2002"`, `"x4-2008"`),
/// `"pdfOutputProfile"` (a built-in id, `working-cmyk`, `document`, which only a CMYK document
/// can answer, or an `.icc`/`.icm` path; unset, a CMYK document's own profile, or the built-in default when it is untagged, else the
/// working CMYK), `"pdfBleedMm"` (0–50, the bleed already inside the document) and
/// `"pdfConvert"` (PDF/X-3 and PDF/X-4: `true` converts the colour to the output profile,
/// `false` keeps it in the document's profile; unset, `true`). Shared by every save that takes
/// it (the engine's commands, the app's Save As and recorded actions).
#[derive(Clone, Debug, PartialEq)]
pub struct PdfParams {
    /// `None`: a plain PDF (`"pdfStandard": "none"`).
    pub standard: Option<photocraft_io::PdfXStandard>,
    pub profile: Option<String>,
    pub bleed_mm: f64,
    /// Convert to the output profile (Convert to Destination) rather than keep the
    /// document's ICC-tagged colour (No Conversion). PDF/X-1a always converts.
    pub convert: bool,
    /// A plain PDF's passwords and limits (#31009). Never recorded (see [`Self::record`]).
    pub security: Option<photocraft_io::PdfSecurity>,
}

impl PdfParams {
    /// Whether a save that names no file, so writes the document's own file `path`, can take these
    /// choices. A print standard asked for there must not end as a file of another format.
    pub fn check_own_file(&self, path: &str) -> std::result::Result<(), String> {
        match self.standard {
            Some(standard) if photocraft_io::extension(path) != "pdf" => Err(format!(
                "{} was asked for, but the document's own file `{path}` is not a PDF; nothing was written. Pass the `path` of a PDF",
                standard.name()
            )),
            _ => Ok(()),
        }
    }

    /// A plain PDF, chosen rather than left unset.
    pub const PLAIN: PdfParams = PdfParams { standard: None, profile: None, bleed_mm: 0.0, convert: true, security: None };

    /// Adds these choices to a recorded save step, replacing any PDF choices it already holds (a
    /// stale `pdfOutputProfile` beside `"pdfStandard": "none"` would make the step invalid).
    /// The passwords and limits are never recorded: the step saves the PDF without them.
    pub fn record(&self, step: &mut Value) {
        super::pdf_security::strip(step);
        if let Some(o) = step.as_object_mut() {
            for k in ["pdfStandard", "pdfOutputProfile", "pdfBleedMm", "pdfConvert"] {
                o.remove(k);
            }
        }
        let Some(standard) = self.standard else {
            step["pdfStandard"] = "none".into();
            return;
        };
        step["pdfStandard"] = standard.id().into();
        if let Some(profile) = &self.profile {
            step["pdfOutputProfile"] = profile.as_str().into();
        }
        if self.bleed_mm > 0.0 {
            step["pdfBleedMm"] = self.bleed_mm.into();
        }
        if !self.convert {
            step["pdfConvert"] = false.into();
        }
    }
}

/// The [`PdfParams`] in `p` (`None` when it names none of them); anything malformed is a bad
/// parameter of command `cmd`.
pub fn pdf_params(p: &Value, cmd: &str) -> Result<Option<PdfParams>> {
    let bad = |msg: String| EngineError::BadParams { cmd: cmd.into(), msg };
    let given = |k: &str| p.get(k).is_some_and(|v| !v.is_null());
    // A PDF/X standard is refused with security before the security itself is checked, so a
    // person is not sent to fix a password for a file that can't be encrypted.
    let security = super::pdf_security::pdf_security_params(p, cmd);
    if !["pdfStandard", "pdfOutputProfile", "pdfBleedMm", "pdfConvert"].iter().any(|k| given(k)) {
        return Ok(security?.map(|security| PdfParams { security: Some(security), ..PdfParams::PLAIN }));
    }
    let standard = match p.get("pdfStandard") {
        None | Some(Value::Null) => None,
        Some(v) => match v.as_str() {
            Some("none") => None,
            Some(id) => Some(
                photocraft_io::PdfXStandard::from_id(id)
                    .ok_or_else(|| bad(format!("`pdfStandard` must be \"none\", \"x1a2001\", \"x3-2002\" or \"x4-2008\", got {v}")))?,
            ),
            None => return Err(bad(format!("`pdfStandard` must be \"none\", \"x1a2001\", \"x3-2002\" or \"x4-2008\", got {v}"))),
        },
    };
    let profile = match p.get("pdfOutputProfile") {
        None | Some(Value::Null) => None,
        Some(Value::String(spec)) if !spec.is_empty() => Some(spec.clone()),
        Some(v) => return Err(bad(format!("`pdfOutputProfile` must be a profile id or path, got {v}"))),
    };
    let bleed_mm = match p.get("pdfBleedMm") {
        None | Some(Value::Null) => 0.0,
        Some(v) => v.as_f64().filter(|b| (0.0..=50.0).contains(b)).ok_or_else(|| bad(format!("`pdfBleedMm` must be 0 to 50, got {v}")))?,
    };
    let convert = match p.get("pdfConvert") {
        None | Some(Value::Null) => None,
        Some(v) => Some(v.as_bool().ok_or_else(|| bad(format!("`pdfConvert` must be true or false, got {v}")))?),
    };
    match standard {
        None if profile.is_some() || bleed_mm > 0.0 || convert.is_some() => {
            Err(bad("`pdfOutputProfile`, `pdfBleedMm` and `pdfConvert` need a PDF/X `pdfStandard` (\"x1a2001\", \"x3-2002\" or \"x4-2008\")".into()))
        }
        // ISO 15930 forbids encryption in PDF/X files.
        Some(s) if !matches!(security, Ok(None)) => {
            Err(bad(format!("{} files can't be encrypted; save a plain PDF (\"pdfStandard\": \"none\") to protect it with a password", s.name())))
        }
        Some(s) if convert == Some(false) && !s.keeps_icc_colour() => {
            Err(bad(format!("{} converts all colour to the output profile; `\"pdfConvert\": false` needs PDF/X-3 or PDF/X-4", s.name())))
        }
        // A plate asked for by name must not go missing from a print file.
        Some(s) if p.get("pdfSpotPlates") == Some(&Value::Bool(true)) => {
            Err(bad(format!("{} files have no spot plates; leave out `pdfSpotPlates`, or save a plain PDF to keep them", s.name())))
        }
        None => Ok(Some(PdfParams { security: security?, ..PdfParams::PLAIN })),
        Some(s) => Ok(Some(PdfParams { standard: Some(s), profile, bleed_mm, convert: convert.unwrap_or(true), security: None })),
    }
}

/// PDF/X [`PdfParams`] with the output profile and the colour settings taken from a session,
/// ready for any document saved with them.
#[derive(Clone, Debug)]
pub struct PdfRequest {
    standard: photocraft_io::PdfXStandard,
    /// `None`: the document's own CMYK profile, else the working CMYK.
    output: Option<Arc<craft_cms::Profile>>,
    /// The document's own profile was asked for by name, so the working CMYK can't stand in.
    own: bool,
    cmyk: WorkingSpace,
    /// What an untagged RGB document's colour is read in, as the session shows it.
    rgb: WorkingSpace,
    intent: craft_cms::Intent,
    bpc: bool,
    bleed_mm: f64,
    convert: bool,
}

/// What a PDF/X save takes from Color Settings besides its output profile, as it was when a dialog
/// opened.
#[derive(Clone, Debug, PartialEq)]
pub struct PdfColor {
    /// What an untagged RGB document's colour is read in; `None` for any other document.
    rgb: Option<Arc<craft_cms::Profile>>,
    intent: craft_cms::Intent,
    bpc: bool,
}

impl PdfColor {
    pub fn of(color: &crate::color_cmds::ColorState, doc: &Document) -> Self {
        let untagged_rgb = doc.mode == ColorMode::Rgb && crate::color_cmds::embedded_profile(doc).is_none();
        PdfColor { rgb: untagged_rgb.then(|| color.working(ColorMode::Rgb)), intent: color.settings.intent(), bpc: color.settings.bpc }
    }
}

/// A working space of Color Settings as a save may use it.
#[derive(Clone, Debug)]
enum WorkingSpace {
    Profile(Arc<craft_cms::Profile>),
    /// A profile file, and the save is an automated one: reading it would bypass the granted
    /// paths. Only a document that needs the space is refused.
    Ungranted(ColorMode),
}

impl WorkingSpace {
    fn of(color: &crate::color_cmds::ColorState, mode: ColorMode, automated: bool) -> Self {
        if automated && color.working_reads_file(None, mode) { WorkingSpace::Ungranted(mode) } else { WorkingSpace::Profile(color.working(mode)) }
    }

    fn profile(&self) -> Result<Arc<craft_cms::Profile>> {
        match self {
            WorkingSpace::Profile(profile) => Ok(profile.clone()),
            WorkingSpace::Ungranted(mode) => Err(EngineError::Other(format!(
                "the working {mode:?} space in Color Settings is a profile file, which an automated save can't read; {}",
                if *mode == ColorMode::Cmyk {
                    "pass a built-in `pdfOutputProfile`"
                } else {
                    "assign the document a built-in profile first (`edit.assignProfile`)"
                }
            ))),
        }
    }
}

impl PdfRequest {
    /// `None` for a plain PDF. Under an automation authorization no profile file is read, as for
    /// [`Self::resolve_automated`].
    pub fn resolve(color: &crate::color_cmds::ColorState, params: &PdfParams) -> Result<Option<Self>> {
        Self::resolve_for(color, params, crate::jobs::authorization_installed(), None)
    }

    /// [`Self::resolve`] with the output profile and the Color Settings the user was shown: the file
    /// or the working space `params` name may hold another profile by now.
    pub fn resolve_shown(color: &crate::color_cmds::ColorState, params: &PdfParams, output: Arc<craft_cms::Profile>, shown: PdfColor) -> Result<Option<Self>> {
        let request = Self::resolve_for(color, params, crate::jobs::authorization_installed(), Some(output))?;
        Ok(request.map(|request| PdfRequest {
            rgb: match (request.rgb, shown.rgb) {
                (WorkingSpace::Profile(_), Some(rgb)) => WorkingSpace::Profile(rgb),
                (rgb, _) => rgb,
            },
            intent: shown.intent,
            bpc: shown.bpc,
            ..request
        }))
    }

    /// [`Self::resolve`] for a save an automation client asked for. A profile named by its file is
    /// refused, and so is a working space of Color Settings that is one, once a document needs it:
    /// reading it would bypass the granted paths, and its bytes go into the PDF.
    pub fn resolve_automated(color: &crate::color_cmds::ColorState, params: &PdfParams) -> Result<Option<Self>> {
        Self::resolve_for(color, params, true, None)
    }

    fn resolve_for(color: &crate::color_cmds::ColorState, params: &PdfParams, automated: bool, shown: Option<Arc<craft_cms::Profile>>) -> Result<Option<Self>> {
        let Some(standard) = params.standard else { return Ok(None) };
        let output = match params.profile.as_deref() {
            None | Some("document") => shown,
            Some(spec) if automated && (names_a_profile_file(spec) || color.working_reads_file(Some(spec), ColorMode::Cmyk)) => {
                return Err(EngineError::BadParams {
                    cmd: "pdfOutputProfile".into(),
                    msg: format!("\"{spec}\": an automated save can't read a profile file; pass a built-in id or \"document\""),
                });
            }
            Some(spec) => Some(match shown {
                Some(profile) => profile,
                None => color.resolve(spec, None, Some(ColorMode::Cmyk))?,
            }),
        };
        let working = |mode| WorkingSpace::of(color, mode, automated);
        Ok(Some(PdfRequest {
            standard,
            output,
            own: params.profile.as_deref() == Some("document"),
            cmyk: working(ColorMode::Cmyk),
            rgb: working(ColorMode::Rgb),
            intent: color.settings.intent(),
            bpc: color.settings.bpc,
            bleed_mm: params.bleed_mm,
            convert: params.convert,
        }))
    }

    /// The request with the ICC data `icc` as its output profile, for a caller that read the file.
    pub fn with_output(mut self, icc: &[u8]) -> Result<Self> {
        let output = craft_cms::Profile::parse(icc).map_err(|e| EngineError::BadParams { cmd: "pdfOutputProfile".into(), msg: e.to_string() })?;
        self.output = Some(Arc::new(output));
        Ok(self)
    }

    /// The PDF/X options for saving `doc`: a gray document, or a CMYK one already in the output
    /// condition, keeps its numbers; anything else is converted from the document's profile
    /// (always for PDF/X-1a) or kept in it, embedded. An untagged RGB document is in the
    /// working space the session shows it in. The PDF writer refuses an output condition that
    /// isn't a CMYK profile of a version the standard takes.
    pub fn options_for(&self, doc: &Document) -> Result<photocraft_io::PdfOptions> {
        let embedded = crate::color_cmds::embedded_profile(doc);
        let dest = match &self.output {
            Some(p) => p.clone(),
            None if doc.mode == ColorMode::Cmyk => crate::color_cmds::document_profile(doc),
            None if self.own => {
                return Err(EngineError::BadParams {
                    cmd: "pdfOutputProfile".into(),
                    msg: format!("\"document\" needs a CMYK document, and this one is {:?}; name the printer's profile", doc.mode),
                });
            }
            None => self.cmyk.profile()?,
        };
        let convert = self.convert || !self.standard.keeps_icc_colour();
        let source = match doc.mode {
            // The same profile, by its data: two profiles can share a name and differ in colour.
            ColorMode::Cmyk => Some(crate::color_cmds::document_profile(doc)).filter(|src| !same_profile(src, &dest)),
            // Gray goes out as DeviceGray (the black ink) unless No Conversion keeps a gray
            // profile the document carries.
            ColorMode::Grayscale => embedded.filter(|_| !convert),
            ColorMode::Rgb => Some(embedded.map_or_else(|| self.rgb.profile(), Ok)?),
            // The writer refuses the other modes.
            _ => None,
        };
        Ok(photocraft_io::PdfOptions {
            x: Some(photocraft_io::PdfX {
                standard: self.standard,
                profile: dest.to_bytes(),
                source: source.map(|src| src.to_bytes()),
                convert,
                intent: self.intent,
                bpc: self.bpc,
                bleed_pt: photocraft_io::millimetres_to_points(self.bleed_mm.max(0.0)),
            }),
        })
    }
}

/// Whether a `"pdfOutputProfile"` names a profile file (a path, or an `.icc`/`.icm` name) rather
/// than a built-in id, `working-cmyk` or `document`.
pub fn names_a_profile_file(spec: &str) -> bool {
    let lower = spec.to_ascii_lowercase();
    spec.contains(['/', '\\', ':']) || lower.ends_with(".icc") || lower.ends_with(".icm")
}

/// Whether `a` and `b` are one profile: the same ICC data, not merely the same description.
pub fn same_profile(a: &craft_cms::Profile, b: &craft_cms::Profile) -> bool {
    a.to_bytes() == b.to_bytes()
}

/// Encodes `doc` for `path`'s extension.
pub(crate) fn encode(doc: &Document, path: &str, save: impl Into<SaveOpts>) -> Result<(Vec<u8>, Vec<String>)> {
    encode_with_interrupt(doc, path, save, &Interrupt::NONE)
}

/// The same save options with cooperative cancellation while the encoder prepares the output.
pub(super) fn encode_with_interrupt(doc: &Document, path: &str, save: impl Into<SaveOpts>, ctl: &Interrupt<'_>) -> Result<(Vec<u8>, Vec<String>)> {
    crate::allocation::checkpoint("saving document")?;
    let save = save.into();
    let mut opts = photocraft_io::ExportOptions {
        tiff_layers: save.tiff_layers,
        tiff_transparency: save.tiff_transparency,
        preserve_alpha: save.preserve_alpha,
        document_save: save.document_save,
        tga_bits: save.tga_bits,
        bmp_bits: save.bmp_bits,
        pdf_spot_plates: save.pdf_spot_plates,
        image_previews: save.image_previews,
        psd_maximize_compatibility: doc.file_encoding.psd_merged_image.filter(|_| save.keep_merged_image).unwrap_or(save.psd_maximize_compatibility),
        psd_disable_compression: save.psd_disable_compression,
        pcraft_full_composite: save.pcraft_full_composite,
        // Linked files a PSD embeds are resolved against the document being worked on.
        document_path: crate::doc_path::current(),
        // An untrusted session's stored paths are document data: embed none of them.
        read_linked_files: !crate::jobs::authorization_installed(),
        ..Default::default()
    };
    // No quality chosen: write the file the way it was opened (a JPEG at its own quality, a WebP
    // lossy or lossless as it was), as Photoshop's Save does.
    photocraft_io::apply_file_encoding(doc, &mut opts.encode);
    opts.encode.dpx_bits = save.dpx_bits;
    if let Some(c) = save.tiff_compression {
        opts.encode.tiff_compression = c;
    }
    opts.encode.tiff_pyramid = save.tiff_pyramid;
    if let Some(embed) = save.embed_icc {
        opts.encode.embed_icc = embed;
    }
    if let Some(interlaced) = save.png_interlaced {
        opts.encode.png_interlaced = interlaced;
    }
    opts.encode.dds = save.dds;
    // As the exporter decides it: `path` is a file name or, for batch outputs, the format name.
    let pdf_target = photocraft_io::extension(path) == "pdf";
    if pdf_target {
        opts.pdf_security = save.pdf_security.clone();
    }
    if let Some(pdf) = save.pdf.as_ref().filter(|_| pdf_target) {
        match pdf {
            Ok(request) => opts.pdf = request.options_for(doc)?,
            Err(msg) => return Err(EngineError::BadParams { cmd: "pdfOutputProfile".into(), msg: msg.clone() }),
        }
    }
    if let Some(q) = save.quality {
        let q = jpeg_quality(q);
        opts.encode.jpeg_quality = q;
        // A quality on a WebP save asks for the lossy encoder; the default WebP stays lossless.
        opts.encode.webp_quality = q;
        opts.encode.webp_lossless = false;
    }
    if let Some(f) = save.jpeg_format {
        opts.encode.jpeg_format = f;
    }
    if let Some(on) = save.jpeg_chroma_subsampling {
        opts.encode.jpeg_chroma_subsampling = on;
    }
    photocraft_io::export_with(doc, path, &opts, ctl).map(|r| (r.bytes, r.warnings)).map_err(|e| match e {
        photocraft_io::IoError::Cancelled => EngineError::Cancelled,
        error => EngineError::Other(format!("{path}: {error}")),
    })
}

pub fn save_doc(doc: &Document, path: &str, save: impl Into<SaveOpts>) -> Result<Vec<String>> {
    let (bytes, warnings) = encode(doc, path, save)?;
    write_file(path, &bytes)?;
    Ok(warnings)
}

/// Save Batch bytes in the chosen format even when its naming rules omit or replace the suffix.
pub(crate) fn save_doc_as(doc: &Document, path: &str, format: &str, save: impl Into<SaveOpts>) -> Result<Vec<String>> {
    let (bytes, warnings) = encode(doc, format, save)?;
    write_file(path, &bytes)?;
    Ok(warnings)
}

/// The file a Save a Copy recorded as a `folder` and an `extension` writes: the document's own
/// name ("Untitled" for one with none) in that folder, as a recorded Save As does (#5305, #17197).
fn copy_path_in_folder(d: &crate::DocState, p: &Value) -> Result<String> {
    const CMD: &str = "file.saveACopy";
    let (Some(folder), Some(ext)) = (p.get("folder").and_then(Value::as_str), p.get("extension").and_then(Value::as_str).filter(|e| !e.is_empty())) else {
        return Err(EngineError::BadParams { cmd: CMD.into(), msg: "missing `path`, or a `folder` and an `extension`".into() });
    };
    let source = d.path.as_deref().unwrap_or(&d.doc.name);
    let stem = std::path::Path::new(source).file_stem().map(|s| s.to_string_lossy().into_owned()).filter(|s| !s.is_empty());
    let name = format!("{}.{ext}", stem.as_deref().unwrap_or("Untitled"));
    Ok(if folder.is_empty() { name } else { std::path::Path::new(folder).join(name).to_string_lossy().into_owned() })
}

/// Flattens `doc`, a Save a Copy without its layers, to one layer; the desktop app's replay of the step does it too.
/// Refused before it starts when its canvas doesn't fit in memory: in the browser a failed allocation loses the
/// open document.
pub fn flatten_copy(doc: &mut Document) -> Result<()> {
    let fmt = doc.pixel_format();
    check_flattenable(doc, "file.saveACopy")?;
    crate::memory_gate::ensure_for_save("flatten the copy", crate::memory_gate::flatten_need(doc))?;
    let px = flattened(doc, fmt);
    doc.layers = vec![Layer::new("Background", LayerContent::Raster(px))].into();
    Ok(())
}

pub(super) fn save_a_copy(s: &mut Session, p: &Value) -> Result<Value> {
    let d = s.active().ok_or(EngineError::NoDocument)?;
    let path = match p.get("path").and_then(Value::as_str).filter(|v| !v.is_empty()) {
        Some(path) => path.to_string(),
        None => copy_path_in_folder(d, p)?,
    };
    // A protected PDF can't be opened again, so it may not replace the document's own file (Revert would fail on it).
    if d.path.as_deref().is_some_and(|own| same_file(&path, own))
        && photocraft_io::extension(&path) == "pdf"
        && super::pdf_security::pdf_security_params(p, "file.saveACopy")?.is_some()
    {
        return Err(EngineError::BadParams {
            cmd: "file.saveACopy".into(),
            msg: "a password-protected PDF can't replace the document's own file: choose another path".into(),
        });
    }
    // A copy over the document's own file replaces it, and a flat or lossy format can't be
    // undone, so it takes an explicit `overwrite` (#7437). The desktop dialog writes through the
    // shell, after the OS has confirmed the replace.
    if d.path.as_deref().is_some_and(|own| same_file(&path, own)) && p.get("overwrite").and_then(Value::as_bool) != Some(true) {
        return Err(EngineError::BadParams {
            cmd: "file.saveACopy".into(),
            msg: "`path` is the document's own file, so the copy would replace it: choose another path, or pass \"overwrite\": true".into(),
        });
    }
    // The copy keeps the Layer Mask Display Options the document shows, also inherited ones.
    if let Some(index) = s.active_index() {
        s.own_mask_overlay(index);
    }
    let d = s.active().ok_or(EngineError::NoDocument)?;
    let mut doc = (*d.doc).clone();
    if p.get("layers").and_then(Value::as_bool) == Some(false) {
        // "Layers" unchecked in Save a Copy: write the flattened image.
        flatten_copy(&mut doc)?;
    }
    let opts = SaveOpts::from_params(s, p, "file.saveACopy")?;
    // "Alpha Channels" unchecked: the copy leaves out the alpha channels, the Quick Mask with
    // them (#19865). Only the copy changes; the open document stays as it is.
    let alpha_channels = match p.get("alphaChannels") {
        None | Some(Value::Null) => true,
        Some(v) => v
            .as_bool()
            .ok_or_else(|| EngineError::BadParams { cmd: "file.saveACopy".into(), msg: format!("`alphaChannels` must be true or false, got {v}") })?,
    };
    if !alpha_channels {
        photocraft_io::tiff_layers::drop_alpha_channels_for_copy(&mut doc, &path, opts.tiff_layers);
    }
    let merged = opts.psd_maximize_compatibility || photocraft_io::psd_always_has_merged_image(&doc);
    let protected = opts.pdf_security.is_some() && photocraft_io::extension(&path) == "pdf";
    let mut warnings = save_doc(&doc, &path, opts)?;
    if protected {
        warnings.push(super::pdf_security::NOT_RECORDED.into());
    }
    let written = doc.canvas_state;
    if let Some(st) = s.active_mut() {
        st.copied_to(&path, written);
        // Over the document's own file, its later plain Saves keep what this copy holds (#28449).
        if st.path.as_deref().is_some_and(|own| same_file(&path, own)) {
            st.note_merged_image(&path, merged);
        }
    }
    Ok(json!({"path": path, "warnings": warnings}))
}
